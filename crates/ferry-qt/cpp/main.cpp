// Ferry's Qt front end. The model (crates/ferry-model, through the Rust
// half in crates/ferry-qt/src) does the work; this is the Qt Widgets UI,
// native on Plasma through Qt's platform theme (Breeze style, colours, icons).
#include <QApplication>
#include <QDBusConnection>
#include <QDesktopServices>
#include <QFile>
#include <QPointer>
#include <QStyleFactory>
#include <QTimer>
#include <QUrl>

#include <atomic>
#include <cstring>

#include "appservice.h"
#include "bridge.h"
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

// Any thread: run ferry_poll on the UI thread soon (once, however many wakes).
void wake() {
    if (pollQueued.exchange(true))
        return;
    QMetaObject::invokeMethod(
        qApp,
        [] {
            pollQueued.store(false);
            ferry_poll();
        },
        Qt::QueuedConnection);
}

void timer(uint64_t id, uint32_t ms) {
    QTimer::singleShot(static_cast<int>(ms), qApp, [id] { ferry_timer_fired(id); });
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
    case FERRY_EVENT_KEYS:
        emit Hub::instance()->keysChanged(t);
        return;
    case FERRY_EVENT_SYNC:
        emit Hub::instance()->syncDone(t);
        return;
    case FERRY_EVENT_DONE:
        // "req\tresult"
        Hub::instance()->finish(t.section(QLatin1Char('\t'), 0, 0).toULongLong(), t.section(QLatin1Char('\t'), 1));
        return;
    case FERRY_EVENT_LISTED:
        // "req" or "req\terror"
        Hub::instance()->finish(t.section(QLatin1Char('\t'), 0, 0).toULongLong(), t.section(QLatin1Char('\t'), 1));
        return;
    }
    if (!window)
        return;
    if (kind == FERRY_EVENT_JOBS)
        window->jobsChanged();
    else if (kind == FERRY_EVENT_REFRESH)
        window->folderChanged(t);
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

} // namespace

int main(int argc, char **argv) {
    // Started by ssh as its askpass program: answer and exit, no window.
    const int askpass = ferry_askpass_main();
    if (askpass >= 0)
        return askpass;

    QApplication app(argc, argv);
    QApplication::setApplicationName(QStringLiteral("ferry"));
    QApplication::setApplicationDisplayName(QStringLiteral("Ferry"));
    QApplication::setDesktopFileName(QStringLiteral("io.github.meehien.Ferry"));
    QApplication::setStyle(new FerryStyle(QStyleFactory::create(QApplication::style()->name())));

    // Arguments as the GTK version takes them: locations (paths, file://,
    // sftp://, ferry://), --connect, and --gapplication-service (D-Bus activation).
    bool connect = false;
    QStringList uris;
    for (const QString &arg : app.arguments().mid(1)) {
        if (arg == QLatin1String("--connect"))
            connect = true;
        else if (!arg.startsWith(QLatin1String("--")))
            uris << arg;
    }
    // One Ferry per session: a second launch hands its request to the first.
    if (!AppService::claim()) {
        AppService::forward(uris, connect);
        return 0;
    }
    auto *root = new QObject(&app);
    auto *service = new AppService(root);
    QDBusConnection::sessionBus().registerObject(QStringLiteral("/io/github/meehien/Ferry"), root);

    static const FerryHost host{wake, timer, trash, prompt, event, toast, openDefault, secretAvailable, secretLookup, secretStore};
    ferry_init(&host);
    ferry_apply_settings();
    applyHighlight();

    QStringList open;
    for (const QString &u : uris) {
        const QString enc = take(ferry_location_from_uri(u.toUtf8().constData()));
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
