// ShellShip with Qt: the windows, native on Plasma through Qt's platform theme (Breeze style, colours, icons). What is in
// them, and what everything does, is said by crates/shellship-ui, through crates/shellship-qt/src.
#include <QApplication>
#include <QDBusConnection>
#include <QLabel>
#include <QStyleFactory>
#include <QStyleHints>

#include "appservice.h"
#include "desktop.h"
#include "style.h"
#include "texts.h"
#include "window.h"

namespace {

// Labels, message boxes and tooltips show their text as it is, unless they
// ask for rich text: names and messages come from servers.
class PlainLabels : public QObject {
public:
    using QObject::QObject;
    bool eventFilter(QObject *o, QEvent *e) override {
        if (e->type() == QEvent::Polish)
            if (auto *l = qobject_cast<QLabel *>(o); l && l->textFormat() == Qt::AutoText)
                l->setTextFormat(Qt::PlainText);
        return false;
    }
};

void tellDark() { bridge::set_dark(QApplication::palette().color(QPalette::Window).lightness() < 128); }

} // namespace

int main(int argc, char **argv) {
    // Started by ssh as its askpass program: answer and exit, no window.
    if (const int askpass = bridge::answer_ssh(); askpass >= 0)
        return askpass;

    QApplication app(argc, argv);
    PlainLabels plainLabels;
    app.installEventFilter(&plainLabels);
    QApplication::setApplicationName(QStringLiteral("shellship"));
    QApplication::setApplicationDisplayName(QStringLiteral("ShellShip"));
    QApplication::setDesktopFileName(QStringLiteral("io.github.meehien.ShellShip"));
    QApplication::setStyle(new ShellShipStyle(QStyleFactory::create(QApplication::style()->name())));

    // Arguments as the GTK version takes them: locations (paths, file://,
    // sftp://, shellship://), --connect, and --gapplication-service (D-Bus activation).
    bool connect = false;
    QStringList uris;
    for (const QString &arg : app.arguments().mid(1)) {
        if (arg == QLatin1String("--connect"))
            connect = true;
        else if (!arg.startsWith(QLatin1String("--")))
            uris << arg;
    }
    // One ShellShip per session: a second launch hands its request to the first.
    if (!AppService::claim()) {
        AppService::forward(uris, connect);
        return 0;
    }
    auto *root = new QObject(&app);
    auto *service = new AppService(root);
    QDBusConnection::sessionBus().registerObject(QStringLiteral("/io/github/meehien/ShellShip"), root);

    MainWindow w;
    bridge::Host host{};
    MainWindow::give(host);
    desktop::give(host, service);
    bridge::start(host, Texts(uris).list());
    tellDark();
    QObject::connect(QGuiApplication::styleHints(), &QStyleHints::colorSchemeChanged, &w, tellDark);
    w.show();
    w.focusList();
    bridge::begin();
    if (connect)
        bridge::user_run(QByteArrayLiteral("connect"));
    return app.exec();
}
