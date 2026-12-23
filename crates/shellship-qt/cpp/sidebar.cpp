#include "sidebar.h"

#include <QHeaderView>
#include <QMenu>
#include <QStorageInfo>

#include "bridge.h"
#include "layout.h"
#include "dialogs.h"
#include "filemodel.h"

namespace {
constexpr int EncodedRole = Qt::UserRole + 1;
constexpr int TagRole = Qt::UserRole + 2;

QTreeWidgetItem *section(QTreeWidget *tree, const QString &title) {
    auto *s = new QTreeWidgetItem(tree, {title});
    s->setFlags(Qt::ItemIsEnabled);
    QFont f = s->font(0);
    f.setBold(true);
    s->setFont(0, f);
    s->setExpanded(true);
    return s;
}

void entry(QTreeWidgetItem *parent, const QString &name, const QString &detail, const QString &icon, const QString &encoded) {
    auto *i = new QTreeWidgetItem(parent, {name});
    i->setIcon(0, QIcon::fromTheme(icon));
    i->setToolTip(0, detail);
    i->setData(0, EncodedRole, encoded);
}
} // namespace

Sidebar::Sidebar(QWidget *parent) : QTreeWidget(parent) {
    setHeaderHidden(true);
    setRootIsDecorated(false);
    setIndentation(8);
    setFrameShape(QFrame::NoFrame);
    setIconSize(QSize(ui::icon(), ui::icon()));
    setMinimumWidth(ui::chars(22));
    setContextMenuPolicy(Qt::CustomContextMenu);
    connect(this, &QTreeWidget::itemClicked, this, [this](QTreeWidgetItem *i) {
        const QString tag = i->data(0, TagRole).toString();
        if (!tag.isEmpty()) {
            emit tagRequested(tag);
            return;
        }
        const QString enc = i->data(0, EncodedRole).toString();
        if (!enc.isEmpty())
            emit openRequested(enc);
    });
    connect(this, &QWidget::customContextMenuRequested, this, [this](const QPoint &pos) {
        QTreeWidgetItem *i = itemAt(pos);
        const QString enc = i ? i->data(0, EncodedRole).toString() : QString();
        if (enc.isEmpty())
            return;
        QMenu menu(this);
        if (i->parent() && i->parent()->text(0) == tr("Servers")) {
            const QAction *a = menu.addAction(QIcon::fromTheme(QStringLiteral("document-edit")), tr("Edit Connection…"));
            if (menu.exec(viewport()->mapToGlobal(pos)) == a)
                emit editConnectionRequested(take(shellship_location_server(enc.toUtf8().constData())));
            return;
        }
        if (!shellship_is_favorite(enc.toUtf8().constData()))
            return;
        QAction *edit = menu.addAction(QIcon::fromTheme(QStringLiteral("document-edit")), tr("Edit Favorite…"));
        QAction *remove = menu.addAction(QIcon::fromTheme(QStringLiteral("list-remove")), tr("Remove from Favorites"));
        QAction *chosen = menu.exec(viewport()->mapToGlobal(pos));
        if (chosen == remove)
            shellship_set_favorite(enc.toUtf8().constData(), false);
        if (chosen == remove || (chosen && chosen == edit && editFavoriteDialog(enc, window()))) {
            reload();
            emit favoritesChanged();
        }
    });
}

void Sidebar::showEvent(QShowEvent *event) {
    reload();
    QTreeWidget::showEvent(event);
}

void Sidebar::reload() {
    clear();
    QTreeWidgetItem *places = section(this, tr("Places"));
    QTreeWidgetItem *servers = nullptr;
    for (const QString &line : take(shellship_places()).split(QLatin1Char('\n'), Qt::SkipEmptyParts)) {
        const QStringList f = line.split(QLatin1Char('\t'));
        if (f.size() < 5)
            continue;
        QString icon = f[2];
        icon.remove(QLatin1String("-symbolic"));
        if (f[4] == QLatin1String("server")) {
            if (!servers)
                servers = section(this, tr("Servers"));
            entry(servers, f[0], f[1], icon, f[3]);
        } else {
            entry(places, f[0], f[1], icon, f[3]);
        }
    }
    // Mounted file systems with a real path, as Dolphin's Devices.
    QTreeWidgetItem *devices = section(this, tr("Devices"));
    for (const QStorageInfo &s : QStorageInfo::mountedVolumes()) {
        if (!s.isValid() || !s.isReady())
            continue;
        const QString root = s.rootPath();
        const QByteArray type = s.fileSystemType();
        const bool system = root == QLatin1String("/");
        if (!system && (root.startsWith(QLatin1String("/proc")) || root.startsWith(QLatin1String("/sys")) || root.startsWith(QLatin1String("/dev")) ||
                        root.startsWith(QLatin1String("/run/user")) || root == QLatin1String("/boot") || type == "tmpfs" || type == "overlay" ||
                        root.startsWith(QLatin1String("/etc")) || root.startsWith(QLatin1String("/var/lib"))))
            continue;
        const QString name = system ? tr("File System") : (s.displayName().isEmpty() ? root : s.displayName());
        entry(devices, name, root, system ? QStringLiteral("drive-harddisk-root") : QStringLiteral("drive-harddisk"), QStringLiteral("local|") + root);
    }
    // Colour tags: show only items with one in the active tab.
    QTreeWidgetItem *tags = section(this, tr("Tags"));
    for (const QString &line : take(shellship_tag_colours()).split(QLatin1Char('\n'), Qt::SkipEmptyParts)) {
        auto *t = new QTreeWidgetItem(tags, {line.section(QLatin1Char('\t'), 1)});
        t->setIcon(0, FileModel::tagDots({line.section(QLatin1Char('\t'), 0, 0)}));
        t->setData(0, TagRole, line.section(QLatin1Char('\t'), 0, 0));
    }
    expandAll();
}
