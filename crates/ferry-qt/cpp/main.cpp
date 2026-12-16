// Ferry's Qt front end. The model (crates/ferry-model, through the Rust
// half in crates/ferry-qt/src) does the work; this is the Qt Widgets UI,
// native on Plasma through Qt's platform theme (Breeze style, colours, icons).
#include <QApplication>
#include <QFile>
#include <QTimer>

#include <atomic>
#include <cstring>

#include "bridge.h"
#include "mainwindow.h"
#include "prompts.h"
#include "tabview.h"

namespace {

std::atomic<bool> pollQueued{false};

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

void event(uint64_t id, int32_t kind, const char *text) { TabView::dispatch(id, kind, text); }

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

    static const FerryHost host{wake, timer, trash, prompt, event};
    ferry_init(&host);
    ferry_apply_settings();

    QStringList open;
    for (const QString &arg : app.arguments().mid(1)) {
        const QString enc = take(ferry_location_from_uri(arg.toUtf8().constData()));
        if (!enc.isEmpty())
            open << enc;
    }
    MainWindow window(open);
    window.show();
    return app.exec();
}
