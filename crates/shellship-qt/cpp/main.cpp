// ShellShip's Qt front end. The model (crates/shellship-model, through the Rust
// half in crates/shellship-qt/src) does the work; this is the Qt Widgets UI,
// native on Plasma through Qt's platform theme (Breeze style, colours, icons).
#include <QApplication>
#include <QDBusConnection>
#include <QDesktopServices>
#include <QFile>
#include <QLabel>
#include <QPointer>
#include <QStyleFactory>
#include <QTimer>
#include <QUrl>

#include <atomic>
#include <cstring>

#include "afterwards.h"
#include "appservice.h"
#include "bridge.h"
#include "commands.h"
#include "hub.h"
#include "keyring.h"
#include "mainwindow.h"
#include "prompts.h"
#include "settingsdialog.h"
#include "style.h"
#include "tabview.h"

namespace {

std::atomic<bool> pollQueued{false};
QPointer<MainWindow> window;

// Any thread: run shellship_poll on the UI thread soon (once, however many wakes).
void wake() {
    if (pollQueued.exchange(true))
        return;
    QMetaObject::invokeMethod(
        qApp,
        [] {
            pollQueued.store(false);
            shellship_poll();
        },
        Qt::QueuedConnection);
}

void timer(uint64_t id, uint32_t ms) {
    QTimer::singleShot(static_cast<int>(ms), qApp, [id] { shellship_timer_fired(id); });
}

// Any thread (QFile's static functions are reentrant). Null, or a malloc'd message.
char *trash(const char *path) {
    QFile f(QString::fromUtf8(path));
    if (f.moveToTrash())
        return nullptr;
    return strdup(f.errorString().toUtf8().constData());
}

void prompt(uint64_t req, int32_t kind, const char *host, const char *text, bool canRemember, bool forKey) {
    showPrompt(req, kind, QString::fromUtf8(host), QString::fromUtf8(text), canRemember, forKey);
}

void event(uint64_t id, int32_t kind, const char *text) {
    if (id != 0) {
        TabView::dispatch(id, kind, text);
        return;
    }
    const QString t = text ? QString::fromUtf8(text) : QString();
    switch (kind) {
    case SHELLSHIP_EVENT_KEYS:
        emit Hub::instance()->keysChanged(t);
        return;
    case SHELLSHIP_EVENT_SYNC:
        emit Hub::instance()->syncDone(t);
        return;
    case SHELLSHIP_EVENT_LOG:
        emit Hub::instance()->logChanged(t.toInt());
        return;
    case SHELLSHIP_EVENT_SETTINGS:
        emit Hub::instance()->settingsChanged(t);
        return;
    case SHELLSHIP_EVENT_DONE:
        // "req\tresult"
        Hub::instance()->finish(t.section(QLatin1Char('\t'), 0, 0).toULongLong(), t.section(QLatin1Char('\t'), 1));
        return;
    case SHELLSHIP_EVENT_LISTED:
        // "req" or "req\terror"
        Hub::instance()->finish(t.section(QLatin1Char('\t'), 0, 0).toULongLong(), t.section(QLatin1Char('\t'), 1));
        return;
    case SHELLSHIP_EVENT_OUTPUT_OPENS:
    case SHELLSHIP_EVENT_OUTPUT:
    case SHELLSHIP_EVENT_OUTPUT_ENDS:
        // "number\ttext"
        OutputWindow::event(kind, t.section(QLatin1Char('\t'), 0, 0).toULongLong(), t.section(QLatin1Char('\t'), 1), window);
        return;
    }
    if (!window)
        return;
    if (kind == SHELLSHIP_EVENT_JOBS)
        window->jobsChanged();
    else if (kind == SHELLSHIP_EVENT_REFRESH)
        window->folderChanged(t);
    else if (kind == SHELLSHIP_EVENT_ENDED)
        // "failed\tthen\ttext"
        Afterwards::of(window)->ended(t.startsWith(QLatin1Char('1')), t.section(QLatin1Char('\t'), 1, 1).toInt(), t.section(QLatin1Char('\t'), 2));
}

void toast(const char *text) {
    if (window)
        window->toast(QString::fromUtf8(text));
}

void openDefault(const char *path) { QDesktopServices::openUrl(QUrl::fromLocalFile(QString::fromUtf8(path))); }

bool secretAvailable() { return keyring::available(); }
void secretLookup(uint64_t req, const char *attributes) { keyring::lookup(req, QString::fromUtf8(attributes)); }
void secretStore(uint64_t req, const char *label, const char *attributes, const char *secret) {
    keyring::store(req, QString::fromUtf8(label), QString::fromUtf8(attributes), QString::fromUtf8(secret));
}

/// Labels, message boxes and tooltips show their text as it is, unless they
/// ask for rich text: names and messages come from servers.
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

} // namespace

int main(int argc, char **argv) {
    // Started by ssh as its askpass program: answer and exit, no window.
    const int askpass = shellship_askpass_main();
    if (askpass >= 0)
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

    static const ShellShipHost host{wake, timer, trash, prompt, event, toast, openDefault, secretAvailable, secretLookup, secretStore};
    shellship_init(&host);
    shellship_apply_settings();
    applyHighlight();

    QStringList open;
    for (const QString &u : uris) {
        const QString enc = take(shellship_location_from_uri(u.toUtf8().constData()));
        if (!enc.isEmpty())
            open << enc;
    }
    MainWindow w(open);
    window = &w;
    service->setWindow(&w);
    w.show();
    if (connect)
        w.showConnect();
    return app.exec();
}
