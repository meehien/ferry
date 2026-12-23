#include "toolbar.h"

#include <QBoxLayout>
#include <QCoreApplication>
#include <QDrag>
#include <QDragEnterEvent>
#include <QGridLayout>
#include <QEvent>
#include <QHash>
#include <QLabel>
#include <QLayout>
#include <QMenu>
#include <QMimeData>
#include <QPainter>
#include <QPushButton>
#include <QTimer>

#include <utility>

#include "bridge.h"
#include "hub.h"
#include "layout.h"
#include "look.h"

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
        return look::tool(it.icon);
    }
}
} // namespace

const char *const ZONE_IDS[3] = {"start", "center", "end"};

QString ToolItem::text() const { return QCoreApplication::translate("Toolbar", label); }

QVector<ToolItem> toolItems() {
    static const QHash<QString, ToolItem::Kind> kinds{
        {QStringLiteral("action"), ToolItem::Action},       {QStringLiteral("back-forward"), ToolItem::BackForward}, {QStringLiteral("views"), ToolItem::Views},
        {QStringLiteral("favorites"), ToolItem::Favorites}, {QStringLiteral("search"), ToolItem::Search},            {QStringLiteral("space"), ToolItem::Space},
        {QStringLiteral("flexible"), ToolItem::FlexSpace},  {QStringLiteral("separator"), ToolItem::Separator},     {QStringLiteral("connections"), ToolItem::Connections},
    };
    QVector<ToolItem> items;
    for (const QString &line : take(shellship_toolbar_items()).split(QChar(0x1e), Qt::SkipEmptyParts)) {
        const QStringList f = line.split(QChar(0x1f));
        items.append({f.value(0).toUtf8(), f.value(1).toUtf8(), f.value(2).toUtf8(), f.value(3).toUtf8(), kinds.value(f.value(4)), f.value(5).toUtf8(), f.value(6) == QLatin1String("1")});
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
    l.blend = lines.value(7) != QLatin1String("0");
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

// ---- the end of a toolbar -------------------------------------------------------------------

BarEnd *BarEnd::of(QToolBar *bar) {
    auto *end = bar->findChild<BarEnd *>(Qt::FindDirectChildrenOnly);
    return end ? end : new BarEnd(bar);
}

BarEnd::BarEnd(QToolBar *bar) : QWidget(bar), m_bar(bar) {
    m_row = new QBoxLayout(QBoxLayout::LeftToRight, this);
    m_row->setContentsMargins(0, 0, 0, 0);
    m_row->setSpacing(0);
    bar->installEventFilter(this);
    show();
}

void BarEnd::add(QWidget *w, bool first) {
    m_row->insertWidget(first ? 0 : -1, w, 0, Qt::AlignCenter);
    w->show();
    place();
}

// The toolbar's margin keeps the room for it.
void BarEnd::place() {
    const bool flat = m_bar->orientation() == Qt::Horizontal;
    m_row->setDirection(flat ? QBoxLayout::LeftToRight : QBoxLayout::TopToBottom);
    const QSize s = m_row->sizeHint();
    const QMargins in = m_bar->layout()->contentsMargins();
    m_bar->setContentsMargins(0, 0, flat ? s.width() : 0, flat ? 0 : s.height());
    m_bar->setMinimumSize(flat ? 0 : s.width() + in.left() + in.right(), flat ? s.height() + in.top() + in.bottom() : 0);
    // An open overflow makes the toolbar higher.
    const QSize one = m_bar->sizeHint().expandedTo(m_bar->minimumSize());
    setGeometry(flat ? QRect(m_bar->width() - in.right() - s.width(), 0, s.width(), qMin(m_bar->height(), one.height()))
                     : QRect(0, m_bar->height() - in.bottom() - s.height(), qMin(m_bar->width(), one.width()), s.height()));
    raise();
}

bool BarEnd::event(QEvent *e) {
    const bool done = QWidget::event(e);
    if (e->type() == QEvent::LayoutRequest)
        place();
    return done;
}

bool BarEnd::eventFilter(QObject *, QEvent *e) {
    if (e->type() == QEvent::Resize || e->type() == QEvent::StyleChange)
        place();
    return false;
}

// ---- drag and drop lists ------------------------------------------------------------------

ToolDropList::ToolDropList(const QString &zone, QWidget *parent) : QListWidget(parent), m_zone(zone) {
    // Rows that wrap, as text is read.
    setViewMode(QListView::ListMode);
    setFlow(QListView::LeftToRight);
    setWrapping(true);
    setMovement(QListView::Static);
    setResizeMode(QListView::Adjust);
    setDragDropMode(QAbstractItemView::DragDrop);
    setDefaultDropAction(Qt::MoveAction);
    setAcceptDrops(true);
    viewport()->setAcceptDrops(true);
    setSelectionMode(QAbstractItemView::SingleSelection);
    setIconSize(QSize(ui::icon() * 3 / 2, ui::icon()));
    setSpacing(ui::unit() / 3);
    setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    setVerticalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    if (!zone.isEmpty())
        setContextMenuPolicy(Qt::CustomContextMenu);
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
    if (!e->mimeData()->hasFormat(QString::fromLatin1(MIME))) {
        e->ignore();
        return;
    }
    e->acceptProposedAction();
    if (!m_zone.isEmpty())
        mark(indexAtPointer(e->position().toPoint()));
}

void ToolDropList::dragLeaveEvent(QDragLeaveEvent *) { mark(-1); }

void ToolDropList::dropEvent(QDropEvent *e) {
    mark(-1);
    if (!e->mimeData()->hasFormat(QString::fromLatin1(MIME))) {
        e->ignore();
        return;
    }
    const int index = indexAtPointer(e->position().toPoint());
    const QString payload = QString::fromUtf8(e->mimeData()->data(QString::fromLatin1(MIME)));
    e->setDropAction(Qt::CopyAction);
    e->accept();
    // After the drag ends: the refill deletes the dragged item.
    QTimer::singleShot(0, this, [this, payload, index] { emit dropped(payload, index); });
}

int ToolDropList::indexAtPointer(const QPoint &pos) const {
    for (int i = 0; i < count(); ++i) {
        const QRect r = visualItemRect(item(i));
        if (pos.y() < r.top() || (pos.y() <= r.bottom() && pos.x() < r.center().x()))
            return i;
    }
    return count();
}

void ToolDropList::mark(int index) {
    if (std::exchange(m_mark, index) != index)
        viewport()->update();
}

void ToolDropList::paintEvent(QPaintEvent *e) {
    QListWidget::paintEvent(e);
    if (m_mark < 0)
        return;
    const QListWidgetItem *before = item(m_mark - 1), *after = item(m_mark);
    const QRect near = after ? visualItemRect(after) : before ? visualItemRect(before) : QRect(QPoint(0, 0), gridSize());
    const int x = after || !before ? near.left() : near.right();
    QPainter(viewport()).fillRect(QRect(qBound(0, x - 1, viewport()->width() - 3), near.top(), 3, near.height()), palette().color(QPalette::Highlight));
}

void ToolDropList::resizeEvent(QResizeEvent *e) {
    QListWidget::resizeEvent(e);
    fit();
}

// All items show.
void ToolDropList::fit() {
    const int columns = qMax(1, viewport()->width() / ui::chars(24));
    setGridSize(QSize(viewport()->width() / columns - spacing(), ui::icon() + ui::unit()));
    setFixedHeight(qMax(1, (count() + columns - 1) / columns) * gridSize().height() + 2 * frameWidth() + ui::unit());
}

// ---- the items in the Settings ----------------------------------------------------------------

ToolbarItems::ToolbarItems(QWidget *parent) : QWidget(parent) {
    auto *grid = new QGridLayout(this);
    grid->setContentsMargins(0, 0, 0, 0);
    grid->setColumnStretch(1, 1);
    const QString titles[3] = {tr("Left"), tr("Center"), tr("Right")};
    for (int z = 0; z < 3; ++z) {
        const QString zone = QString::fromLatin1(ZONE_IDS[z]);
        m_zones[z] = new ToolDropList(zone, this);
        grid->addWidget(new QLabel(titles[z], this), z, 0);
        grid->addWidget(m_zones[z], z, 1);
        connect(m_zones[z], &ToolDropList::dropped, this, [this, zone](const QString &p, int i) { drop(p, zone, i); });
        connect(m_zones[z], &QWidget::customContextMenuRequested, this, [this, z](const QPoint &pos) { itemMenu(m_zones[z], pos); });
    }
    auto *available = new QHBoxLayout();
    available->addWidget(ui::heading(tr("Available Items"), this));
    available->addWidget(ui::hint(tr("Drag items to the toolbar and back. Right-click one there to show or hide its text"), this), 0, Qt::AlignBottom);
    available->addStretch(1);
    auto *reset = ui::button("edit-undo", tr("Restore Defaults"), this);
    available->addWidget(reset, 0, Qt::AlignBottom);
    grid->addLayout(available, 3, 0, 1, 2);
    m_palette = new ToolDropList(QString(), this);
    grid->addWidget(m_palette, 4, 0, 1, 2);
    connect(m_palette, &ToolDropList::dropped, this, [this](const QString &p, int) { drop(p, QString(), 0); });
    connect(m_palette, &QListWidget::itemActivated, this, [this](QListWidgetItem *it) {
        drop(it->data(PayloadRole).toString(), QStringLiteral("end"), 1 << 20);
    });
    connect(reset, &QPushButton::clicked, this, [] { shellship_toolbar_reset(); });
    // Later: an item of a list can be the one that changed them.
    connect(Hub::instance(), &Hub::settingsChanged, this, [this](const QString &kind) {
        if (kind == QLatin1String("Toolbar") || kind == QLatin1String("Commands"))
            refill();
    }, Qt::QueuedConnection);
    refill();
}

void ToolbarItems::refill() {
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
                text += toolButtonStyle(*it, l.style) == Qt::ToolButtonIconOnly ? tr(" (no text)") : QString();
            auto *w = new QListWidgetItem(itemIcon(*it), text, list);
            w->setToolTip(QString::fromUtf8(it->tooltip));
            w->setData(PayloadRole, QStringLiteral("tb:%1:%2").arg(QString::fromLatin1(ZONE_IDS[z])).arg(i));
            w->setData(IdRole, QString::fromLatin1(it->id));
        }
        list->fit();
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
    m_palette->fit();
}

void ToolbarItems::drop(const QString &payload, const QString &zone, int index) {
    shellship_toolbar_drop(payload.toUtf8().constData(), zone.toUtf8().constData(), quint32(index));
}

void ToolbarItems::itemMenu(ToolDropList *list, const QPoint &pos) {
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
        menu.addAction(shown ? tr("Hide Text") : tr("Show Text"), this, [id, shown] { shellship_toolbar_set_label(id.constData(), shown ? 0 : 1); });
        menu.addAction(tr("Text as Set for the Whole Toolbar"), this, [id] { shellship_toolbar_set_label(id.constData(), -1); });
        menu.addSeparator();
    }
    const QString payload = w->data(PayloadRole).toString();
    menu.addAction(QIcon::fromTheme(QStringLiteral("list-remove")), tr("Remove from Toolbar"), this, [this, payload] { drop(payload, QString(), 0); });
    menu.exec(list->viewport()->mapToGlobal(pos));
}
