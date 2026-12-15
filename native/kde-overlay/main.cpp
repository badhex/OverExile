#include "projection_renderer.h"
#include "projection_mailbox.h"
#include "kwin_focus_guard.h"

#include <LayerShellQt/Window>
#include <KGlobalAccel>
#include <QAction>
#include <QDBusConnection>
#include <QDBusConnectionInterface>
#include <QDBusReply>
#include <QKeySequence>
#include <QBackingStore>
#include <QBuffer>
#include <QDateTime>
#include <QDesktopServices>
#include <QDir>
#include <QElapsedTimer>
#include <QExposeEvent>
#include <QFile>
#include <QFileInfo>
#include <QGuiApplication>
#include <QImageReader>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QMap>
#include <QPainter>
#include <QPointerEvent>
#include <QQmlContext>
#include <QQuickItem>
#include <QQuickView>
#include <QRegion>
#include <QResizeEvent>
#include <QScreen>
#include <QtGui/qscreen_platform.h>
#include <QScopedValueRollback>
#include <QSocketNotifier>
#include <QStandardPaths>
#include <QSurfaceFormat>
#include <QTimer>
#include <QUrl>
#include <QWebChannel>
#include <QWebEngineDownloadRequest>
#include <QWebEngineNavigationRequest>
#include "auth_navigation.h"
#include <QWebEngineScript>
#include <QWindow>
#include <QtWebEngineQuick/qtwebenginequickglobal.h>
#include <QVariant>

#include <algorithm>
#include <cerrno>
#include <cmath>
#include <cstdio>
#include <functional>
#include <memory>
#include <optional>
#include <vector>
#include <signal.h>
#include <sys/ioctl.h>
#include <fcntl.h>
#include <unistd.h>

namespace {
constexpr qsizetype MaxInit = 96 * 1024 * 1024;
constexpr qsizetype MaxCommand = 8 * 1024 * 1024;
constexpr qsizetype MaxSiteImage = MaxCommand - 256;
constexpr qsizetype MaxWebsite = 256 * 1024;
constexpr qsizetype MaxRegions = 96;

bool isSite(const QUrl &url)
{
    return url.isValid() && url.scheme() == QStringLiteral("https")
        && url.host() == QStringLiteral("app.solvedexile.com")
        && url.port(-1) == -1 && url.userInfo().isEmpty();
}

bool isExternalHttp(const QUrl &url)
{
    return url.isValid() && !url.host().isEmpty() && url.userInfo().isEmpty()
        && url.toEncoded().size() <= 4096
        && (url.scheme() == QStringLiteral("https") || url.scheme() == QStringLiteral("http"));
}

void report(const QJsonObject &event)
{
    const QByteArray data = QJsonDocument(event).toJson(QJsonDocument::Compact) + '\n';
    if (std::fwrite(data.constData(), 1, size_t(data.size()), stdout) != size_t(data.size())
        || std::fflush(stdout) != 0)
        QCoreApplication::quit();
}

class WebsiteBridge final : public QObject {
    Q_OBJECT
public:
    explicit WebsiteBridge(std::function<QUrl()> url) : url_(std::move(url)) {}

public slots:
    void postMessage(const QString &body)
    {
        const QUrl current = url_();
        if (body.size() > MaxWebsite || body.toUtf8().size() > MaxWebsite || !isSite(current))
            return;
        // The controller checks the origin; it does not need callback
        // queries, fragments, or share-code URLs in its IPC messages.
        report({{"kind", "website"}, {"url", QStringLiteral("https://app.solvedexile.com/")}, {"body", body}});
    }

private:
    std::function<QUrl()> url_;
};

// Private QML control endpoint. This object is NOT registered with the web
// channel. The remote page only receives WebsiteBridge::postMessage.
class BrowserControl final : public QObject {
    Q_OBJECT
public:
    std::function<bool()> recentInput;
    std::function<void()> navigation;
    std::function<void(bool, QUrl)> loadingFinished;
    std::function<void(QWebEngineDownloadRequest *)> download;
    std::function<void()> terminated;
    std::function<void(bool)> authentication;

public slots:
    bool allowNavigation(const QUrl &destination, int type, bool mainFrame, const QUrl &current);
    bool openAuthentication(const QUrl &destination, bool userInitiated, const QUrl &current);
    bool allowAuthenticationNavigation(const QUrl &destination, bool mainFrame);
    bool authenticationReturned(const QUrl &url);
    QString authenticationOrigin(const QUrl &url);
    void reloadAccepted(const QString &updateToken) {
        report({{"kind", "reload-accepted"}, {"update_token", updateToken}});
    }
    void authenticationVisibility(bool active) { if (authentication) authentication(active); }
    void newWindowRequested(const QUrl &destination, bool userInitiated, const QUrl &current);
    void navigationStarted(const QUrl &destination, const QUrl &current);
    void loadFinished(bool success, const QUrl &url);
    void downloadRequested(QObject *request);
    void rendererTerminated();
    void evaluated(double id, const QVariant &result);

private:
    // The PoE provider begins with a first-party request before redirecting
    // to the official OAuth endpoint. Preserve only a short user-input grant
    // across that accepted navigation; never preserve arbitrary external URLs.
    QElapsedTimer authenticationIntent_;
};

bool BrowserControl::allowNavigation(const QUrl &destination, int type, bool mainFrame, const QUrl &current)
{
    if (isSite(destination)) {
        if (mainFrame && isSite(current) && recentInput && recentInput())
            authenticationIntent_.start();
        return true;
    }
    if (!mainFrame)
        return destination == QUrl(QStringLiteral("about:blank")) || destination.scheme() == QStringLiteral("https");
    if (qEnvironmentVariableIsSet("OVEREXILE_DEBUG_AUTH"))
        std::fprintf(stderr, "OverExile: blocked top-level navigation to %s\n",
                     qPrintable(overexile::authenticationOrigin(destination)));
    if (isSite(current) && type == QWebEngineNavigationRequest::LinkClickedNavigation
        && isExternalHttp(destination) && recentInput && recentInput())
        QDesktopServices::openUrl(destination);
    return false;
}

bool BrowserControl::openAuthentication(const QUrl &destination, bool userInitiated, const QUrl &current)
{
    const bool valid = overexile::startsSiteAuthentication(destination);
    const bool recent = recentInput && recentInput();
    const bool redirectedIntent = authenticationIntent_.isValid() && !authenticationIntent_.hasExpired(15000);
    if (qEnvironmentVariableIsSet("OVEREXILE_DEBUG_AUTH") && valid)
        std::fprintf(stderr, "OverExile: authentication request origin=%s trusted-input=%d\n",
                     qPrintable(overexile::authenticationOrigin(destination)), userInitiated || recent || redirectedIntent);
    const bool allowed = valid && (isSite(current) || redirectedIntent)
        && (userInitiated || recent || redirectedIntent);
    if (allowed)
        authenticationIntent_.invalidate();
    return allowed;
}

bool BrowserControl::allowAuthenticationNavigation(const QUrl &destination, bool mainFrame)
{
    if (!mainFrame)
        return destination == QUrl(QStringLiteral("about:blank")) || destination.scheme() == QStringLiteral("https");
    return overexile::authenticationNavigation(destination);
}

bool BrowserControl::authenticationReturned(const QUrl &url)
{
    return overexile::authenticationReturned(url);
}

QString BrowserControl::authenticationOrigin(const QUrl &url)
{
    return overexile::authenticationOrigin(url);
}

void BrowserControl::newWindowRequested(const QUrl &destination, bool userInitiated, const QUrl &current)
{
    if (isSite(current) && userInitiated && isExternalHttp(destination))
        QDesktopServices::openUrl(destination);
}

void BrowserControl::navigationStarted(const QUrl &destination, const QUrl &current)
{
    // A fragment-only link keeps the same document and has no new load
    // completion to acknowledge. A reload of the exact URL is different.
    if (destination != current && destination.adjusted(QUrl::RemoveFragment)
            == current.adjusted(QUrl::RemoveFragment))
        return;
    if (navigation) navigation();
}

void BrowserControl::loadFinished(bool success, const QUrl &url)
{
    if (loadingFinished) loadingFinished(success, url);
}

void BrowserControl::downloadRequested(QObject *request)
{
    if (download) {
        if (auto *item = qobject_cast<QWebEngineDownloadRequest *>(request))
            download(item);
    }
}

void BrowserControl::rendererTerminated()
{
    if (terminated) terminated();
}

void BrowserControl::evaluated(double id, const QVariant &result)
{
    QJsonObject event{{"kind", "evaluation"}, {"id", id}, {"value", QJsonValue::fromVariant(result)}};
    if (QJsonDocument(event).toJson(QJsonDocument::Compact).size() > 8 * 1024 * 1024)
        event["value"] = QJsonValue();
    report(event);
}

class BrowserWindow final : public QQuickView {
public:
    explicit BrowserWindow(bool overlay)
    {
        setFlags(overlay ? Qt::Window | Qt::FramelessWindowHint : Qt::Window);
        QSurfaceFormat format = QSurfaceFormat::defaultFormat();
        format.setAlphaBufferSize(8);
        setFormat(format);
        setColor(overlay ? QColor(Qt::transparent) : QColor(12, 15, 21));
        if (overlay)
            setProperty("_q_showWithoutActivating", true); // QWindow equivalent of WA_ShowWithoutActivating on X11.
        setTitle(QStringLiteral("OverExile"));
        setMinimumSize(QSize(1, 1));
        setResizeMode(QQuickView::SizeRootObjectToView);
        setPersistentGraphics(true);
        setPersistentSceneGraph(true);
    }

    QRect rect() const { return QRect(QPoint(0, 0), size()); }
    QWindow *windowHandle() { return this; }

    std::function<void()> resized;

protected:
    void resizeEvent(QResizeEvent *event) override
    {
        QQuickView::resizeEvent(event);
        if (resized)
            resized();
    }
};

// The projection is its own alpha-buffered raster Wayland surface. It
// deliberately does not use a QWidget, WebEngine texture, or the translucent
// RHI swapchain used for website panels. Every damaged pixel is replaced,
// including the previous frame's regions whose new alpha is zero.
class ProjectionWindow final : public QWindow {
public:
    explicit ProjectionWindow(bool wayland)
    {
        setTitle(QStringLiteral("OverExile projection"));
        setFlags(Qt::Window | Qt::FramelessWindowHint
                 | Qt::WindowTransparentForInput | Qt::WindowDoesNotAcceptFocus);
        setSurfaceType(QSurface::RasterSurface);
        QSurfaceFormat format = QSurfaceFormat::defaultFormat();
        format.setAlphaBufferSize(8);
        setFormat(format);
        if (wayland) {
            layer_ = LayerShellQt::Window::get(this);
            // KWin exposes the layer-shell utility role to its stacking script.
            layer_->setScope(QStringLiteral("utility"));
            layer_->setLayer(LayerShellQt::Window::LayerBottom);
            layer_->setExclusiveZone(-1);
            layer_->setActivateOnShow(false);
            layer_->setAnchors(LayerShellQt::Window::Anchors::fromInt(
                LayerShellQt::Window::AnchorTop | LayerShellQt::Window::AnchorLeft));
            layer_->setKeyboardInteractivity(LayerShellQt::Window::KeyboardInteractivityNone);
        }
        setMask(QRegion(-2, -2, 1, 1));
        backing_ = std::make_unique<QBackingStore>(this);
    }

    void place(QScreen *screen, const QPoint &offset, const QSize &size)
    {
        clearFrame();
        if (layer_) {
            layer_->setScreen(screen);
            layer_->setMargins(QMargins(offset.x(), offset.y(), 0, 0));
            layer_->setDesiredSize(size);
            resize(size);
        } else {
            setGeometry(QRect(screen->geometry().topLeft() + offset, size));
        }
    }

    void matchSize(const QSize &target)
    {
        if (size() == target)
            return;
        clearFrame();
        if (layer_)
            layer_->setDesiredSize(target);
        resize(target);
    }

    void setProjectionOpacity(int percent)
    {
        if (percent < 0 || percent > 100 || percent == projectionOpacity_)
            return;
        projectionOpacity_ = percent;
        renderNow();
    }

    void clearFrame()
    {
        if (!raster_.image().isNull()) {
            raster_.clear();
            renderedViewport_ = {};
            renderNow();
        }
    }

    // The Qt platform coalesces requestUpdate() against its frame callback.
    // A single presentation callback consumes the controller's newest frame,
    // never every projection received during one stdin read.
    std::function<bool()> presentLatest;

    void scheduleFrame()
    {
        if (isExposed())
            requestUpdate();
    }

    void setFrame(const QJsonObject &projection, const QImage *source, quint64 generation)
    {
        QElapsedTimer timer;
        timer.start();
        renderedViewport_ = size();
        if (!raster_.render(size(), devicePixelRatio(), projection, source))
            raster_.clear();
        const qint64 rasterNs = timer.nsecsElapsed();
        renderNow();
        const qint64 presentNs = timer.nsecsElapsed();
        if (qEnvironmentVariableIsSet("OVEREXILE_PROFILE_PROJECTION"))
            std::fprintf(stderr, "projection-present generation=%llu raster_ms=%.3f commit_ms=%.3f\n",
                         static_cast<unsigned long long>(generation),
                         rasterNs/1e6, (presentNs-rasterNs)/1e6);
        if (qEnvironmentVariableIsSet("OVEREXILE_DEBUG_SURFACE"))
            report({{"kind", "projection-presented"}, {"generation", double(generation)},
                    {"render_ms", presentNs/1e6}});
    }

protected:
    void exposeEvent(QExposeEvent *) override
    {
        if (isExposed()) {
            // A remapped surface or backing buffer is not known to contain
            // the prior frame. Force the first paint to cover all pixels.
            damageViewport_={};
            if (!presentLatest || !presentLatest())
                renderNow();
        }
    }

    void resizeEvent(QResizeEvent *) override
    {
        if (renderedViewport_ != size())
            raster_.clear();
        damageViewport_={};
        renderNow();
    }

    bool event(QEvent *e) override
    {
        if (e->type() == QEvent::UpdateRequest) {
            if (presentLatest)
                presentLatest();
            return true;
        }
        return QWindow::event(e);
    }

private:
    void renderNow()
    {
        if (!isExposed() || size().isEmpty())
            return;
        backing_->resize(size());
        const QRect target(QPoint(0, 0), size());
        const auto &image=raster_.image();
        const bool exact=devicePixelRatio()==1 && (image.isNull() || image.size()==size());
        const QRegion current=exact?raster_.damage():QRegion(target);
        // Repaint the union of the previous and current frame's conservative
        // alpha bounds. Every painted region is still replaced (including
        // transparent pixels). Full first map/resize or non-1x fallback.
        const QRegion dirty=exact && damageViewport_==size()
            ? previousDamage_.united(current) : QRegion(target);
        if (dirty.isEmpty())
            return;
        backing_->beginPaint(dirty);
        {
            QPainter painter(backing_->paintDevice());
            painter.setCompositionMode(QPainter::CompositionMode_Source);
            if (exact) {
                for (const auto &rect:dirty) {
                    if (image.isNull()) painter.fillRect(rect,Qt::transparent);
                    else painter.drawImage(rect,image,rect);
                }
            } else {
                painter.fillRect(target, Qt::transparent);
                if (!image.isNull()) painter.drawImage(QRectF(target),image);
            }
            if (projectionOpacity_ < 100) {
                painter.setCompositionMode(QPainter::CompositionMode_DestinationIn);
                const QColor alpha(0, 0, 0, qRound(255.0 * projectionOpacity_ / 100));
                for (const auto &rect : dirty)
                    painter.fillRect(rect, alpha);
            }
        }
        backing_->endPaint();
        backing_->flush(dirty, this);
        previousDamage_=current;
        damageViewport_=size();
    }

    std::unique_ptr<QBackingStore> backing_;
    LayerShellQt::Window *layer_ = nullptr;
    int projectionOpacity_ = 100;
    overexile::ProjectionRaster raster_;
    QSize renderedViewport_,damageViewport_;
    QRegion previousDamage_;
};

std::optional<quint64> jsonId(const QJsonValue &value)
{
    const double id = overexile::number(value);
    if (!std::isfinite(id) || id < 0 || id > 9007199254740991.0 || std::floor(id) != id)
        return {};
    return quint64(id);
}

class Host final : public QObject {
public:
    explicit Host(QObject *parent = nullptr) : QObject(parent)
    {
        stacking_.changed = [this]() { stackingChanged(); };
        const int flags = fcntl(STDIN_FILENO, F_GETFL, 0);
        if (flags < 0 || fcntl(STDIN_FILENO, F_SETFL, flags | O_NONBLOCK) < 0) {
            QTimer::singleShot(0, this, [this]() { fail("cannot read private stdin"); });
            return;
        }
        input_ = std::make_unique<QSocketNotifier>(STDIN_FILENO, QSocketNotifier::Read);
        connect(input_.get(), &QSocketNotifier::activated, this, [this]() { readInput(); });
    }

    ~Host() override { stacking_.stop(); releaseHotkey(false); }

private:
    void stop(int status)
    {
        if (stopping_)
            return;
        stopping_ = true;
        cancelKeyboardFocus();
        const bool compositorCleanup = stacking_.stop();
        releaseHotkey(false);
        if (input_)
            input_->setEnabled(false);
        clearProjection();
        if (projection_)
            projection_->hide();
        if (window_)
            window_->hide();
        report({{"kind", "closed"}});
        // Allow the compositor to observe the explicit stop and restore the
        // stacking constraints. If the process dies, KWin removes them with its windows.
        if (compositorCleanup)
            QTimer::singleShot(200, this, [status]() { QCoreApplication::exit(status); });
        else
            QCoreApplication::exit(status);
    }

    void fail(const char *message)
    {
        std::fprintf(stderr, "OverExile KDE host: %s\n", message);
        stop(1);
    }

    void readInput()
    {
        if (readingInput_ || stopping_)
            return;
        QScopedValueRollback<bool> reading(readingInput_, true);
        QElapsedTimer budget;
        budget.start();
        char chunk[65536];
        // Pipes can return just a few KiB per read. Drain a bounded
        // time/byte batch rather than interrupting after 16 tiny reads,
        // which used to leave large projection lines queued across frames.
        for (int count = 0; count < 256 && !stopping_; ++count) {
            ssize_t bytes = ::read(STDIN_FILENO, chunk, sizeof chunk);
            if (bytes == 0) {
                if (!pending_.isEmpty())
                    fail("incomplete command before EOF");
                else
                    stop(0);
                return;
            }
            if (bytes < 0) {
                if (errno == EINTR)
                    continue;
                if (errno != EAGAIN && errno != EWOULDBLOCK)
                    fail("private stdin read failed");
                return;
            }
            pending_.append(chunk, bytes);
            while (!stopping_) {
                const auto end = pending_.indexOf('\n', pendingScan_);
                const auto limit = initialized_ ? MaxCommand : MaxInit;
                if (end < 0) {
                    if (pending_.size() > limit)
                        fail("command exceeds size limit");
                    // Avoid rescanning megabytes of an unfinished PNG line
                    // every time another small pipe chunk becomes readable.
                    pendingScan_ = pending_.size();
                    break;
                }
                if (end > limit) {
                    fail("command exceeds size limit");
                    return;
                }
                const QByteArray line = pending_.left(end);
                pending_.remove(0, end + 1);
                pendingScan_ = 0;
                const auto parsed = QJsonDocument::fromJson(line);
                if (!parsed.isObject()) {
                    fail("invalid JSON command");
                    return;
                }
                command(parsed.object());
            }
            if (budget.elapsed() >= 12)
                return;
        }
    }

    bool inputBacklogged() const
    {
        int available = 0;
        return ioctl(STDIN_FILENO, FIONREAD, &available) == 0 && available > 0;
    }

    void initialize(const QJsonObject &object)
    {
        const QUrl url(object.value("url").toString(), QUrl::StrictMode);
        const QString dataDir = object.value("data_dir").toString();
        const QJsonValue script = object.value("script");
        if (!isSite(url) || dataDir.isEmpty() || !QDir::isAbsolutePath(dataDir)
            || !script.isString() || !object.value("planner_only").isBool()) {
            fail("invalid init (expected the exact secure site and an absolute profile path)");
            return;
        }
        QFile channelJs(QStringLiteral(":/qtwebchannel/qwebchannel.js"));
        if (!channelJs.open(QIODevice::ReadOnly)) {
            fail("Qt WebChannel JavaScript resource unavailable");
            return;
        }
        const QDir directory(dataDir);
        if (!QDir().mkpath(directory.filePath("storage"))
            || !QDir().mkpath(directory.filePath("cache"))) {
            fail("cannot create the isolated browser profile");
            return;
        }
        plannerOnly_ = object.value("planner_only").toBool();
        const bool wayland = QGuiApplication::platformName().startsWith(QStringLiteral("wayland"));
        ready_ = plannerOnly_;
        window_ = std::make_unique<BrowserWindow>(!plannerOnly_);
        window_->resize(plannerOnly_ ? QSize(1280, 800) : QSize(1600, 900));
        control_ = std::make_unique<BrowserControl>();
        bridge_ = std::make_unique<WebsiteBridge>([this]() { return pageUrl(); });
        control_->recentInput = [this]() { return recentUserInput(); };
        control_->download = [this](QWebEngineDownloadRequest *request) { download(request); };
        control_->authentication = [this](bool active) {
            authenticationActive_ = active;
            cancelKeyboardFocus();
            hotkeyRequested_ = false;
            releaseHotkey(true);
            lastUserInput_.invalidate();
            clearProjection();
            // Cancel and declined beforeunload requests keep the original
            // document. Accepted navigation invalidates its layout below.
            applyVisibility();
            report({{"kind", "authentication"}, {"active", active}});
        };
        control_->terminated = [this]() { if (!stopping_) fail("Chromium renderer terminated"); };
        control_->navigation = [this]() {
            if (stopping_) return;
            navigationPending_ = !plannerOnly_;
            resetDocumentPresentation();
        };
        control_->loadingFinished = [this](bool success, const QUrl &loadedUrl) {
            if (stopping_) return;
            const bool wasPending = navigationPending_;
            navigationPending_ = false;
            // The outgoing document can still post a valid layout after
            // navigation starts. Do not let that layout authorize a new
            // document whose startup opacity gate has not been released.
            // Invalidate again at actual completion, before reporting the
            // load or accepting the current document's fresh heartbeat.
            if (!plannerOnly_ && (wasPending || (success && isSite(loadedUrl))))
                resetDocumentPresentation();
            if (success && isSite(loadedUrl))
                report({{"kind", "loaded"}});
            else if (wasPending || plannerOnly_)
                std::fprintf(stderr, "OverExile KDE host: live page did not finish loading\n");
        };

        // Install the IPC shim synchronously at document creation, even
        // though the transport handshake is asynchronous. Buffered bridge
        // snapshots are bounded and never sent from unrelated frames.
        QString initialization = QStringLiteral(R"JS(
(() => {
    'use strict';
    if (location.origin !== 'https://app.solvedexile.com' || window.top !== window) return;
    // QtWayland does not implement the compositor's optional alpha
    // modifier on all builds. Hide page composition at document start
    // without hiding the Chromium widget (that would yield a zero viewport).
    let hostReady = false;
    let startupStyle = null;
    function syncStartupStyle() {
        if (hostReady) {
            if (startupStyle) startupStyle.remove();
            return;
        }
        if (!document.documentElement) return;
        if (!startupStyle) {
            startupStyle = document.createElement('style');
            startupStyle.textContent = 'html { opacity: 0 !important; }';
            startupStyle.setAttribute('data-overexile-host-loading', '');
        }
        if (!startupStyle.isConnected)
            (document.head || document.documentElement).appendChild(startupStyle);
    }
    const startupObserver = new MutationObserver(syncStartupStyle);
    function setHostReady(value) {
        hostReady = value === true;
        if (hostReady) startupObserver.disconnect();
        else startupObserver.observe(document, {childList: true, subtree: true});
        syncStartupStyle();
    }
    Object.defineProperty(window, '__overexileHostReady', {value: setHostReady});
    let nativeBridge = null;
    const pending = [];
    Object.defineProperty(window, 'ipc', {
        value: Object.freeze({
            postMessage(text) {
                if (typeof text !== 'string' || text.length > 262144) return;
                if (nativeBridge) nativeBridge.postMessage(text);
                else if (pending.length < 16) pending.push(text);
            }
        })
    });
)JS");
        initialization += plannerOnly_ ? QStringLiteral("setHostReady(true);\n")
                                       : QStringLiteral("setHostReady(false);\nwindow.__overexileNativePanelOpacity=true;\n");
        // Native HTML select popups cannot reliably survive a layer-shell
        // parent on Qt Wayland. Adapt the site's real select options with
        // an in-document menu only in this host, not ordinary planners.
        if (!plannerOnly_ && wayland)
            initialization += QStringLiteral("window.__overexileNativeListboxes=true;\n");
        initialization += QString::fromUtf8(channelJs.readAll());
        initialization += QStringLiteral(R"JS(
    let attempts = 0;
    function connectNative() {
        if (typeof qt === 'undefined' || !qt.webChannelTransport) {
            if (++attempts < 100) setTimeout(connectNative, 50);
            return;
        }
        new QWebChannel(qt.webChannelTransport, channel => {
            nativeBridge = channel.objects.bridge;
            if (nativeBridge) for (const text of pending.splice(0)) nativeBridge.postMessage(text);
        });
    }
    connectNative();
)JS");
        initialization += '\n' + script.toString() + QStringLiteral("\n})();\n");
        QWebEngineScript injected;
        injected.setName(QStringLiteral("OverExile bridge"));
        injected.setInjectionPoint(QWebEngineScript::DocumentCreation);
        injected.setWorldId(QWebEngineScript::MainWorld);
        injected.setRunsOnSubFrames(false);
        injected.setSourceCode(initialization);
        QWindow *handle = window_->windowHandle();
        if (!plannerOnly_ && wayland) {
            // Keep WebEngine's chooser in this process. A GTK or desktop
            // portal dialog has no QWindow for our visibility and stacking
            // handlers to follow over the fullscreen game.
            QCoreApplication::setAttribute(Qt::AA_DontUseNativeDialogs);
            shell_ = LayerShellQt::Window::get(handle);
            shell_->setScope(QStringLiteral("overexile"));
            shell_->setLayer(LayerShellQt::Window::LayerBottom);
            shell_->setExclusiveZone(-1);
            shell_->setActivateOnShow(false);
            shell_->setAnchors(LayerShellQt::Window::Anchors::fromInt(
                LayerShellQt::Window::AnchorTop | LayerShellQt::Window::AnchorLeft));
            shell_->setKeyboardInteractivity(LayerShellQt::Window::KeyboardInteractivityNone);
            shell_->setDesiredSize(window_->size());
            connect(qGuiApp, &QGuiApplication::screenRemoved, this, [this](QScreen *screen) {
                if (configured_ && shell_->screen() == screen)
                    suspendPresentation();
                scheduleOutputCheck();
            });
            connect(qGuiApp, &QGuiApplication::screenAdded, this, [this]() { scheduleOutputCheck(); });
        }
        if (!plannerOnly_) {
            projection_ = std::make_unique<ProjectionWindow>(wayland);
            projection_->presentLatest = [this]() { return presentProjection(); };
            projection_->resize(window_->size());
        }
        // Set an initial click-through mask before the first map. Qt 6.11's
        // Wayland backing surface can be absent during a platform-screen
        // recreation; subsequent masks wait for exposure instead.
        handle->setMask(QRegion(-2, -2, 1, 1));
        qApp->installEventFilter(this);
        connect(qGuiApp, &QGuiApplication::focusWindowChanged, this,
                [this](QWindow *) {
                    scheduleNativeDialogCheck();
                    publishFocus();
                });
        connect(handle, &QWindow::screenChanged, this, [this](QScreen *) {
            publishGeometry();
            applyRegions();
        });
        auto *context = window_->rootContext();
        context->setContextProperty(QStringLiteral("nativeControl"), control_.get());
        context->setContextProperty(QStringLiteral("nativeBridge"), bridge_.get());
        context->setContextProperty(QStringLiteral("nativeStorage"), directory.filePath("storage"));
        context->setContextProperty(QStringLiteral("nativeCache"), directory.filePath("cache"));
        context->setContextProperty(QStringLiteral("plannerOnly"), plannerOnly_);
        context->setContextProperty(QStringLiteral("nativeStartup"), QVariant::fromValue(injected));
        window_->setSource(QUrl(QStringLiteral("qrc:/overexile/browser.qml")));
        if (!window_->rootObject() || window_->status() != QQuickView::Ready) {
            fail("cannot initialize Qt Quick WebEngine view");
            return;
        }
        window_->resized = [this]() { resized(); };
        initialized_ = true;
        resized();
        visible_ = plannerOnly_;
        applyVisibility();
        invokeBrowser("nativeLoad", QVariant(url));
        publishFocus();
        // A spawned process alone does not prove the Qt browser initialized.
        // A release relaunch is acknowledged only after this event.
        report({{"kind", "initialized"}});
    }

    void command(const QJsonObject &object)
    {
        const auto cmd = object.value("cmd").toString();
        if (cmd == QStringLiteral("quit")) {
            stop(0);
            return;
        }
        if (!initialized_) {
            if (cmd == QStringLiteral("init"))
                initialize(object);
            else
                fail("expected init as the first command");
            return;
        }
        if (cmd == QStringLiteral("request-reload")) {
            invokeBrowser("nativeRequestReload", object.value("update_token").toString());
        } else if (cmd == QStringLiteral("language") && object.value("messages").isObject()) {
            // Only the controller supplies this bundled catalog. The website
            // may select a supported locale, never a native label or template.
            messages_ = object.value("messages").toObject().toVariantMap();
            window_->rootObject()->setProperty("messages", messages_);
            if (projection_)
                projection_->setTitle(translated(QStringLiteral("OverExile projection")));
            if (hotkeyAction_)
                hotkeyAction_->setText(translated(QStringLiteral("Search Solved Exile")));
        } else if (cmd == QStringLiteral("configure")) {
            configure(object);
        } else if (cmd == QStringLiteral("unconfigure")) {
            suspendPresentation();
        } else if (cmd == QStringLiteral("show") && object.value("visible").isBool()) {
            visible_ = object.value("visible").toBool();
            if (!visible_) {
                hotkeyRequested_ = false;
                releaseHotkey(true);
                lastUserInput_.invalidate();
                cancelKeyboardFocus();
                regions_ = {};
                visualRegions_ = {};
                panelOpacities_ = {};
                guideButtons_ = {};
                mode_.clear();
                guideEditing_ = false;
                lastPointerPress_ = 0;
            }
            applyVisibility();
        } else if (cmd == QStringLiteral("ready") && object.value("ready").isBool()) {
            // An early snapshot may still belong to the outgoing page.
            // Keep both native masks empty until a new document completes.
            ready_ = object.value("ready").toBool() && !navigationPending_;
            if (!ready_) {
                hotkeyRequested_ = false;
                lastPointerPress_ = 0;
                cancelKeyboardFocus();
                releaseHotkey(true);
            }
            applyVisibility();
        } else if (cmd == QStringLiteral("hotkey-enabled") && object.value("enabled").isBool()) {
            hotkeyRequested_ = object.value("enabled").toBool();
            updateHotkey();
        } else if (cmd == QStringLiteral("regions") && object.value("rects").isArray()) {
            const auto rects = object.value("rects").toArray();
            const auto visuals = object.value("visual_rects");
            const auto visualRects = visuals.isArray() ? visuals.toArray() : rects;
            const auto cutouts = object.value("guide_cutouts").toArray();
            const auto fades = object.value("panel_opacities").toArray();
            if (rects.size() > MaxRegions || visualRects.size() > MaxRegions || cutouts.size() > MaxRegions || fades.size() > MaxRegions) {
                fail("too many native regions");
                return;
            }
            const QString mode = object.value("mode").toString();
            // A visual-only crop (for example a tooltip) changes composition
            // above the native projection, not the interactive tree layout.
            // Keep the current raster until the controller supplies its next
            // clipped frame, rather than blinking all registered highlights.
            const QJsonValue revision = object.value("revision");
            const bool layoutChanged = mode_ != mode || (revision.isDouble()
                ? revision != regionRevision_ : regions_ != rects);
            regionRevision_ = revision;
            const bool wasEditing = guideEditing_;
            regions_ = rects;
            visualRegions_ = visualRects;
            panelOpacities_ = fades;
            if (projection_)
                projection_->setProjectionOpacity(object.value("projection_opacity").toInt(100));
            mode_ = mode;
            const auto buttons = object.value("guide_buttons").toArray();
            guideButtons_ = buttons.size() == 2 ? regionFromRects(buttons) : QRegion();
            guideFrame_ = mode == QStringLiteral("guide") ? object.value("guide_frame") : QJsonValue();
            guideColors_ = object.value("guide_colors").toArray();
            guideCutouts_ = mode == QStringLiteral("guide") ? cutouts : QJsonArray();
            guideEditing_ = guideFrame_.isObject() && object.value("guide_editing").toBool();
            if (mode_ == QStringLiteral("collapsed")) {
                hotkeyRequested_ = false;
                cancelKeyboardFocus();
                releaseHotkey(true);
            }
            if (layoutChanged || visualRects.isEmpty() || mode_ == QStringLiteral("guide")
                || mode_ == QStringLiteral("planner") || mode_ == QStringLiteral("collapsed"))
                clearProjection();
            applyRegions();
            const auto sincePress = QDateTime::currentMSecsSinceEpoch() - lastPointerPress_;
            if (shell_ && guideEditing_ && !wasEditing && keyboardEligible_ && sincePress >= 0 && sincePress <= 750)
                requestBrowserFocus(false);
        } else if (cmd == QStringLiteral("script") && object.value("script").isString()) {
            const bool panel = object.value("latest").toString() == QStringLiteral("game-panel");
            runBrowserScript(object.value("script").toString(), panel ? "nativeSetGamePanel" : "nativeRun");
        } else if (cmd == QStringLiteral("site-image")) {
            storeSiteImage(object);
        } else if (cmd == QStringLiteral("projection")) {
            updateProjection(object);
        } else if (cmd == QStringLiteral("evaluate") && object.value("script").isString() && object.value("id").isDouble()) {
            const double id=object.value("id").toDouble();
            if (isSite(pageUrl()) && std::isfinite(id) && id >= 1 && id < 9007199254740991.0
                && window_->rootObject()) {
                if (!QMetaObject::invokeMethod(window_->rootObject(), "nativeEval",
                    Q_ARG(QVariant, QVariant(object.value("script").toString())),
                    Q_ARG(QVariant, QVariant(id))))
                    report({{"kind","evaluation"},{"id",id},{"value",QJsonValue()}});
            } else {
                report({{"kind","evaluation"},{"id",id},{"value",QJsonValue()}});
            }
        } else {
            fail("unknown or malformed command");
        }
    }

    void storeSiteImage(const QJsonObject &command)
    {
        if (!projection_)
            return;
        const auto id = jsonId(command.value("frame_id"));
        if (!id)
            return;
        siteImages_.erase(std::remove_if(siteImages_.begin(), siteImages_.end(),
            [&](const auto &item) { return item.first == *id; }), siteImages_.end());
        const QString data = command.value("data_url").toString();
        const QString prefix = QStringLiteral("data:image/png;base64,");
        if (!data.startsWith(prefix) || data.size() > MaxSiteImage)
            return;
        auto decoded = QByteArray::fromBase64Encoding(data.mid(prefix.size()).toLatin1(),
                                                     QByteArray::AbortOnBase64DecodingErrors);
        if (!decoded)
            return;
        QBuffer buffer(&decoded.decoded);
        if (!buffer.open(QIODevice::ReadOnly))
            return;
        QImageReader reader(&buffer, "png");
        // Inspect dimensions before allocating decoded pixels. Geometry
        // captures remain at 1920px; the sparse Node power image retains
        // native-resolution labels (up to a bounded 4096px bitmap).
        const QSize dimensions = reader.size();
        if (dimensions.isEmpty() || dimensions.width() > 4096 || dimensions.height() > 4096
            || qint64(dimensions.width()) * dimensions.height() > 16 * 1024 * 1024)
            return;
        QImage image = reader.read();
        if (image.isNull() || image.size() != dimensions)
            return;
        image = image.convertToFormat(QImage::Format_ARGB32_Premultiplied);
        if (image.isNull())
            return;
        if (siteImages_.size() == 2)
            siteImages_.erase(siteImages_.begin());
        siteImages_.emplace_back(*id, std::move(image));
    }

    bool projectionEligible() const
    {
        return projection_ && !interactionBlocked() && visible_ && ready_ && visualInitialized_ && !lastVisualRegion_.isEmpty()
            && mode_ != QStringLiteral("planner") && mode_ != QStringLiteral("collapsed") && mode_ != QStringLiteral("guide");
    }

    void clearProjection(std::optional<quint64> generation = {})
    {
        projectionMailbox_.clear(generation);
        if (projection_)
            projection_->clearFrame();
    }

    bool presentProjection()
    {
        if (stopping_ || !projectionEligible() || !projection_->isExposed())
            return false;
        // A native expose can occur while an input command is being handled.
        // Never re-enter the parser or consume an intermediate frame there.
        if (readingInput_) {
            projection_->scheduleFrame();
            return false;
        }
        // Prefer the newest command already waiting in the private pipe to
        // the intermediate frame that happened to schedule this update.
        if (inputBacklogged())
            readInput();
        if (stopping_ || !projectionEligible())
            return false;
        // Give an active burst another bounded chance to drain, without
        // starving presentation if the controller continuously sends data.
        if (inputBacklogged() && lastProjectionPresent_.isValid()
            && lastProjectionPresent_.elapsed() < 24) {
            projection_->scheduleFrame();
            return false;
        }
        const auto next = projectionMailbox_.take();
        if (!next)
            return false;
        // Resolve the image at presentation time, not when enqueued. A
        // deferred frame never owns a dangling pointer into the 2-image
        // cache, nor keeps an evicted third image alive.
        const auto id = jsonId(next->projection.value("frame_id"));
        const QImage *source = nullptr;
        if (id) {
            const auto it = std::find_if(siteImages_.begin(), siteImages_.end(),
                [&](const auto &item) { return item.first == *id; });
            if (it != siteImages_.end())
                source = &it->second;
        }
        projection_->setFrame(next->projection, source, next->generation);
        lastProjectionPresent_.start();
        return true;
    }

    void updateProjection(const QJsonObject &command)
    {
        if (!projection_)
            return;
        const auto generation = jsonId(command.value("generation"));
        const auto value = command.value("projection");
        // A null clear is unconditional (Rust deliberately uses generation
        // zero for resets), and preserves the monotonic acceptance watermark.
        if (value.isNull() || !value.isObject()) {
            clearProjection(generation);
            return;
        }
        if (!generation)
            return;
        const bool eligible = projectionEligible();
        if (!projectionMailbox_.submit(*generation, value.toObject(), eligible))
            return;
        if (!eligible) {
            clearProjection();
            return;
        }
        projection_->scheduleFrame();
    }

    void suspendPresentation()
    {
        if (!configured_ || !shell_)
            return;
        configured_ = false;
        ready_ = false;
        hotkeyRequested_ = false;
        lastUserInput_.invalidate();
        lastPointerPress_ = 0;
        stacking_.setTarget(0, {});
        applyVisibility();
    }

    void scheduleOutputCheck()
    {
        if (outputCheckQueued_ || stopping_)
            return;
        // Qt may deliver both layer closes and multiple screen changes in one
        // dispatch. Let the controller supply its current game bounds afterwards.
        outputCheckQueued_ = true;
        QTimer::singleShot(0, this, [this]() {
            outputCheckQueued_ = false;
            if (!stopping_)
                report({{"kind", "outputs-changed"}});
        });
    }

    void configure(const QJsonObject &object)
    {
        const auto targetValue = object.value("target_id");
        const auto targetId = targetValue.isUndefined() ? std::optional<quint64>(0) : jsonId(targetValue);
        if (!targetId || *targetId > 0xffffffffULL) {
            fail("invalid XWayland target id");
            return;
        }
        for (const auto *key : {"x", "y", "width", "height"}) {
            if (!object.value(key).isDouble() || !std::isfinite(object.value(key).toDouble())) {
                fail("invalid target geometry");
                return;
            }
        }
        const QRectF physical(object["x"].toDouble(), object["y"].toDouble(),
                              object["width"].toDouble(), object["height"].toDouble());
        if (physical.width() < 1 || physical.height() < 1
            || physical.width() > 32768 || physical.height() > 32768
            || std::abs(physical.x()) > 65536 || std::abs(physical.y()) > 65536) {
            fail("target geometry outside the supported range");
            return;
        }
        QScreen *screen = shell_ ? nullptr : QGuiApplication::primaryScreen();
        double largestArea = 0;
        // The controller sends physical XWayland game bounds; Qt layer-shell
        // margins and sizes are logical units relative to the chosen output.
        for (QScreen *candidate : QGuiApplication::screens()) {
#if QT_CONFIG(wayland)
            if (shell_) {
                const auto *native = candidate->nativeInterface<QNativeInterface::QWaylandScreen>();
                if (!native || !native->output())
                    continue; // Qt keeps a placeholder QScreen after the last output disappears.
            }
#endif
            const QRect g = candidate->geometry();
            const qreal scale = candidate->devicePixelRatio();
            const QRectF output(g.x() * scale, g.y() * scale,
                                g.width() * scale, g.height() * scale);
            const QRectF overlap = output.intersected(physical);
            const double area = overlap.width() * overlap.height();
            if (area > largestArea) {
                largestArea = area;
                screen = candidate;
            }
        }
        if (!screen) {
            suspendPresentation();
            return;
        }
        QWindow *handle = window_->windowHandle();
        const bool changedScreen = shell_ ? shell_->screen() != screen : handle->screen() != screen;
        if (shell_) {
            if (stacking_.target() != *targetId || changedScreen) {
                cancelKeyboardFocus();
                if (QGuiApplication::focusWindow() == handle)
                    releaseFocusedBrowser();
            }
            stacking_.setTarget(quint32(*targetId), screen->name());
        }
        clearProjection();
        if (projection_ && changedScreen)
            projection_->hide();
        if (changedScreen && window_->isVisible()) {
            if (handle->isExposed())
                handle->setMask(QRegion(-2, -2, 1, 1));
            window_->hide();
        }
        // LayerShellQt's screen property selects the compositor output.
        // QWindow::setScreen would destroy and recreate the backing EGL
        // platform window, which is unsafe for a native WebEngine widget.
        if (changedScreen && !shell_)
            handle->setScreen(screen);
        const qreal scale = std::max(qreal(1), screen->devicePixelRatio());
        const QPoint offset(qRound(physical.x() / scale - screen->geometry().x()),
                            qRound(physical.y() / scale - screen->geometry().y()));
        const QSize size(std::max(1, qRound(physical.width() / scale)),
                         std::max(1, qRound(physical.height() / scale)));
        if (projection_)
            projection_->place(screen, offset, size);
        if (shell_) {
            shell_->setScreen(screen);
            shell_->setMargins(QMargins(offset.x(), offset.y(), 0, 0));
            shell_->setDesiredSize(size);
            window_->resize(size);
        } else {
            window_->setGeometry(QRect(screen->geometry().topLeft() + offset, size));
        }
        // Map the layer surfaces only after their first real target output
        // and size are configured. Their initial contents remain transparent.
        configured_ = true;
        resized();
        applyVisibility();
        // An acknowledgement is required even if just the layer output or
        // margins changed without changing logical viewport dimensions.
        publishGeometry(true);
    }

    QUrl pageUrl() const
    {
        if (!window_ || !window_->rootObject())
            return {};
        return window_->rootObject()->property("pageUrl").toUrl();
    }

    void invokeBrowser(const char *method)
    {
        if (window_ && window_->rootObject())
            QMetaObject::invokeMethod(window_->rootObject(), method);
    }

    void invokeBrowser(const char *method, const QVariant &argument)
    {
        if (window_ && window_->rootObject())
            QMetaObject::invokeMethod(window_->rootObject(), method, Q_ARG(QVariant, argument));
    }

    void runBrowserScript(const QString &script, const char *method = "nativeRun")
    {
        if (isSite(pageUrl()))
            invokeBrowser(method, QVariant(script));
    }

    void resetDocumentPresentation()
    {
        invokeBrowser("nativeResetGamePanel");
        report({{"kind", "navigation"}});
        cancelKeyboardFocus();
        hotkeyRequested_ = false;
        releaseHotkey(true);
        lastUserInput_.invalidate();
        siteImages_.clear();
        clearProjection();
        if (!plannerOnly_) {
            ready_ = false;
            regions_ = {};
            visualRegions_ = {};
            panelOpacities_ = {};
            guideButtons_ = {};
            mode_.clear();
            guideEditing_ = false;
            lastPointerPress_ = 0;
            applyVisibility();
        }
    }

    void applyVisibility()
    {
        if (!window_)
            return;
        // Keep one live WebEngine item throughout all planner/game modes.
        // The native visual crops (rather than QWidget opacity) decide which
        // pixels the compositor can see during readiness and transitions.
        runBrowserScript(ready_ ? QStringLiteral("window.__overexileHostReady?.(true)")
                                : QStringLiteral("window.__overexileHostReady?.(false)"));
        applyRegions();
        // A logical hide is not a Wayland unmap. Keep already configured
        // layer surfaces mapped with no pixels, pointer input, keyboard or
        // global hotkey. This avoids KWin window-add/remove animations and
        // Chromium/scenegraph recreation on every tree/focus transition.
        const bool show = visible_ && !authenticationActive_ && !focusResetPending_;
        // Chromium on X11 has a zero-size viewport until its first expose.
        // A transparent, unmanaged warm-up surface can render the hidden page
        // without entering the taskbar, taking focus or receiving game input.
        const bool warm = !shell_ && !plannerOnly_ && configured_ && !show && !focusResetPending_;
        if (warm != warmingBrowser_) {
            window_->hide();
            const auto flags = Qt::FramelessWindowHint | Qt::Window;
            window_->setFlags(warm ? flags | Qt::BypassWindowManagerHint | Qt::WindowDoesNotAcceptFocus
                                          | Qt::WindowTransparentForInput : flags);
            window_->setOpacity(warm ? 0.0 : 1.0);
            warmingBrowser_ = warm;
        }
        const bool mapped = shell_ ? configured_ : show;
        if (projection_) {
            if (!ready_ || !visible_ || interactionBlocked())
                clearProjection();
            projection_->setVisible(mapped);
        }
        window_->setVisible((mapped || warm) && !focusResetPending_);
        invokeBrowser("nativeKeepActive");
        applyRegions();
        publishFocus();
        QTimer::singleShot(0, this, [this]() {
            if (window_ && !stopping_) {
                invokeBrowser("nativeKeepActive");
                applyRegions();
            }
        });
    }

    QRegion regionFromRects(const QJsonArray &rects) const
    {
        QRegion region;
        const int width = window_->width(), height = window_->height();
        for (const auto &value : rects) {
            if (!value.isObject())
                continue;
            const auto rect = value.toObject();
            const double x = rect["x"].toDouble(NAN), y = rect["y"].toDouble(NAN);
            const double w = rect["width"].toDouble(NAN), h = rect["height"].toDouble(NAN);
            if (!std::isfinite(x) || !std::isfinite(y) || !std::isfinite(w)
                || !std::isfinite(h) || w <= 0 || h <= 0)
                continue;
            const int l = int(std::floor(std::clamp(x, 0.0, double(width))));
            const int t = int(std::floor(std::clamp(y, 0.0, double(height))));
            const int r = int(std::ceil(std::clamp(x + w, 0.0, double(width))));
            const int b = int(std::ceil(std::clamp(y + h, 0.0, double(height))));
            if (r > l && b > t)
                region += QRect(l, t, r - l, b - t);
        }
        return region;
    }

    void applyRegions()
    {
        if (!window_)
            return;
        QRegion input, visual, frameCrops;
        QRect frame;
        if (ready_ && visible_ && !interactionBlocked() && (!shell_ || configured_)) {
            if (plannerOnly_) {
                input = visual = QRegion(window_->rect());
            } else {
                input = regionFromRects(regions_);
                visual = regionFromRects(visualRegions_);
                if (mode_ == QStringLiteral("guide") && !visual.isEmpty()) {
                    frame = regionFromRects(QJsonArray{guideFrame_}).boundingRect();
                    const auto cutouts = regionFromRects(guideCutouts_);
                    input -= cutouts;
                    visual -= cutouts;
                    frameCrops = QRegion(frame) - cutouts;
                }
            }
        }
        // QRegion decomposes the union into disjoint rectangles. Crops must
        // not overlap, or translucent website pixels would blend twice.
        // Fail closed if a pathological layout yields too many textures.
        constexpr int MaxCrops = 256;
        if (visual.rectCount() + frameCrops.rectCount() > MaxCrops || (!plannerOnly_ && visual.isEmpty() && frameCrops.isEmpty())) {
            visual = {};
            input = {};
            frame = {};
            frameCrops = {};
            clearProjection();
        }
        if (visual != lastVisualRegion_ || frame != lastGuideFrame_ || frameCrops != lastFrameCrops_
            || panelOpacities_ != lastPanelOpacities_ || guideColors_ != lastGuideColors_ || !visualInitialized_) {
            auto rectangles = [](const QRegion &region, int percent = 100) {
                QVariantList list;
                for (const QRect &r : region)
                    list.append(QVariantMap{{"x", r.x()}, {"y", r.y()}, {"width", r.width()}, {"height", r.height()},
                                            {"opacity", percent / 100.0}});
                return list;
            };
            QRegion opaque = visual;
            QRegion frameBase = frameCrops;
            QMap<int, QRegion> cropRegions, frameRegions;
            for (const auto &fade : panelOpacities_) {
                const int percent = fade.toObject().value("percent").toInt(-1);
                if (percent < 0 || percent >= 100)
                    continue;
                const auto bounds = regionFromRects(QJsonArray{fade});
                const QRegion covered = opaque.intersected(bounds);
                const auto framePart = frameBase.intersected(bounds);
                frameBase -= framePart;
                // A guide row already contains its backing. Drawing another
                // faded frame under that row would raise its final alpha.
                if (percent > 0)
                    frameRegions[percent] |= framePart - visual;
                opaque -= covered;
                if (percent > 0)
                    cropRegions[percent] |= covered;
            }
            // Applying alpha to the final texture keeps old Chromium backing
            // pixels from blending under a panel. Keep its input mask separate.
            cropRegions[100] = opaque;
            frameRegions[100] = frameBase;
            QVariantList crops, framePieces;
            for (auto i = cropRegions.cbegin(); i != cropRegions.cend(); ++i)
                crops.append(rectangles(i.value(), i.key()));
            for (auto i = frameRegions.cbegin(); i != frameRegions.cend(); ++i)
                framePieces.append(rectangles(i.value(), i.key()));
            invokeBrowser("nativeRegions", QVariantMap{{"crops", crops}, {"frame", frame}, {"frameCrops", framePieces},
                                                       {"guideColors", guideColors_.toVariantList()}});
            lastGuideColors_ = guideColors_;
            lastPanelOpacities_ = panelOpacities_;
            lastFrameCrops_ = frameCrops;
            lastVisualRegion_ = visual;
            lastGuideFrame_ = frame;
            visualInitialized_ = true;
        }

        const bool keyboardEligible = !input.isEmpty() && mode_ != QStringLiteral("collapsed")
            && (mode_ != QStringLiteral("guide") || guideEditing_);
        keyboardEligible_ = keyboardEligible;
        const bool releaseKeyboard = shell_ && !nativeDialogActive_ && !keyboardEligible
            && QGuiApplication::focusWindow() == window_->windowHandle();
        if (!keyboardEligible)
            cancelKeyboardFocus();
        if (shell_) {
            const auto interactivity = !keyboardEligible || !keyboardRequested_ || !stacking_.ready()
                ? LayerShellQt::Window::KeyboardInteractivityNone
                : LayerShellQt::Window::KeyboardInteractivityOnDemand;
            if (shell_->keyboardInteractivity() != interactivity) {
                shell_->setKeyboardInteractivity(interactivity);
                // Layer-shell applies this setting on wl_surface.commit. An
                // idle gem editor may have no pending WebEngine paint.
                window_->update();
            }
        }
        // An empty QRegion resets Qt's mask to full input. A nonempty
        // off-surface region instead accepts no pointer input.
        if (input.isEmpty())
            input = QRegion(-2, -2, 1, 1);
        auto *handle = window_->windowHandle();
        if (handle->isExposed())
            handle->setMask(input);
        updateHotkey();
        if (releaseKeyboard)
            releaseFocusedBrowser();
    }

    void releaseFocusedBrowser()
    {
        // Some KWin versions keep an existing keyboard seat focus even
        // after a mapped layer changes to KeyboardInteractivityNone.
        // Unmap only that focused browser to guarantee keyboard release,
        // then remap its configured transparent/Show-only surface. Normal
        // game-focused hide/show never recreates either layer.
        // A file picker is transient to the browser window. Unmapping its
        // parent to release keyboard focus would also dismiss the picker.
        if (focusResetPending_ || nativeDialogActive_ || stopping_ || !window_ || !window_->isVisible())
            return;
        focusResetPending_ = true;
        cancelKeyboardFocus();
        window_->hide();
        QTimer::singleShot(50, this, [this]() {
            if (stopping_ || !window_) return;
            focusResetPending_ = false;
            applyVisibility();
        });
    }

    // The controller is the authority on game/overlay focus. Even a stale
    // enable command cannot register a shortcut on an invisible, unready,
    // collapsed, or unrelated-origin surface. KGlobalAccel reserves exactly
    // Ctrl+K through the compositor; never grab input devices or other keys.
    bool hotkeyEligible() const
    {
        const bool validMode = plannerOnly_ || mode_ == QStringLiteral("game")
            || mode_ == QStringLiteral("planning") || mode_ == QStringLiteral("planner");
        return hotkeyRequested_ && !stopping_ && !interactionBlocked() && window_ && visible_ && ready_
            && window_->isExposed() && validMode && !lastVisualRegion_.isEmpty() && isSite(pageUrl());
    }

    void hotkeyStatus(bool registered, const QString &reason = {})
    {
        QJsonObject event{{"kind", "hotkey-status"}, {"registered", registered}};
        if (!reason.isEmpty()) event["reason"] = reason;
        report(event);
    }

    void releaseHotkey(bool notify)
    {
        const bool attempted = hotkeyAttempted_;
        hotkeyRegistered_ = false;
        hotkeyAttempted_ = false;
        if (hotkeyAction_) {
            // This removes only OverExile's own temporary action, never
            // shortcuts belonging to another desktop application.
            KGlobalAccel::self()->removeAllShortcuts(hotkeyAction_.get());
            hotkeyAction_.reset();
        }
        if (notify && attempted) hotkeyStatus(false);
    }

    QString translated(const QString &source) const
    {
        return messages_.value(source, source).toString();
    }

    void updateHotkey()
    {
        if (!hotkeyEligible()) {
            releaseHotkey(true);
            return;
        }
        if (hotkeyAttempted_)
            return;
        hotkeyAttempted_ = true;
        auto *bus = QDBusConnection::sessionBus().interface();
        const auto available = bus ? bus->isServiceRegistered(QStringLiteral("org.kde.kglobalaccel")) : QDBusReply<bool>();
        if (!available.isValid() || !available.value()) {
            hotkeyStatus(false, QStringLiteral("KDE global shortcut service unavailable"));
            return;
        }
        const QKeySequence sequence(Qt::CTRL | Qt::Key_K);
        auto *accel = KGlobalAccel::self();
        // Do not even attempt to assign a key the compositor already
        // reserves for another application, regardless of loading flags.
        if (!KGlobalAccel::isGlobalShortcutAvailable(sequence, QCoreApplication::applicationName())) {
            hotkeyStatus(false, QStringLiteral("Ctrl+K is already assigned"));
            return;
        }
        // NoAutoloading requests this exact key; the KDE API drops clashes
        // rather than stealing them. Verify the granted binding explicitly.
        // Never call stealShortcutSystemwide or override foreign actions.
        hotkeyAction_ = std::make_unique<QAction>(translated(QStringLiteral("Search Solved Exile")));
        hotkeyAction_->setObjectName(QStringLiteral("overexile-search"));
        hotkeyAction_->setAutoRepeat(false);
        connect(hotkeyAction_.get(), &QAction::triggered, this, [this]() { openSearchHotkey(); });
        if (!accel->setShortcut(hotkeyAction_.get(), {sequence}, KGlobalAccel::NoAutoloading)
            || accel->shortcut(hotkeyAction_.get()) != QList<QKeySequence>{sequence}) {
            accel->removeAllShortcuts(hotkeyAction_.get());
            hotkeyAction_.reset();
            hotkeyStatus(false, QStringLiteral("Ctrl+K is already assigned or unavailable"));
            return;
        }
        if (!hotkeyEligible()) {
            releaseHotkey(true);
            return;
        }
        hotkeyRegistered_ = true;
        hotkeyStatus(true);
        // If system settings modify our live action, do not silently start
        // intercepting a different key. Remove only our own registration.
        connect(accel, &KGlobalAccel::globalShortcutChanged, hotkeyAction_.get(),
            [this, sequence, accel](QAction *changed, const QKeySequence &) {
                if (changed != hotkeyAction_.get() || !hotkeyRegistered_
                    || accel->shortcut(changed) == QList<QKeySequence>{sequence}) return;
                hotkeyRegistered_ = false;
                QTimer::singleShot(0, this, [this]() {
                    if (hotkeyAction_ && !hotkeyRegistered_) {
                        releaseHotkey(false);
                        hotkeyAttempted_ = true; // wait for a fresh enable cycle
                        hotkeyStatus(false, QStringLiteral("Ctrl+K binding changed by desktop settings"));
                    }
                });
            });
    }

    void cancelKeyboardFocus()
    {
        if (keyboardRequested_ || activationPending_)
            ++focusSerial_;
        keyboardRequested_ = false;
        activationPending_ = false;
        searchPending_ = false;
        focusRequest_.invalidate();
        stacking_.cancel();
    }

    void stackingChanged()
    {
        if (stopping_ || !window_) return;
        if (stacking_.denied()) {
            const bool hadFocus = QGuiApplication::focusWindow() == window_->windowHandle();
            cancelKeyboardFocus();
            applyRegions();
            // Release a cached layer-shell seat if a foreign window won the
            // compositor focus race. Never activate the game in response.
            if (hadFocus) releaseFocusedBrowser();
            publishFocus();
            return;
        }
        finishFocusRequest();
    }

    void requestBrowserFocus(bool search)
    {
        if (stopping_ || !window_ || interactionBlocked() || !visible_ || !ready_
            || focusResetPending_ || mode_ == QStringLiteral("collapsed")) return;
        const auto serial = ++focusSerial_;
        keyboardRequested_ = true;
        activationPending_ = true;
        searchPending_ = searchPending_ || search;
        focusRequest_.start();
        if (shell_) stacking_.request(search ? 0 : lastPointerPress_);
        finishFocusRequest();
        publishFocus();
        QTimer::singleShot(850, this, [this, serial]() {
            if (!stopping_ && serial == focusSerial_) publishFocus();
        });
    }

    void finishFocusRequest()
    {
        if (stopping_ || !activationPending_ || !keyboardRequested_ || !window_) return;
        // KWin can grant focus as soon as keyboard interactivity changes,
        // even without requestActivate(). Both actions wait for the same
        // current stacking acknowledgement. The input mask stays usable.
        if (shell_ && !stacking_.ready()) {
            applyRegions();
            return;
        }
        const bool search = searchPending_;
        activationPending_ = false;
        searchPending_ = false;
        focusRequest_.start();
        const auto serial = focusSerial_;
        applyRegions();
        if (!keyboardRequested_ || serial != focusSerial_ || focusResetPending_) return;
        window_->requestActivate();
        invokeBrowser("nativeFocus");
        if (search) {
            runBrowserScript(QStringLiteral("window.__overexile?.openSearch?.()"));
            report({{"kind", "hotkey"}, {"action", "search"}});
            // Finish DOM focus after KWin has granted the explicit opening.
            QTimer::singleShot(150, this, [this, serial]() {
                if (stopping_ || !window_ || serial != focusSerial_) return;
                if (keyboardRequested_ && (!shell_ || stacking_.ready())
                    && (hotkeyEligible() || QGuiApplication::focusWindow() == window_->windowHandle()))
                    invokeBrowser("nativeFocus");
                publishFocus();
            });
        }
        publishFocus();
        QTimer::singleShot(850, this, [this, serial]() {
            if (!stopping_ && serial == focusSerial_) publishFocus();
        });
    }

    void openSearchHotkey()
    {
        if (!hotkeyRegistered_ || !hotkeyEligible())
            return;
        if (lastHotkey_.isValid() && !lastHotkey_.hasExpired(180))
            return;
        lastHotkey_.start();
        lastUserInput_.start();
        requestBrowserFocus(true);
    }

    bool interactionBlocked() const
    {
        return authenticationActive_ || nativeDialogActive_;
    }

    bool auxiliaryDialog(const QWindow *candidate) const
    {
        if (!candidate || !candidate->isTopLevel() || candidate == window_->windowHandle()
            || candidate == projection_.get())
            return false;
        // Qt Quick may expose its file chooser as an ordinary Window on
        // Wayland. Suspend the planner's crops and input for that window.
        return candidate->type() == Qt::Dialog || candidate->type() == Qt::Sheet
            || candidate->type() == Qt::Window;
    }

    void scheduleNativeDialogCheck()
    {
        if (!shell_ || stopping_ || nativeDialogCheckQueued_)
            return;
        nativeDialogCheckQueued_ = true;
        QTimer::singleShot(0, this, [this]() {
            nativeDialogCheckQueued_ = false;
            if (stopping_ || !window_)
                return;
            bool active = false;
            for (const QWindow *candidate : QGuiApplication::topLevelWindows()) {
                if (auxiliaryDialog(candidate) && candidate->isVisible()) {
                    active = true;
                    break;
                }
            }
            if (active == nativeDialogActive_)
                return;
            nativeDialogActive_ = active;
            cancelKeyboardFocus();
            hotkeyRequested_ = false;
            releaseHotkey(true);
            lastUserInput_.invalidate();
            clearProjection();
            // Unlike authentication navigation, a native file dialog does
            // not replace the web document. Keep its live layout and
            // restore the existing crops when the last dialog closes.
            applyVisibility();
            report({{"kind", "native-dialog"}, {"active", active}});
        });
    }

    bool eventFilter(QObject *watched, QEvent *event) override
    {
        if (!window_ || stopping_)
            return QObject::eventFilter(watched, event);
        if (event->type() == QEvent::Close) {
            if (shell_ && (watched == window_.get() || watched == projection_.get())) {
                // A compositor may close either layer when its output goes away.
                // The tray owns the session and the existing WebEngine document.
                event->ignore();
                if (configured_) {
                    suspendPresentation();
                    scheduleOutputCheck();
                }
                return true;
            }
            if (watched == window_.get()) {
                event->accept();
                stop(0);
                return true;
            }
        }
        switch (event->type()) {
        case QEvent::Show:
        case QEvent::Hide:
        case QEvent::Close:
        case QEvent::Destroy:
        case QEvent::Expose:
        case QEvent::WindowActivate:
        case QEvent::WindowDeactivate:
            if (auxiliaryDialog(qobject_cast<QWindow *>(watched)))
                scheduleNativeDialogCheck();
            break;
        default:
            break;
        }
        if (event->spontaneous() && !interactionBlocked() && visible_ && ready_ && window_->isVisible()) {
            const auto type = event->type();
            if (type == QEvent::MouseButtonPress || type == QEvent::MouseButtonRelease
                || type == QEvent::KeyPress || type == QEvent::TouchBegin) {
                if (watched == window_->windowHandle()) {
                    lastUserInput_.start();
                    // Pointer-only controls work without taking keyboard focus.
                    // Request it only in response to the user's own press,
                    // never while mapping or processing a background heartbeat.
                    if (type == QEvent::MouseButtonPress || type == QEvent::TouchBegin) {
                        lastPointerPress_ = QDateTime::currentMSecsSinceEpoch();
                        const auto &points = static_cast<QPointerEvent *>(event)->points();
                        if (shell_ && keyboardEligible_ && mode_ != QStringLiteral("guide") && !points.isEmpty()) {
                            const auto point = points.first().position();
                            if (!guideButtons_.contains(QPoint(qFloor(point.x()), qFloor(point.y()))))
                                requestBrowserFocus(false);
                        }
                    }
                }
            }
        }
        if (watched == window_->windowHandle() && event->type() == QEvent::Expose) {
            QTimer::singleShot(0, this, [this]() {
                if (!stopping_) {
                    applyRegions();
                    publishGeometry();
                }
            });
        }
        return QObject::eventFilter(watched, event);
    }

    void resized()
    {
        if (projection_ && projection_->size() != window_->size()) {
            clearProjection();
            projection_->matchSize(window_->size());
        }
        applyRegions();
        publishGeometry();
    }

    void publishGeometry(bool force = false)
    {
        if (!window_ || (shell_ && !configured_))
            return;
        const auto size = window_->size();
        const qreal scale = window_->windowHandle()->devicePixelRatio();
        if (!force && lastSize_ == size && lastScale_ == scale)
            return;
        lastSize_ = size;
        lastScale_ = scale;
        report({{"kind", "geometry"}, {"width", size.width()}, {"height", size.height()}, {"scale", scale}});
    }

    void publishFocus()
    {
        const bool native = window_ && !interactionBlocked() && visible_ && window_->isVisible()
            && QGuiApplication::focusWindow() == window_->windowHandle();
        const bool requestedRecently = focusRequest_.isValid() && !focusRequest_.hasExpired(800);
        if (shell_ && keyboardRequested_ && !native && (lastNativeFocus_ || !requestedRecently)) {
            cancelKeyboardFocus();
            applyRegions();
        }
        const bool active = window_ && !interactionBlocked() && visible_ && window_->isVisible()
            && (shell_ ? (keyboardRequested_ && (native || requestedRecently)) : native);
        if (active != lastFocus_ || native != lastNativeFocus_) {
            lastFocus_ = active;
            lastNativeFocus_ = native;
            // Visibility may retain a brief activation-intent grace. The
            // shortcut controller uses actual native focus, not that grace.
            report({{"kind", "focus"}, {"active", active}, {"native", native}});
        }
    }

    bool recentUserInput() const
    {
        return lastUserInput_.isValid() && !lastUserInput_.hasExpired(5000);
    }

    void download(QWebEngineDownloadRequest *request)
    {
        // Qt does not expose a user-gesture flag on download requests. A
        // recent native event in this visible host is required, and only
        // one export is accepted per event. No background download prompts.
        if (interactionBlocked() || !isSite(pageUrl()) || !visible_ || !ready_ || !recentUserInput()) {
            request->cancel();
            return;
        }
        lastUserInput_.invalidate();
        const QString directory = QStandardPaths::writableLocation(QStandardPaths::DownloadLocation);
        if (directory.isEmpty() || !QDir().mkpath(directory)) {
            request->cancel();
            return;
        }
        QString name = QFileInfo(request->suggestedFileName()).fileName();
        if (name.isEmpty() || name == QStringLiteral(".") || name == QStringLiteral(".."))
            name = QStringLiteral("overexile-export");
        for (QChar &c : name)
            if ((c.isSpace() && c != QChar(' ')) || c.category() == QChar::Other_Control)
                c = QChar('_');
        name = name.left(200);
        const QFileInfo info(name);
        const QString base = info.completeBaseName().isEmpty()
            ? QStringLiteral("overexile-export") : info.completeBaseName();
        const QString suffix = info.suffix().isEmpty() ? QString() : '.' + info.suffix();
        const QDir downloads(directory);
        // Export into the standard Downloads folder using a unique name.
        // A native save dialog behind a fullscreen layer-shell surface can
        // otherwise strand keyboard focus. Never overwrite an existing path.
        for (int i = 0; i < 1000; ++i) {
            const QString candidate = i == 0 ? name
                : base + QStringLiteral(" (%1)").arg(i) + suffix;
            const QFileInfo file(downloads.filePath(candidate));
            const QFileInfo temporary(downloads.filePath(candidate + QStringLiteral(".crdownload")));
            if (file.exists() || file.isSymLink() || temporary.exists() || temporary.isSymLink())
                continue;
            request->setDownloadDirectory(directory);
            request->setDownloadFileName(candidate);
            request->accept();
            return;
        }
        request->cancel();
    }

    QElapsedTimer lastUserInput_, focusRequest_, lastHotkey_;
    qint64 lastPointerPress_ = 0;
    QRegion guideButtons_;
    bool guideEditing_ = false;
    bool keyboardRequested_ = false;
    bool keyboardEligible_ = false;
    bool activationPending_ = false, searchPending_ = false;
    quint64 focusSerial_ = 0;
    overexile::KWinFocusGuard stacking_;
    bool hotkeyRequested_ = false, hotkeyAttempted_ = false, hotkeyRegistered_ = false;
    bool focusResetPending_ = false;
    std::unique_ptr<QAction> hotkeyAction_;
    QVariantMap messages_;
    std::unique_ptr<QSocketNotifier> input_;
    QByteArray pending_;
    qsizetype pendingScan_ = 0;
    bool readingInput_ = false;
    QElapsedTimer lastProjectionPresent_;
    // Keep private context objects alive until the QML view/profile are gone.
    std::unique_ptr<BrowserControl> control_;
    std::unique_ptr<WebsiteBridge> bridge_;
    std::unique_ptr<BrowserWindow> window_;
    std::unique_ptr<ProjectionWindow> projection_;
    std::vector<std::pair<quint64, QImage>> siteImages_;
    overexile::ProjectionMailbox projectionMailbox_;
    LayerShellQt::Window *shell_ = nullptr;
    QJsonArray regions_, visualRegions_, guideCutouts_, panelOpacities_, lastPanelOpacities_;
    QJsonValue regionRevision_;
    QJsonValue guideFrame_;
    QJsonArray guideColors_, lastGuideColors_;
    QRect lastGuideFrame_;
    QString mode_;
    QRegion lastVisualRegion_, lastFrameCrops_;
    bool visualInitialized_ = false;
    bool initialized_ = false, configured_ = false, stopping_ = false, plannerOnly_ = false;
    bool warmingBrowser_ = false;
    bool outputCheckQueued_ = false;
    bool authenticationActive_ = false, navigationPending_ = false;
    bool nativeDialogActive_ = false, nativeDialogCheckQueued_ = false;
    bool ready_ = false, visible_ = false, lastFocus_ = false, lastNativeFocus_ = false;
    QSize lastSize_;
    qreal lastScale_ = 0;
};

} // namespace

int main(int argc, char **argv)
{
    signal(SIGPIPE, SIG_IGN);
    QCoreApplication::setAttribute(Qt::AA_ShareOpenGLContexts);
    QtWebEngineQuick::initialize();
    QGuiApplication app(argc, argv);
    QQuickWindow::setGraphicsApi(QSGRendererInterface::OpenGL);
    app.setApplicationName(QStringLiteral("OverExile"));
    app.setQuitOnLastWindowClosed(false);
    Host host;
    return app.exec();
}

#include "main.moc"
