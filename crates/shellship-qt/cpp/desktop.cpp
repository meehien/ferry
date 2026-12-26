#include "desktop.h"

#include <QApplication>
#include <QClipboard>
#include <QDesktopServices>
#include <QDir>
#include <QFile>
#include <QFileDialog>
#include <QFontDatabase>
#include <QMimeData>
#include <QMimeDatabase>
#include <QStorageInfo>
#include <QTimer>
#include <QUrl>

#include <atomic>

#include "appservice.h"
#include "keyring.h"
#include "window.h"

namespace {

std::atomic<bool> s_polls{false};
AppService *s_service = nullptr;

// Any thread. Once, however many wakes there are.
void wake() {
    if (s_polls.exchange(true))
        return;
    QMetaObject::invokeMethod(qApp, [] {
        s_polls.store(false);
        bridge::poll_tasks();
    }, Qt::QueuedConnection);
}

void devices(void *to, void (*take)(void *to, bridge::Pair device)) {
    for (const QStorageInfo &s : QStorageInfo::mountedVolumes()) {
        if (!s.isValid() || !s.isReady())
            continue;
        // What the system keeps for itself is not shown.
        const QString root = s.rootPath();
        const QByteArray type = s.fileSystemType();
        const bool first = root == QLatin1String("/");
        const auto in = [&root](const char *of) { return root.startsWith(QLatin1String(of)); };
        if (!first && (in("/proc") || in("/sys") || in("/dev") || in("/run/user") || in("/etc") || in("/var/lib") || root == QLatin1String("/boot") || type == "tmpfs" || type == "overlay"))
            continue;
        const QByteArray path = QFile::encodeName(root), name = first ? QByteArray() : (s.displayName().isEmpty() ? root : s.displayName()).toUtf8();
        take(to, {path, name});
    }
}

// Any thread. Files of this computer as Dolphin has them, those of a server by their name: they are not read.
void fileKind(bridge::Text name, bridge::Text local, void *to, void (*take)(void *to, bridge::Pair kind)) {
    static QMimeDatabase all;
    const QMimeType type = local.there() ? all.mimeTypeForFile(QString(local)) : all.mimeTypeForFile(QString(name), QMimeDatabase::MatchExtension);
    if (type.isDefault()) {
        const QByteArray comment = QString(word::DOCUMENT).toUtf8();
        return take(to, {QByteArrayLiteral("text-x-generic"), comment});
    }
    const QString icon = QIcon::hasThemeIcon(type.iconName()) ? type.iconName() : QIcon::hasThemeIcon(type.genericIconName()) ? type.genericIconName() : QStringLiteral("text-x-generic");
    const QByteArray i = icon.toUtf8(), comment = type.comment().toUtf8();
    take(to, {i, comment});
}

bool offer(bridge::List<bridge::Pair> forms, bridge::List<bridge::Text> files, bridge::Text text, bool cut) {
    auto *data = new QMimeData;
    for (const bridge::Pair &f : forms)
        data->setData(f.name, f.value.bytes());
    QList<QUrl> urls;
    for (const bridge::Text &f : files)
        urls << QUrl::fromLocalFile(QFile::decodeName(f.bytes()));
    if (!urls.isEmpty())
        data->setUrls(urls);
    if (!text.empty())
        data->setText(text);
    // As Dolphin says it.
    data->setData(QStringLiteral("application/x-kde-cutselection"), cut ? "1" : "0");
    QGuiApplication::clipboard()->setMimeData(data);
    return true;
}

void clipboard(bridge::Text form, void *to, bridge::Take take) {
    if (const QMimeData *d = QGuiApplication::clipboard()->mimeData(); d && d->hasFormat(form))
        take(to, d->data(form));
}

// After the event: the windows of the desktop have a loop of their own.
void askFile(quint64 req, std::function<QString(QWidget *)> ask) {
    QMetaObject::invokeMethod(qApp, [req, ask = std::move(ask)] {
        QWidget *from = QApplication::activeWindow();
        const QString file = ask(from ? from : MainWindow::the());
        const QByteArray name = QFile::encodeName(file);
        bridge::answered(req, file.isEmpty() ? bridge::Text() : bridge::Text(name));
    }, Qt::QueuedConnection);
}

} // namespace

void desktop::give(bridge::Host &h, AppService *service) {
    s_service = service;
    h.wake = wake;
    h.timer = [](uint64_t id, uint32_t ms) { QTimer::singleShot(int(ms), qApp, [id] { bridge::timer_fired(id); }); };
    h.attention = [](bridge::Text text) { s_service->notify(text); };
    h.text_sizes = [] {
        const int usual = QFontInfo(QApplication::font()).pixelSize();
        return bridge::At{float(usual), float(QFontInfo(QFontDatabase::systemFont(QFontDatabase::SmallestReadableFont)).pixelSize())};
    };
    h.mono = [](void *to, bridge::Take take) {
        const QByteArray name = QFontDatabase::systemFont(QFontDatabase::FixedFont).family().toUtf8();
        take(to, name);
    };
    h.devices = devices;
    h.file_kind = fileKind;
    h.open = [](bridge::Text file, void *, bridge::Take) { QDesktopServices::openUrl(QUrl::fromLocalFile(QFile::decodeName(file.bytes()))); };
    // Any thread.
    h.trash = [](bridge::Text file, void *to, bridge::Take problem) {
        QFile f(QFile::decodeName(file.bytes()));
        if (f.moveToTrash())
            return;
        const QByteArray why = f.errorString().toUtf8();
        problem(to, why);
    };
    h.keeps_secrets = keyring::available;
    h.find_secret = keyring::lookup;
    h.keep_secret = [](uint64_t req, bridge::Text label, bridge::List<bridge::Pair> owner, bridge::Text secret) { keyring::store(req, label, owner, secret); };
    h.copy_text = [](bridge::Text text) { QGuiApplication::clipboard()->setText(text); };
    h.offer = offer;
    h.clipboard = clipboard;
    h.clear_clipboard = [] { QGuiApplication::clipboard()->clear(); };
    h.choose = [](uint64_t req, bridge::Text title, bool folder, bridge::Text from) {
        askFile(req, [title = QString(title), from = QFile::decodeName(from.bytes()), folder](QWidget *w) {
            if (from.isEmpty())
                return folder ? QFileDialog::getExistingDirectory(w, title) : QFileDialog::getOpenFileName(w, title);
            // A folder to begin with is a hidden one, that of the keys.
            QFileDialog d(w, title, from);
            d.setFileMode(folder ? QFileDialog::Directory : QFileDialog::ExistingFile);
            d.setFilter(d.filter() | QDir::Hidden);
            return d.exec() == QDialog::Accepted ? d.selectedFiles().value(0) : QString();
        });
    };
    h.save = [](uint64_t req, bridge::Text title, bridge::Text name) {
        askFile(req, [title = QString(title), name = QString(name)](QWidget *w) { return QFileDialog::getSaveFileName(w, title, QDir::home().filePath(name)); });
    };
}
