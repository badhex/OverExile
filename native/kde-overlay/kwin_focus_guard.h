#pragma once

#include "focus_preparation.h"
#include <QDBusConnection>
#include <QDBusContext>
#include <QObject>
#include <QString>
#include <QTemporaryDir>
#include <QTimer>
#include <functional>
#include <memory>
#include <optional>

namespace overexile {

// Own one session-local KWin script and a revocable focus preparation. The
// script restores stacking and unloads itself if the helper disappears.
class KWinFocusGuard final : public QObject, protected QDBusContext {
    Q_OBJECT
    Q_CLASSINFO("D-Bus Interface", "org.overexile.FocusGuard")
public:
    explicit KWinFocusGuard(QObject *parent = nullptr);
    ~KWinFocusGuard() override;

    void setTarget(quint32 xid, const QString &output);
    quint32 target() const { return target_; }
    void request(qint64 pointerAt);
    void cancel();
    bool ready() const { return preparation_.ready(target_ && !unavailable_); }
    bool denied() const { return preparation_.denied(); }
    // True if we should leave the event loop alive briefly to let a running
    // compositor script observe the orderly stop. The watchdog is independent.
    bool stop();

    std::function<void()> changed;

public slots:
    Q_SCRIPTABLE QString lease(const QString &token);
    Q_SCRIPTABLE void acknowledge(const QString &token, const QString &payload);

private:
    void startScript();
    void restoreMissingScript();
    void unavailable(const char *reason);
    bool authenticated(const QString &token) const;
    void unregisterEndpoint();
    void retireUnusedScript();

    FocusPreparation preparation_;
    QTimer timeout_;
    QTimer leaseWatchdog_;
    quint32 target_ = 0;
    qint64 pointerAt_ = 0;
    QString output_, token_, service_, plugin_, compositorOwner_;
    std::optional<QDBusConnection> bus_;
    std::unique_ptr<QTemporaryDir> directory_;
    bool attempted_ = false, unavailable_ = false, registered_ = false;
    bool scriptStarted_ = false, stopping_ = false, granted_ = false;
};

} // namespace overexile
