#include "look.h"

#include <QApplication>
#include <QCryptographicHash>
#include <QDir>
#include <QFile>
#include <QHash>
#include <QIconEngine>
#include <QPainter>
#include <QPalette>
#include <QPixmap>
#include <QStandardPaths>
#include <QSvgRenderer>

#include <functional>
#include <memory>

#include "bridge.h"
#include "style.h"

namespace {

// Without a window colour all is as the desktop has it.
look::Colours theme;
bool desktopTools = false;

QColor of(const bridge::Colour *c) { return c ? QColor(c->r, c->g, c->b, c->a) : QColor(); }

QString given(const std::function<void(void *, bridge::Take)> &give) {
    QString out;
    give(&out, [](void *to, bridge::Text text) { *static_cast<QString *>(to) = text; });
    return out;
}

QColor mixed(const QColor &a, const QColor &b, qreal t) {
    auto m = [t](float x, float y) { return float(x + (y - x) * t); };
    return QColor::fromRgbF(m(a.redF(), b.redF()), m(a.greenF(), b.greenF()), m(a.blueF(), b.blueF()));
}

void draw(QPainter *painter, const QRect &rect, const QString &key, const std::function<QString()> &svg) {
    static QHash<QString, std::shared_ptr<QSvgRenderer>> ready;
    auto &r = ready[key];
    if (!r)
        r = std::make_shared<QSvgRenderer>(svg().toUtf8());
    const int side = qMin(rect.width(), rect.height());
    QRectF square(0, 0, side, side);
    square.moveCenter(QRectF(rect).center());
    painter->save();
    painter->setRenderHint(QPainter::Antialiasing);
    r->render(painter, square);
    painter->restore();
}

// Drawn when it is shown, so it has the size of the screen's pixels and the colours of that moment.
class Drawn : public QIconEngine {
public:
    QPixmap pixmap(const QSize &size, QIcon::Mode mode, QIcon::State state) override {
        QPixmap p(size);
        p.fill(Qt::transparent);
        QPainter painter(&p);
        paint(&painter, QRect(QPoint(), size), mode, state);
        return p;
    }
};

class Lines : public Drawn {
public:
    explicit Lines(QByteArray name, QColor own = QColor()) : m_name(std::move(name)), m_own(own) {}
    void paint(QPainter *painter, const QRect &rect, QIcon::Mode mode, QIcon::State) override {
        const QPalette p = QApplication::palette("QToolBar");
        const QColor c = mode == QIcon::Selected   ? p.color(QPalette::HighlightedText)
                         : m_own.isValid()         ? m_own
                         : mode == QIcon::Disabled ? p.color(QPalette::Disabled, QPalette::ButtonText)
                                                   : p.color(QPalette::Active, QPalette::ButtonText);
        const QByteArray colour = c.name().toLatin1();
        draw(painter, rect, QString::fromLatin1(m_name + colour), [&] { return given([&](void *to, bridge::Take take) { bridge::line_picture(m_name, colour, to, take); }); });
    }
    QIconEngine *clone() const override { return new Lines(m_name, m_own); }

private:
    QByteArray m_name;
    QColor m_own;
};

class Folder : public Drawn {
public:
    void paint(QPainter *painter, const QRect &rect, QIcon::Mode mode, QIcon::State state) override {
        if (!theme.window.isValid()) {
            QIcon::fromTheme(QStringLiteral("folder")).paint(painter, rect, Qt::AlignCenter, mode, state);
            return;
        }
        const QColor c = theme.folder;
        draw(painter, rect, QLatin1String("folder") + c.name(), [&] {
            return given([&](void *to, bridge::Take take) { bridge::folder_picture(uint8_t(c.red()), uint8_t(c.green()), uint8_t(c.blue()), to, take); });
        });
    }
    QIconEngine *clone() const override { return new Folder; }
};

// Breeze draws bars, frames and hovered buttons with KDE's colour schemes, not with the palette.
QString schemeFile() {
    const QColor window = theme.window, text = theme.text, accent = theme.accent, weak = theme.secondary;
    auto rgb = [](const QColor &c) { return QStringLiteral("%1,%2,%3").arg(c.red()).arg(c.green()).arg(c.blue()); };
    QString out;
    auto group = [&](const char *name, const QColor &back, const QColor &other, const QColor &fore) {
        out += QStringLiteral("[%1]\nBackgroundNormal=%2\nBackgroundAlternate=%3\nForegroundNormal=%4\nForegroundInactive=%5\nForegroundActive=%6\n"
                              "ForegroundLink=%6\nForegroundVisited=%6\nForegroundNegative=218,68,83\nForegroundNeutral=246,116,0\nForegroundPositive=39,174,96\n"
                              "DecorationFocus=%7\nDecorationHover=%7\n\n")
                   .arg(QLatin1String(name), rgb(back), rgb(other), rgb(fore), rgb(weak), rgb(theme.accentText), rgb(accent));
    };
    const QColor button = mixed(window, text, 0.06);
    group("Colors:Window", window, mixed(window, text, 0.03), text);
    group("Colors:View", theme.list, theme.zebra, text);
    group("Colors:Button", button, mixed(window, text, 0.1), text);
    group("Colors:Selection", accent, accent, theme.onAccent);
    group("Colors:Tooltip", theme.popover, window, text);
    group("Colors:Complementary", window, mixed(window, text, 0.03), text);
    group("Colors:Header", theme.toolbar, theme.toolbar, text);
    group("Colors:Header][Inactive", theme.toolbar, theme.toolbar, text);
    out += QStringLiteral("[WM]\nactiveBackground=%1\nactiveForeground=%2\ninactiveBackground=%1\ninactiveForeground=%3\n\n[General]\nColorScheme=ShellShip\nName=ShellShip\n")
               .arg(rgb(theme.toolbar), rgb(text), rgb(weak));
    // A new name for new colours: KDE keeps what it has read under the name of a file.
    const QString name = QStringLiteral("theme-%1.colors").arg(QString::fromLatin1(QCryptographicHash::hash(out.toUtf8(), QCryptographicHash::Sha1).toHex().left(12)));
    QDir dir(QStandardPaths::writableLocation(QStandardPaths::GenericCacheLocation) + QStringLiteral("/shellship"));
    dir.mkpath(QStringLiteral("."));
    for (const QString &old : dir.entryList({QStringLiteral("theme-*.colors")}))
        if (old != name)
            dir.remove(old);
    QFile f(dir.filePath(name));
    if (!f.exists() && f.open(QIODevice::WriteOnly))
        f.write(out.toUtf8());
    return f.fileName();
}

QPalette themed() {
    const QColor window = theme.window, text = theme.text, accent = theme.accent, onAccent = theme.onAccent, list = theme.list;
    QPalette p;
    for (const auto g : {QPalette::Active, QPalette::Inactive, QPalette::Disabled}) {
        const bool off = g == QPalette::Disabled;
        const QColor fore = off ? mixed(text, window, 0.55) : text;
        p.setColor(g, QPalette::Window, window);
        p.setColor(g, QPalette::WindowText, fore);
        p.setColor(g, QPalette::Base, list);
        p.setColor(g, QPalette::AlternateBase, theme.zebra);
        p.setColor(g, QPalette::Text, fore);
        p.setColor(g, QPalette::PlaceholderText, theme.secondary);
        p.setColor(g, QPalette::Button, mixed(window, text, 0.06));
        p.setColor(g, QPalette::ButtonText, fore);
        p.setColor(g, QPalette::BrightText, Qt::white);
        p.setColor(g, QPalette::Highlight, g == QPalette::Active ? accent : theme.otherSelection);
        p.setColor(g, QPalette::HighlightedText, g == QPalette::Active ? onAccent : fore);
        p.setColor(g, QPalette::Accent, accent);
        p.setColor(g, QPalette::Link, theme.accentText);
        p.setColor(g, QPalette::LinkVisited, theme.accentText);
        p.setColor(g, QPalette::ToolTipBase, theme.popover);
        p.setColor(g, QPalette::ToolTipText, text);
        p.setColor(g, QPalette::Light, mixed(window, Qt::white, 0.12));
        p.setColor(g, QPalette::Midlight, mixed(window, Qt::white, 0.06));
        p.setColor(g, QPalette::Mid, theme.line);
        p.setColor(g, QPalette::Dark, mixed(window, Qt::black, 0.35));
        p.setColor(g, QPalette::Shadow, Qt::black);
    }
    return p;
}

// Only the highlight is set: every other colour still is the desktop's, also
// after a change of its colour scheme.
QPalette highlighted(const QColor &c) {
    QPalette p;
    if (c.isValid()) {
        const QColor text = c.lightnessF() > 0.6 ? QColor(Qt::black) : QColor(Qt::white);
        for (const auto group : {QPalette::Active, QPalette::Inactive}) {
            p.setColor(group, QPalette::Highlight, c);
            p.setColor(group, QPalette::HighlightedText, text);
            p.setColor(group, QPalette::Accent, c);
        }
        p.setColor(QPalette::Disabled, QPalette::Highlight, c.darker(140));
    }
    return p;
}

} // namespace

namespace look {

void apply(const bridge::Theme &t) {
    theme = {of(t.window), of(t.text), of(t.list), of(t.toolbar), of(t.sidebar), of(t.popover), of(t.accent), of(t.accent_text), of(t.on_accent),
             of(t.zebra), of(t.secondary), of(t.bar), of(t.line), of(t.other_selection), of(t.tab), of(t.folder)};
    desktopTools = t.desktop_icons;
    ShellShipStyle::setTabColours((t.tab_bar ? 1 : 0) | (t.tab_tint ? 2 : 0));
    const bool own = theme.window.isValid();
    // These have palettes of their own from the desktop's theme.
    static const auto classes = {"QMenuBar", "QMenu", "QToolBar", "QHeaderView", "Sidebar", "QTipLabel"};
    static QHash<QByteArray, QPalette> original;
    for (const char *c : classes)
        if (!original.contains(c))
            original.insert(c, QApplication::palette(c));

    qApp->setProperty("KDE_COLOR_SCHEME_PATH", own ? QVariant(schemeFile()) : QVariant());
    const QColor chosen = theme.accent;
    ShellShipStyle::setHighlight(chosen);
    ShellShipStyle::setTabs(own ? theme.tab : QColor(), own ? mixed(theme.window, theme.text, 0.04) : QColor());
    const QPalette p = own ? themed() : highlighted(chosen);
    QApplication::setPalette(p);
    for (const char *c : classes) {
        const QByteArray name(c);
        QPalette q = own ? p : original.value(name);
        if (own) {
            const QColor back = name == "QMenu" || name == "QTipLabel" ? theme.popover : name == "QHeaderView" ? theme.bar : name == "Sidebar" ? theme.sidebar : theme.toolbar;
            for (const auto role : {QPalette::Window, QPalette::Button, QPalette::Base})
                q.setColor(role, back);
        } else if (chosen.isValid() && name.startsWith("QMenu")) {
            for (const auto group : {QPalette::Active, QPalette::Inactive})
                for (const auto role : {QPalette::Highlight, QPalette::HighlightedText})
                    q.setColor(group, role, p.color(group, role));
        } else if (!name.startsWith("QMenu")) {
            // Nothing set: it follows the desktop.
            q = QPalette();
        }
        QApplication::setPalette(q, c);
    }
}

QColor colour(QColor Colours::*part, const QColor &other) { return theme.window.isValid() ? theme.*part : other; }

QColor colour(const bridge::Colour *c) { return of(c); }

QIcon folder() { return QIcon(new Folder); }

// scripts/press-everything.sh fails when a picture is not there.
static QIcon found(const QString &name) {
    const QIcon i = QIcon::fromTheme(name);
    if (i.isNull())
        qWarning("no picture %s", qPrintable(name));
    return i;
}

QIcon named(const QString &name, const QColor &colour) {
    static QHash<QString, bool> lines;
    if (name.isEmpty())
        return {};
    if (name == QLatin1String("folder"))
        return folder();
    if (name.endsWith(QLatin1String("-symbolic"))) // Breeze has these too, but plain ones fit menus.
        return found(name.chopped(9));
    auto known = lines.constFind(name);
    if (known == lines.constEnd())
        known = lines.insert(name, !given([&](void *to, bridge::Take take) { bridge::line_picture(name.toUtf8(), QByteArrayLiteral("#000000"), to, take); }).isEmpty());
    return *known ? QIcon(new Lines(name.toLatin1(), colour)) : found(name);
}

QIcon dot(const QColor &colour) {
    const int size = 10;
    QPixmap pm(size + 3, size);
    pm.fill(Qt::transparent);
    QPainter p(&pm);
    p.setRenderHint(QPainter::Antialiasing);
    p.setBrush(colour);
    p.setPen(Qt::NoPen);
    p.drawEllipse(0, 0, size, size);
    return QIcon(pm);
}

QIcon action(const QString &id) {
    static const QHash<QString, const char *> names{
        {"copy-to-other", "edit-copy"}, {"copy-with-options", "edit-copy"}, {"move-to-other", "edit-cut"}, {"clipboard-cut", "edit-cut"},
        {"move-to", "edit-cut"}, {"new-folder", "folder-new"}, {"new-folder-with", "folder-new"}, {"new-file", "document-new"},
        {"new-link", "insert-link"}, {"change-link", "edit-link"}, {"show-original", "go-jump"}, {"find", "edit-find"},
        {"compare", "kompare"}, {"compress", "archive-insert"}, {"extract", "archive-extract"}, {"clipboard-copy", "edit-copy"},
        {"copy-name", "edit-copy"}, {"copy-url", "edit-copy"}, {"copy-to", "edit-copy"}, {"clipboard-paste", "edit-paste"},
        {"delete", "edit-delete"}, {"delete-permanently", "edit-delete-shred"}, {"rename", "edit-rename"}, {"duplicate", "edit-duplicate"},
        {"edit", "document-edit"}, {"open-selected", "document-open"}, {"open-default", "document-open"}, {"open-with", "document-open"},
        {"open-in-new-tab", "tab-new"}, {"new-tab", "tab-new"}, {"open-local", "computer"}, {"open-in-other", "view-split-left-right"},
        {"tab-to-other", "view-split-left-right"}, {"sync-browsing", "view-split-left-right"}, {"quick-open", "search"},
        {"preferences", "configure"}, {"tab-options", "configure"}, {"terminal", "utilities-terminal"}, {"add-favorite", "bookmark-new"},
        {"select-all", "edit-select-all"}, {"select-invert", "edit-select-invert"}, {"filter", "view-filter"}, {"close-tab", "tab-close"},
        {"close-other-tabs", "tab-close-other"}, {"duplicate-tab", "tab-duplicate"}, {"pin-tab", "window-pin"}, {"back", "go-previous"},
        {"forward", "go-next"}, {"go-up", "go-up"}, {"reload", "view-refresh"}, {"connect", "network-connect"},
        {"manage-connections", "network-server"}, {"known-hosts", "network-server"}, {"connection-settings", "network-server"},
        {"go-home", "go-home"}, {"copy-path", "edit-copy-path"}, {"quit", "application-exit"}, {"get-info", "document-properties"},
        {"checksums", "document-encrypt"}, {"key-settings", "document-encrypt"}, {"preview", "document-preview"}, {"sync", "folder-sync"},
        {"saved", "folder-saved-search"}, {"ssh-keys", "dialog-password"}, {"new-key", "list-add"}, {"import-key", "document-import"},
        {"workspaces", "project-development"}, {"quick-select", "edit-select"}, {"disconnect", "network-disconnect"},
        {"server-information", "help-about"}, {"about", "help-about"}, {"show-log", "view-list-text"},
        {"shortcuts", "configure-shortcuts"}, {"mark-differences", "vcs-diff"}, {"swap-panes", "object-flip-horizontal"},
        {"view-mode::list", "view-list-details"}, {"view-mode::icons", "view-list-icons"}, {"view-mode::columns", "view-file-columns"},
        {"show-hidden", "view-hidden"}, {"view-options", "view-list-details"}, {"show-transfers", "folder-download"},
        {"show-menu-bar", "show-menu"}, {"show-toolbar", "configure-toolbars"}, {"customize-toolbar", "configure-toolbars"},
        {"show-status-bar", "kt-show-statusbar"}, {"edit-commands", "system-run"}, {"commands", "system-run"}, {"sort-by", "view-sort"}, {"group-by", "view-group"}, {"tags", "tag"},
    };
    // These have different names in the themes.
    const auto first = [](std::initializer_list<const char *> all) {
        for (const char *name : all)
            if (QIcon::hasThemeIcon(QString::fromLatin1(name)))
                return QIcon::fromTheme(QString::fromLatin1(name));
        return QIcon();
    };
    if (id == QLatin1String("open-vscode"))
        return first({"vscode", "visual-studio-code", "com.visualstudio.code", "code-oss", "code-context"});
    if (id == QLatin1String("show-sidebar"))
        return first({"sidebar-show", "sidebar-expand-left"});
    const char *known = names.value(id);
    return known ? found(QString::fromLatin1(known)) : QIcon();
}

QIcon button(const QString &name) {
    static const QHash<QString, const char *> names{
        {"sidebar", "sidebar-expand-left"}, {"back", "go-previous"},       {"forward", "go-next"},           {"folder-up", "go-up"},
        {"view-list", "view-list-details"}, {"view-icons", "view-list-icons"}, {"view-columns", "view-file-columns"}, {"search", "search"},
        {"star", "starred"},                {"connect", "network-connect"}, {"disconnect", "network-disconnect"}, {"terminal", "utilities-terminal"},
        {"edit-file", "document-edit"},     {"code", "code-context"},      {"sync", "folder-sync"},          {"copy", "edit-copy"},
        {"move", "edit-cut"},               {"new-folder", "folder-new"},  {"trash", "edit-delete"},         {"info", "document-properties"},
        {"eye", "view-hidden"},             {"link", "view-split-left-right"}, {"differences", "vcs-diff"},  {"swap", "object-flip-horizontal"},
        {"filter", "view-filter"},          {"reload", "view-refresh"},    {"add", "tab-new"},               {"transfers", "folder-download"},
        {"key", "dialog-password"},         {"settings", "configure"},     {"run", "system-run"},            {"menu", "application-menu"},
        {"save", "document-save-as"},       {"clear-history", "edit-clear-history"}, {"stop", "process-stop"}, {"edit", "document-edit"},
        {"close", "edit-clear"},            {"up", "go-up"},               {"down", "go-down"},              {"more", "overflow-menu"},
        {"pause", "media-playback-pause"},  {"play", "media-playback-start"}, {"next", "media-skip-forward"}, {"list", "view-list-text"},
        {"reset", "edit-undo"},             {"pin", "window-pin"}, {"warning", "dialog-warning"},         {"right", "go-next"},
        {"shellship-upload-symbolic", "edit-copy"}, {"shellship-download-symbolic", "edit-copy"},
    };
    const char *known = names.value(name);
    const QIcon i = known ? found(QString::fromLatin1(known)) : QIcon();
    return i.isNull() ? named(name) : i;
}

QIcon tool(const QString &name) { return desktopTools ? button(name) : QIcon(new Lines(name.toLatin1())); }

} // namespace look
