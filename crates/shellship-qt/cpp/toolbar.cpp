#include "toolbar.h"

#include <QComboBox>
#include <QCoreApplication>
#include <QDialogButtonBox>
#include <QDrag>
#include <QDragEnterEvent>
#include <QHBoxLayout>
#include <QLabel>
#include <QMenu>
#include <QMimeData>
#include <QPainter>
#include <QPushButton>
#include <QTimer>
#include <QVBoxLayout>

#include "bridge.h"

namespace {
const char *const MIME = "application/x-shellship-toolbar";
constexpr int PayloadRole = Qt::UserRole + 1;
constexpr int IdRole = Qt::UserRole + 2;

// A spacer or separator, drawn as the editor shows it.
QIcon spacerIcon(ToolItem::Kind kind) {
    QPixmap pm(48, 24);
    pm.fill(Qt::transparent);
    QPainter p(&pm);
    p.setRenderHint(QPainter::Antialiasing);
    QPen pen(QColor(128, 128, 128));
    if (kind == ToolItem::Separator) {
        p.setPen(pen);
        p.drawLine(24, 2, 24, 22);
    } else {
        pen.setStyle(Qt::DashLine);
        p.setPen(pen);
        const int w = kind == ToolItem::FlexSpace ? 44 : 20;
        p.drawRoundedRect(QRectF((48 - w) / 2.0, 4, w, 16), 3, 3);
        if (kind == ToolItem::FlexSpace) {
            p.drawText(QRectF(2, 4, 44, 16), Qt::AlignCenter, QStringLiteral("⟷"));
        }
    }
    return QIcon(pm);
}

QIcon itemIcon(const ToolItem &it) {
    switch (it.kind) {
    case ToolItem::Space:
    case ToolItem::FlexSpace:
    case ToolItem::Separator:
        return spacerIcon(it.kind);
    default:
        return QIcon::fromTheme(QString::fromLatin1(it.icon));
    }
}
} // namespace

const char *const ZONE_IDS[3] = {"start", "center", "end"};

QString ToolItem::text() const { return QCoreApplication::translate("Toolbar", label); }

QVector<ToolItem> toolItems() {
    static const QVector<ToolItem> own{
        {"sidebar", "Sidebar", "sidebar-expand-left", "Show sidebar (F9)", ToolItem::Action, "show-sidebar", false},
        {"back-forward", "Back/Forward", "go-previous", "Back and forward", ToolItem::BackForward, {}, false},
        {"up", "Enclosing Folder", "go-up", "Go to the enclosing folder (Alt+Up)", ToolItem::Action, "up", false},
        {"views", "View", "view-list-details", "List, icons or columns", ToolItem::Views, {}, false},
        {"search", "Search", "search", "Search or jump to (Ctrl+P)", ToolItem::Search, {}, false},
        {"favorites", "Favorites", "starred", "Favorites", ToolItem::Favorites, {}, true},
        {"connect", "Connect", "network-connect", "Connect to a server (Ctrl+K)", ToolItem::Action, "connect", true},
        {"terminal", "Terminal", "utilities-terminal", "Open a terminal here, already logged in (Ctrl+Alt+T)", ToolItem::Action, "terminal", true},
        {"edit", "Edit", "document-edit", "Edit in your editor; saves are uploaded automatically (F4)", ToolItem::Action, "edit", true},
        {"vscode", "VS Code", "code-context", "Open this folder in VS Code (Remote-SSH on servers)", ToolItem::Action, "vscode", true},
        {"sync", "Sync", "folder-sync", "Compare and sync the two panes (Ctrl+Shift+Y)", ToolItem::Action, "sync", true},
        {"copy", "Copy", "edit-copy", "Copy the selection to the other pane (F5)", ToolItem::Action, "copy", true},
        {"move", "Move", "edit-cut", "Move the selection to the other pane (F6)", ToolItem::Action, "move", true},
        {"new-folder", "New Folder", "folder-new", "New folder (F7)", ToolItem::Action, "new-folder", false},
        {"delete", "Delete", "edit-delete", "Delete the selection (F8)", ToolItem::Action, "delete", false},
        {"info", "Get Info", "document-properties", "Size, permissions and owner (Ctrl+I)", ToolItem::Action, "info", false},
        {"hidden", "Hidden Files", "view-hidden", "Show hidden files (Ctrl+H)", ToolItem::Action, "show-hidden", false},
        {"sync-browsing", "Sync Browsing", "view-split-left-right", "Sync Browsing: enter folders in both panes at once (Ctrl+Shift+B)", ToolItem::Action, "sync-browsing", false},
        {"mark-differences", "Differences", "vcs-diff", "Mark what differs between the panes (Ctrl+Shift+M)", ToolItem::Action, "mark-differences", false},
        {"swap-panes", "Swap Panes", "object-flip-horizontal", "Swap the panes (Ctrl+U)", ToolItem::Action, "swap-panes", false},
        {"filter", "Filter", "view-filter", "Show only names with a text (Ctrl+Shift+F)", ToolItem::Action, "filter", false},
        {"reload", "Reload", "view-refresh", "Reload (Ctrl+R)", ToolItem::Action, "reload", false},
        {"new-tab", "New Tab", "tab-new", "New tab (Ctrl+T)", ToolItem::Action, "new-tab", false},
        {"transfers", "Transfers", "folder-download", "Transfers (Ctrl+Shift+T)", ToolItem::Action, "show-transfers", false},
        {"keys", "SSH Keys", "dialog-password", "SSH keys and known hosts (Ctrl+Shift+K)", ToolItem::Action, "ssh-keys", false},
        {"preferences", "Settings", "configure", "Settings (Ctrl+,)", ToolItem::Action, "settings", false},
        {"space", "Space", "", "Fixed space", ToolItem::Space, {}, false},
        {"flex-space", "Flexible Space", "", "Space that takes up the free width", ToolItem::FlexSpace, {}, false},
        {"separator", "Separator", "", "Separator line", ToolItem::Separator, {}, false},
    };
    QVector<ToolItem> items = own;
    for (const QString &line : take(shellship_commands("commands")).split(QChar(0x1e), Qt::SkipEmptyParts)) {
        const QStringList f = line.split(QChar(0x1f));
        const QByteArray id = "command:" + f.value(0).toUtf8();
        const QString tip = f.value(3).isEmpty() ? f.value(2) : QStringLiteral("%1 (%2)").arg(f.value(2), f.value(3));
        items.append({id, f.value(1).toUtf8(), "system-run", tip.toUtf8(), ToolItem::Action, id, true});
    }
    return items;
}

std::optional<ToolItem> findToolItem(const QString &id) {
    const QByteArray wanted = id.toUtf8();
    for (const ToolItem &it : toolItems())
        if (it.id == wanted)
            return it;
    return std::nullopt;
}

ToolLayout ToolLayout::load() {
    const QStringList lines = take(shellship_toolbar()).split(QLatin1Char('\n'));
    ToolLayout l;
    for (int z = 0; z < 3; ++z)
        l.zones[z] = lines.value(z).split(QLatin1Char(';'), Qt::SkipEmptyParts);
    l.style = lines.value(3);
    l.position = lines.value(4);
    l.visible = lines.value(5) != QLatin1String("0");
    l.menuBar = lines.value(6) != QLatin1String("0");
    return l;
}

Qt::ToolButtonStyle toolButtonStyle(const ToolItem &item, const QString &style) {
    if (!item.hasLabel() || !shellship_toolbar_shows_label(item.id, item.actionLabel))
        return Qt::ToolButtonIconOnly;
    if (style == QLatin1String("text"))
        return Qt::ToolButtonTextOnly;
    if (style == QLatin1String("text-under-icons"))
        return Qt::ToolButtonTextUnderIcon;
    return Qt::ToolButtonTextBesideIcon;
}

// ---- drag and drop lists ------------------------------------------------------------------

ToolDropList::ToolDropList(const QString &zone, QWidget *parent) : QListWidget(parent), m_zone(zone) {
    setViewMode(QListView::IconMode);
    setMovement(QListView::Static);
    setResizeMode(QListView::Adjust);
    setDragDropMode(QAbstractItemView::DragDrop);
    setDefaultDropAction(Qt::MoveAction);
    setAcceptDrops(true);
    viewport()->setAcceptDrops(true);
    setSelectionMode(QAbstractItemView::SingleSelection);
    setIconSize(QSize(32, 22));
    setSpacing(2);
    setWordWrap(true);
    if (!zone.isEmpty()) {
        setFlow(QListView::LeftToRight);
        setWrapping(false);
        setFixedHeight(100);
        setGridSize(QSize(92, 76));
        setHorizontalScrollBarPolicy(Qt::ScrollBarAsNeeded);
        setContextMenuPolicy(Qt::CustomContextMenu);
    } else {
        setGridSize(QSize(104, 70));
        setWrapping(true);
    }
}

QStringList ToolDropList::mimeTypes() const { return {QString::fromLatin1(MIME)}; }

QMimeData *ToolDropList::mimeData(const QList<QListWidgetItem *> &items) const {
    auto *d = new QMimeData();
    if (!items.isEmpty())
        d->setData(QString::fromLatin1(MIME), items.first()->data(PayloadRole).toString().toUtf8());
    return d;
}

// Our own drag: the view must not remove the source item after a move (the
// lists are refilled from the settings instead).
void ToolDropList::startDrag(Qt::DropActions) {
    QListWidgetItem *it = currentItem();
    if (!it)
        return;
    auto *drag = new QDrag(this);
    drag->setMimeData(mimeData({it}));
    drag->setPixmap(it->icon().pixmap(iconSize()));
    drag->exec(Qt::MoveAction | Qt::CopyAction, Qt::MoveAction);
}

void ToolDropList::dragEnterEvent(QDragEnterEvent *e) {
    if (e->mimeData()->hasFormat(QString::fromLatin1(MIME)))
        e->acceptProposedAction();
    else
        e->ignore();
}

void ToolDropList::dragMoveEvent(QDragMoveEvent *e) {
    if (e->mimeData()->hasFormat(QString::fromLatin1(MIME)))
        e->acceptProposedAction();
    else
        e->ignore();
}

void ToolDropList::dropEvent(QDropEvent *e) {
    if (!e->mimeData()->hasFormat(QString::fromLatin1(MIME))) {
        e->ignore();
        return;
    }
    // Before the first item whose centre is right of (or below) the pointer.
    const QPoint pos = e->position().toPoint();
    int index = count();
    for (int i = 0; i < count(); ++i) {
        const QRect r = visualItemRect(item(i));
        if (pos.x() < r.center().x()) {
            index = i;
            break;
        }
    }
    const QString payload = QString::fromUtf8(e->mimeData()->data(QString::fromLatin1(MIME)));
    e->setDropAction(Qt::CopyAction);
    e->accept();
    // After the drag ends: the refill deletes the dragged item.
    QTimer::singleShot(0, this, [this, payload, index] { emit dropped(payload, index); });
}

// ---- Customize Toolbar ------------------------------------------------------------------------

ToolbarEditor::ToolbarEditor(QWidget *parent) : QDialog(parent) {
    setWindowTitle(tr("Customize Toolbar"));
    auto *layout = new QVBoxLayout(this);
    auto *intro = new QLabel(tr("Drag items into the toolbar, drag them to rearrange them, or drag them back down to remove them. "
                                "Double-click an item below to add it on the right. Right-click an item in the toolbar to show or hide its text. "
                                "Spaces, flexible spaces and separators can be added any number of times."),
                             this);
    intro->setWordWrap(true);
    layout->addWidget(intro);

    auto *row = new QHBoxLayout();
    const QString titles[3] = {tr("Left"), tr("Centre"), tr("Right")};
    for (int z = 0; z < 3; ++z) {
        auto *col = new QVBoxLayout();
        auto *title = new QLabel(QStringLiteral("<b>%1</b>").arg(titles[z]), this);
        title->setTextFormat(Qt::RichText);
        col->addWidget(title);
        m_zones[z] = new ToolDropList(QString::fromLatin1(ZONE_IDS[z]), this);
        col->addWidget(m_zones[z]);
        row->addLayout(col, z == 1 ? 1 : 2);
        connect(m_zones[z], &ToolDropList::dropped, this, [this, z](const QString &p, int i) { drop(p, QString::fromLatin1(ZONE_IDS[z]), i); });
        connect(m_zones[z], &QWidget::customContextMenuRequested, this, [this, z](const QPoint &pos) { itemMenu(m_zones[z], pos); });
    }
    layout->addLayout(row);
    auto *menuNote = new QLabel(tr("The ☰ menu stays at the far right while the menu bar is hidden."), this);
    menuNote->setEnabled(false);
    layout->addWidget(menuNote);

    auto *available = new QLabel(QStringLiteral("<b>%1</b>").arg(tr("Available Items")), this);
    available->setTextFormat(Qt::RichText);
    layout->addWidget(available);
    m_palette = new ToolDropList(QString(), this);
    m_palette->setMinimumHeight(240);
    layout->addWidget(m_palette, 1);
    connect(m_palette, &ToolDropList::dropped, this, [this](const QString &p, int) { drop(p, QString(), 0); });
    connect(m_palette, &QListWidget::itemActivated, this, [this](QListWidgetItem *it) {
        drop(it->data(PayloadRole).toString(), QStringLiteral("end"), 1 << 20);
    });

    auto *bottom = new QHBoxLayout();
    bottom->addWidget(new QLabel(tr("Text:"), this));
    m_style = new QComboBox(this);
    const QList<QPair<QString, QString>> styles{
        {QStringLiteral("action-labels"), tr("Icons, Labels on Actions")}, {QStringLiteral("icons-and-labels"), tr("Text Beside Icons")},
        {QStringLiteral("text-under-icons"), tr("Text Under Icons")},      {QStringLiteral("icons"), tr("Icons Only")},
        {QStringLiteral("text"), tr("Text Only")},
    };
    for (const auto &[id, label] : styles)
        m_style->addItem(label, id);
    bottom->addWidget(m_style);
    bottom->addSpacing(12);
    bottom->addWidget(new QLabel(tr("Position:"), this));
    m_position = new QComboBox(this);
    m_position->addItem(tr("Top"), QStringLiteral("top"));
    m_position->addItem(tr("Bottom"), QStringLiteral("bottom"));
    m_position->addItem(tr("Left"), QStringLiteral("left"));
    m_position->addItem(tr("Right"), QStringLiteral("right"));
    bottom->addWidget(m_position);
    bottom->addStretch(1);
    auto *reset = new QPushButton(tr("Restore Defaults"), this);
    bottom->addWidget(reset);
    layout->addLayout(bottom);
    auto *buttons = new QDialogButtonBox(QDialogButtonBox::Close, this);
    connect(buttons, &QDialogButtonBox::rejected, this, &QDialog::accept);
    layout->addWidget(buttons);

    connect(m_style, &QComboBox::activated, this, [this] {
        shellship_toolbar_set("style", m_style->currentData().toString().toUtf8().constData());
        emit changed();
    });
    connect(m_position, &QComboBox::activated, this, [this] {
        shellship_toolbar_set("position", m_position->currentData().toString().toUtf8().constData());
        emit changed();
    });
    connect(reset, &QPushButton::clicked, this, [this] {
        shellship_toolbar_reset();
        emit changed();
    });
    refill();
    resize(960, 560);
}

void ToolbarEditor::refill() {
    const ToolLayout l = ToolLayout::load();
    for (int z = 0; z < 3; ++z) {
        ToolDropList *list = m_zones[z];
        list->clear();
        for (int i = 0; i < l.zones[z].size(); ++i) {
            const std::optional<ToolItem> it = findToolItem(l.zones[z][i]);
            if (!it)
                continue;
            QString text = it->text();
            if (it->hasLabel())
                text += toolButtonStyle(*it, l.style) == Qt::ToolButtonIconOnly ? tr("\n(no text)") : QString();
            auto *w = new QListWidgetItem(itemIcon(*it), text, list);
            w->setToolTip(QString::fromUtf8(it->tooltip));
            w->setData(PayloadRole, QStringLiteral("tb:%1:%2").arg(QString::fromLatin1(ZONE_IDS[z])).arg(i));
            w->setData(IdRole, QString::fromLatin1(it->id));
        }
    }
    m_palette->clear();
    QStringList used;
    for (const QStringList &z : l.zones)
        used += z;
    for (const ToolItem &it : toolItems()) {
        auto *w = new QListWidgetItem(itemIcon(it), it.text(), m_palette);
        w->setToolTip(QString::fromUtf8(it.tooltip));
        w->setData(PayloadRole, QStringLiteral("add:") + QString::fromLatin1(it.id));
        const bool repeat = it.kind == ToolItem::Space || it.kind == ToolItem::FlexSpace || it.kind == ToolItem::Separator;
        if (!repeat && used.contains(QString::fromLatin1(it.id)))
            w->setForeground(palette().color(QPalette::Disabled, QPalette::Text));
    }
    m_style->setCurrentIndex(std::max(0, m_style->findData(l.style)));
    m_position->setCurrentIndex(std::max(0, m_position->findData(l.position)));
}

void ToolbarEditor::drop(const QString &payload, const QString &zone, int index) {
    if (shellship_toolbar_drop(payload.toUtf8().constData(), zone.toUtf8().constData(), quint32(index)))
        emit changed();
}

void ToolbarEditor::itemMenu(ToolDropList *list, const QPoint &pos) {
    QListWidgetItem *w = list->itemAt(pos);
    if (!w)
        return;
    const std::optional<ToolItem> it = findToolItem(w->data(IdRole).toString());
    if (!it)
        return;
    const QByteArray id(it->id);
    QMenu menu(this);
    if (it->hasLabel()) {
        const bool shown = shellship_toolbar_shows_label(it->id, it->actionLabel);
        menu.addAction(shown ? tr("Hide Text") : tr("Show Text"), this, [this, id, shown] {
            shellship_toolbar_set_label(id.constData(), shown ? 0 : 1);
            emit changed();
        });
        menu.addAction(tr("Text as Set for the Whole Toolbar"), this, [this, id] {
            shellship_toolbar_set_label(id.constData(), -1);
            emit changed();
        });
        menu.addSeparator();
    }
    const QString payload = w->data(PayloadRole).toString();
    menu.addAction(QIcon::fromTheme(QStringLiteral("list-remove")), tr("Remove from Toolbar"), this, [this, payload] { drop(payload, QString(), 0); });
    menu.exec(list->viewport()->mapToGlobal(pos));
}
