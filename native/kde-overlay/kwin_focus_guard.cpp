#include "kwin_focus_guard.h"

#include <QCoreApplication>
#include <QDBusConnectionInterface>
#include <QDBusMessage>
#include <QDBusReply>
#include <QFile>
#include <QJsonDocument>
#include <QJsonObject>
#include <QUuid>
#include <cstdio>

namespace overexile {
namespace {
constexpr auto KWinService = "org.kde.KWin";
constexpr auto ScriptingPath = "/Scripting";
constexpr auto ScriptingInterface = "org.kde.kwin.Scripting";
constexpr auto Endpoint = "/FocusGuard";
// Check for removal after four missed 75 ms polls. Healthy polls keep
// resetting the timer, so this adds no D-Bus traffic in normal use.
constexpr int ScriptCheckMs = 350;

QDBusMessage scriptingCall(const QString &method, const QVariantList &arguments = {})
{
    auto message = QDBusMessage::createMethodCall(KWinService, ScriptingPath, ScriptingInterface, method);
    message.setArguments(arguments);
    return message;
}

QString jsonString(const QJsonObject &object)
{
    return QString::fromUtf8(QJsonDocument(object).toJson(QJsonDocument::Compact));
}
} // namespace

KWinFocusGuard::KWinFocusGuard(QObject *parent) : QObject(parent)
{
    timeout_.setSingleShot(true);
    connect(&timeout_, &QTimer::timeout, this, [this]() {
        if (!preparation_.requested() || stopping_) return;
        unavailable("no timely compositor acknowledgement");
        if (changed) changed();
    });
    // KWin can unload the script during a long pause even while the browser
    // stays healthy. A click-through overlay never requests keyboard focus.
    leaseWatchdog_.setSingleShot(true);
    connect(&leaseWatchdog_, &QTimer::timeout, this, [this]() {
        if (stopping_ || !target_) return;
        // Let an outstanding keyboard request time out without replaying it.
        if (preparation_.requested()) {
            leaseWatchdog_.start(2000);
            return;
        }
        // Back off if the compositor itself is unresponsive.
        leaseWatchdog_.start(5000);
        restoreMissingScript();
    });
}

KWinFocusGuard::~KWinFocusGuard()
{
    unregisterEndpoint();
}

void KWinFocusGuard::setTarget(quint32 xid, const QString &output)
{
    if (target_ == xid && output_ == output) return;
    cancel();
    target_ = xid;
    output_ = output;
    leaseWatchdog_.stop();
    if (!target_ || stopping_) return;
    if (!attempted_) startScript();
    if (scriptStarted_) leaseWatchdog_.start(ScriptCheckMs);
}

void KWinFocusGuard::restoreMissingScript()
{
    if (!bus_ || plugin_.isEmpty()) return;
    const QDBusReply<bool> loaded = bus_->call(
        scriptingCall(QStringLiteral("isScriptLoaded"), {plugin_}), QDBus::Block, 350);
    // A delayed reply is not evidence of removal. Only replace a script
    // confirmed absent, using a fresh private endpoint and compositor owner.
    if (!loaded.isValid()) return;
    if (loaded.value()) {
        // The script may still be waiting for a delayed guide reply.
        // Check again in case its own watchdog subsequently retires it.
        if (!preparation_.requested()) leaseWatchdog_.start(1000);
        return;
    }
    unregisterEndpoint();
    scriptStarted_ = granted_ = unavailable_ = false;
    startScript();
    if (scriptStarted_)
        std::fprintf(stderr, "OverExile: restarted the missing KWin stacking script.\n");
}

void KWinFocusGuard::request(qint64 pointerAt)
{
    if (stopping_ || !preparation_.request()) return;
    // A fresh user gesture can retry before the watchdog fires.
    if (unavailable_) restoreMissingScript();
    // Only a fresh native pointer gesture may hand focus over from a
    // different application. A repeated press cannot extend an old lease.
    pointerAt_ = pointerAt;
    if (target_ && !unavailable_) timeout_.start(600);
}

void KWinFocusGuard::cancel()
{
    timeout_.stop();
    pointerAt_ = 0;
    preparation_.cancel();
}

bool KWinFocusGuard::stop()
{
    stopping_ = true;
    leaseWatchdog_.stop();
    cancel();
    retireUnusedScript();
    return scriptStarted_;
}

void KWinFocusGuard::unavailable(const char *reason)
{
    timeout_.stop();
    // Fallback is a capability decision, not permission to replay an old
    // click or shortcut. Focus could have moved elsewhere while waiting.
    // Revoke this opening; only the user's next request may use fallback.
    if (preparation_.requested())
        preparation_.acknowledge(preparation_.epoch(), FocusPreparation::Status::Denied);
    if (!unavailable_)
        std::fprintf(stderr, "OverExile: game-relative stacking unavailable (%s).\n", reason);
    unavailable_ = true;
    retireUnusedScript();
}

bool KWinFocusGuard::authenticated(const QString &token) const
{
    return registered_ && token == token_ && calledFromDBus()
        && message().service() == compositorOwner_;
}

QString KWinFocusGuard::lease(const QString &token)
{
    if (!authenticated(token)) return {};
    if (stopping_ || unavailable_) return jsonString({{"stop", true}});
    if (target_) leaseWatchdog_.start(preparation_.requested() ? 2000 : ScriptCheckMs);
    granted_ = granted_ || target_ != 0;
    return jsonString({{"target_id", double(target_)}, {"output", output_},
        {"epoch", QString::number(preparation_.epoch())}, {"interactive", preparation_.requested()},
        {"pointer_at", double(pointerAt_)}, {"keyboard_ready", preparation_.ready()}});
}

void KWinFocusGuard::acknowledge(const QString &token, const QString &payload)
{
    if (!authenticated(token) || stopping_ || unavailable_ || payload.size() > 256) return;
    const auto object = QJsonDocument::fromJson(payload.toUtf8()).object();
    bool ok = false;
    const auto epoch = object.value("epoch").toString().toULongLong(&ok);
    if (!ok || !preparation_.accepts(epoch)) return;
    const auto status = object.value("status").toString();
    if (status == QStringLiteral("unavailable")) {
        unavailable("compositor cannot prepare fullscreen stacking");
        if (changed) changed();
        return;
    }
    if (status != QStringLiteral("ready") && status != QStringLiteral("denied")) return;
    const bool ready = status == QStringLiteral("ready");
    if (ready) timeout_.start(1200);
    else timeout_.stop();
    if (preparation_.acknowledge(epoch, ready ? FocusPreparation::Status::Ready : FocusPreparation::Status::Denied)
        && changed) changed();
}

void KWinFocusGuard::unregisterEndpoint()
{
    if (!bus_ || !registered_) return;
    bus_->unregisterObject(Endpoint);
    bus_->unregisterService(service_);
    registered_ = false;
}

void KWinFocusGuard::retireUnusedScript()
{
    // After the script receives a target it may own desktop constraints,
    // even while the overlay is click-through. Let its watchdog release
    // them. A script that never received a target can be unloaded directly.
    if (!scriptStarted_ || granted_ || !bus_) return;
    bus_->asyncCall(scriptingCall(QStringLiteral("unloadScript"), {plugin_}), 350);
    scriptStarted_ = false;
}

void KWinFocusGuard::startScript()
{
    attempted_ = true;
    bus_ = QDBusConnection::sessionBus();
    auto *interface = bus_->interface();
    const QDBusReply<QString> owner = interface ? interface->serviceOwner(KWinService) : QDBusReply<QString>();
    if (!owner.isValid() || owner.value().isEmpty()) {
        unavailable("KWin scripting service not present");
        return;
    }
    compositorOwner_ = owner.value();
    token_ = QUuid::createUuid().toString(QUuid::WithoutBraces);
    plugin_ = QStringLiteral("overexile-focus-") + token_;
    service_ = QStringLiteral("org.overexile.FocusGuard.p%1.u%2")
        .arg(QCoreApplication::applicationPid()).arg(QString(token_).remove('-'));

    QFile resource(QStringLiteral(":/overexile/kwin_focus_guard.js"));
    directory_ = std::make_unique<QTemporaryDir>();
    if (!resource.open(QIODevice::ReadOnly) || !directory_->isValid()) {
        unavailable("cannot create private compositor script");
        return;
    }
    auto source = resource.readAll();
    // All substituted values are generated locally, not from a website or
    // window title. Window identity is passed as bounded numeric lease data.
    source += QStringLiteral("\nstartFullscreenFocusGuard(workspace, %1, \"%2\", \"%3\", \"%4\");\n")
        .arg(QCoreApplication::applicationPid()).arg(service_, token_, plugin_).toUtf8();
    const auto path = directory_->filePath(QStringLiteral("focus.js"));
    QFile script(path);
    if (!script.open(QIODevice::WriteOnly) ||
        !script.setPermissions(QFileDevice::ReadOwner | QFileDevice::WriteOwner) ||
        script.write(source) != source.size() || !script.flush()) {
        unavailable("cannot write private compositor script");
        return;
    }
    script.close();

    if (!bus_->registerService(service_)) {
        unavailable("cannot own focus lease endpoint");
        return;
    }
    if (!bus_->registerObject(Endpoint, this, QDBusConnection::ExportScriptableSlots)) {
        bus_->unregisterService(service_);
        unavailable("cannot export focus lease endpoint");
        return;
    }
    registered_ = true;
    const QDBusReply<int> loaded = bus_->call(scriptingCall(QStringLiteral("loadScript"), {path, plugin_}), QDBus::Block, 350);
    if (!loaded.isValid() || loaded.value() < 0) {
        // If the request timed out after loading, only our own unused plugin
        // may be retired. It has not received a grant or been started.
        bus_->asyncCall(scriptingCall(QStringLiteral("unloadScript"), {plugin_}), 350);
        unregisterEndpoint();
        unavailable("KWin did not load the stacking script");
        return;
    }
    // On Plasma 6, script numbers can collide after another script unloads.
    // The normal registry start routine runs the newly loaded script even
    // when its numeric D-Bus path is occupied (the WatchersEye approach).
    scriptStarted_ = true;
    const auto started = bus_->call(scriptingCall(QStringLiteral("start")), QDBus::Block, 350);
    if (started.type() == QDBusMessage::ErrorMessage)
        unavailable("KWin did not start the stacking script");
}

} // namespace overexile
