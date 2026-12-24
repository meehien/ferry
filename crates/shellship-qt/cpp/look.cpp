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

// Empty without a theme.
QHash<QByteArray, QString> theme;

QColor of(const char *key) { return QColor(theme.value(key)); }

QColor mixed(const QColor &a, const QColor &b, qreal t) {
    auto m = [t](float x, float y) { return float(x + (y - x) * t); };
    return QColor::fromRgbF(m(a.redF(), b.redF()), m(a.greenF(), b.greenF()), m(a.blueF(), b.blueF()));
}

void draw(QPainter *painter, const QRect &rect, const QString &key, const std::function<char *()> &svg) {
    static QHash<QString, std::shared_ptr<QSvgRenderer>> ready;
    auto &r = ready[key];
    if (!r)
        r = std::make_shared<QSvgRenderer>(take(svg()).toUtf8());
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
        draw(painter, rect, QString::fromLatin1(m_name + colour), [&] { return shellship_icon_svg(m_name.constData(), colour.constData()); });
    }
    QIconEngine *clone() const override { return new Lines(m_name, m_own); }

private:
    QByteArray m_name;
    QColor m_own;
};

class Folder : public Drawn {
public:
    void paint(QPainter *painter, const QRect &rect, QIcon::Mode mode, QIcon::State state) override {
        if (theme.isEmpty()) {
            QIcon::fromTheme(QStringLiteral("folder")).paint(painter, rect, Qt::AlignCenter, mode, state);
            return;
        }
        const QByteArray colour = theme.value("folder").toLatin1();
        draw(painter, rect, QLatin1String("folder") + QLatin1String(colour), [&] { return shellship_folder_svg(colour.constData()); });
    }
    QIconEngine *clone() const override { return new Folder; }
};

// Breeze draws bars, frames and hovered buttons with KDE's colour schemes, not with the palette.
QString schemeFile() {
    const QColor window = of("window"), text = of("text"), accent = of("accent"), weak = of("secondary");
    auto rgb = [](const QColor &c) { return QStringLiteral("%1,%2,%3").arg(c.red()).arg(c.green()).arg(c.blue()); };
    QString out;
    auto group = [&](const char *name, const QColor &back, const QColor &other, const QColor &fore) {
        out += QStringLiteral("[%1]\nBackgroundNormal=%2\nBackgroundAlternate=%3\nForegroundNormal=%4\nForegroundInactive=%5\nForegroundActive=%6\n"
                              "ForegroundLink=%6\nForegroundVisited=%6\nForegroundNegative=218,68,83\nForegroundNeutral=246,116,0\nForegroundPositive=39,174,96\n"
                              "DecorationFocus=%7\nDecorationHover=%7\n\n")
                   .arg(QLatin1String(name), rgb(back), rgb(other), rgb(fore), rgb(weak), rgb(of("--accent-color")), rgb(accent));
    };
    const QColor button = mixed(window, text, 0.06);
    group("Colors:Window", window, mixed(window, text, 0.03), text);
    group("Colors:View", of("list"), of("alternate"), text);
    group("Colors:Button", button, mixed(window, text, 0.1), text);
    group("Colors:Selection", accent, accent, of("--accent-fg-color"));
    group("Colors:Tooltip", of("--popover-bg-color"), window, text);
    group("Colors:Complementary", window, mixed(window, text, 0.03), text);
    group("Colors:Header", of("toolbar"), of("toolbar"), text);
    group("Colors:Header][Inactive", of("toolbar"), of("toolbar"), text);
    out += QStringLiteral("[WM]\nactiveBackground=%1\nactiveForeground=%2\ninactiveBackground=%1\ninactiveForeground=%3\n\n[General]\nColorScheme=ShellShip\nName=ShellShip\n")
               .arg(rgb(of("toolbar")), rgb(text), rgb(weak));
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
    const QColor window = of("window"), text = of("text"), accent = of("accent"), onAccent = of("--accent-fg-color"), list = of("list");
    QPalette p;
    for (const auto g : {QPalette::Active, QPalette::Inactive, QPalette::Disabled}) {
        const bool off = g == QPalette::Disabled;
        const QColor fore = off ? mixed(text, window, 0.55) : text;
        p.setColor(g, QPalette::Window, window);
        p.setColor(g, QPalette::WindowText, fore);
        p.setColor(g, QPalette::Base, list);
        p.setColor(g, QPalette::AlternateBase, of("alternate"));
        p.setColor(g, QPalette::Text, fore);
        p.setColor(g, QPalette::PlaceholderText, of("secondary"));
        p.setColor(g, QPalette::Button, mixed(window, text, 0.06));
        p.setColor(g, QPalette::ButtonText, fore);
        p.setColor(g, QPalette::BrightText, Qt::white);
        p.setColor(g, QPalette::Highlight, g == QPalette::Active ? accent : of("inactive-selection"));
        p.setColor(g, QPalette::HighlightedText, g == QPalette::Active ? onAccent : fore);
        p.setColor(g, QPalette::Accent, accent);
        p.setColor(g, QPalette::Link, of("--accent-color"));
        p.setColor(g, QPalette::LinkVisited, of("--accent-color"));
        p.setColor(g, QPalette::ToolTipBase, of("--popover-bg-color"));
        p.setColor(g, QPalette::ToolTipText, text);
        p.setColor(g, QPalette::Light, mixed(window, Qt::white, 0.12));
        p.setColor(g, QPalette::Midlight, mixed(window, Qt::white, 0.06));
        p.setColor(g, QPalette::Mid, of("lines"));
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

void apply() {
    theme.clear();
    for (const QString &line : take(shellship_theme()).split(QLatin1Char('\n'), Qt::SkipEmptyParts))
        theme.insert(line.section(QLatin1Char('\t'), 0, 0).toUtf8(), line.section(QLatin1Char('\t'), 1));
    const bool own = !theme.isEmpty();
    // These have palettes of their own from the desktop's theme.
    static const auto classes = {"QMenuBar", "QMenu", "QToolBar", "QHeaderView", "Sidebar", "QTipLabel"};
    static QHash<QByteArray, QPalette> original;
    for (const char *c : classes)
        if (!original.contains(c))
            original.insert(c, QApplication::palette(c));

    qApp->setProperty("KDE_COLOR_SCHEME_PATH", own ? QVariant(schemeFile()) : QVariant());
    const QColor chosen = own ? of("accent") : QColor(take(shellship_setting("highlight")));
    ShellShipStyle::setHighlight(chosen);
    ShellShipStyle::setTabs(own ? of("--shellship-tab-selected") : QColor(), own ? mixed(of("--window-bg-color"), of("--window-fg-color"), 0.04) : QColor());
    const QPalette p = own ? themed() : highlighted(chosen);
    QApplication::setPalette(p);
    for (const char *c : classes) {
        const QByteArray name(c);
        QPalette q = own ? p : original.value(name);
        if (own) {
            const QColor back = name == "QMenu" || name == "QTipLabel" ? of("--popover-bg-color") : name == "QHeaderView" ? of("bars") : name == "Sidebar" ? of("sidebar") : of("toolbar");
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

QColor colour(const char *key, const QColor &other) { return theme.isEmpty() ? other : of(key); }

QIcon folder() { return QIcon(new Folder); }

QIcon named(const QString &name) {
    if (name.startsWith(QLatin1String("sign:")))
        return QIcon(new Lines(name.section(QLatin1Char(':'), 1, 1).toLatin1(), QColor(name.section(QLatin1Char(':'), 2))));
    // Freedesktop names; Breeze has the -symbolic ones too, but plain ones fit menus.
    QString plain = name;
    return QIcon::fromTheme(plain.remove(QLatin1String("-symbolic")));
}

QIcon tool(const QByteArray &name) {
    if (take(shellship_setting("toolbar-icons")) != QLatin1String("desktop"))
        return QIcon(new Lines(name));
    static const QHash<QByteArray, const char *> names{
        {"sidebar", "sidebar-expand-left"}, {"back", "go-previous"},       {"forward", "go-next"},           {"folder-up", "go-up"},
        {"view-list", "view-list-details"}, {"view-icons", "view-list-icons"}, {"view-columns", "view-file-columns"}, {"search", "search"},
        {"star", "starred"},                {"connect", "network-connect"}, {"disconnect", "network-disconnect"}, {"terminal", "utilities-terminal"},
        {"edit-file", "document-edit"},     {"code", "code-context"},      {"sync", "folder-sync"},          {"copy", "edit-copy"},
        {"move", "edit-cut"},               {"new-folder", "folder-new"},  {"trash", "edit-delete"},         {"info", "document-properties"},
        {"eye", "view-hidden"},             {"link", "view-split-left-right"}, {"differences", "vcs-diff"},  {"swap", "object-flip-horizontal"},
        {"filter", "view-filter"},          {"reload", "view-refresh"},    {"add", "tab-new"},               {"transfers", "folder-download"},
        {"key", "dialog-password"},         {"settings", "configure"},     {"run", "system-run"},            {"menu", "application-menu"},
    };
    return QIcon::fromTheme(QString::fromLatin1(names.value(name, "")), QIcon(new Lines(name)));
}

} // namespace look
