// Test-only competitor for Ctrl+K, launched inside the private KWin session.
#include <KGlobalAccel>
#include <QAction>
#include <QGuiApplication>
#include <QKeySequence>
#include <QSocketNotifier>
#include <cstdio>
int main(int argc,char **argv)
{
    QGuiApplication app(argc,argv);
    app.setApplicationName(QStringLiteral("OverExileTestForeignOwner"));
    QAction action(QStringLiteral("Existing shortcut"));
    action.setObjectName(QStringLiteral("foreign-ctrl-k"));
    const QKeySequence key(Qt::CTRL | Qt::Key_K);
    auto *accel=KGlobalAccel::self();
    if (!accel->setShortcut(&action,{key},KGlobalAccel::NoAutoloading)
        || accel->shortcut(&action)!=QList<QKeySequence>{key}) return 1;
    std::puts("ready");std::fflush(stdout);
    QSocketNotifier input(0,QSocketNotifier::Read);
    QObject::connect(&input,&QSocketNotifier::activated,&app,&QCoreApplication::quit);
    const int result=app.exec();
    accel->removeAllShortcuts(&action);
    return result;
}
