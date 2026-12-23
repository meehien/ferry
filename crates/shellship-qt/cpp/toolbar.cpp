#include "toolbar.h"

#include <QComboBox>
#include <QCoreApplication>
#include <QDialogButtonBox>
#include <QDrag>
#include <QDragEnterEvent>
#include <QHBoxLayout>
#include <QHash>
#include <QLabel>
#include <QMenu>
#include <QMimeData>
#include <QPainter>
#include <QPushButton>
#include <QTimer>
#include <QVBoxLayout>

#include "bridge.h"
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
        {QStringLiteral("flexible"), ToolItem::FlexSpace},  {QStringLiteral("separator"), ToolItem::Separator},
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
    setIconSize(QSize(ui::icon() * 3 / 2, ui::icon()));
    setSpacing(ui::unit() / 3);
    setWordWrap(true);
    if (!zone.isEmpty()) {
        setFlow(QListView::LeftToRight);
        setWrapping(false);
        setFixedHeight(3 * ui::icon() + 5 * ui::unit());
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
    auto *row = new QHBoxLayout();
    const QString titles[3] = {tr("Left"), tr("Center"), tr("Right")};
    for (int z = 0; z < 3; ++z) {
        auto *col = new QVBoxLayout();
        col->addWidget(ui::heading(titles[z], this));
        m_zones[z] = new ToolDropList(QString::fromLatin1(ZONE_IDS[z]), this);
        col->addWidget(m_zones[z]);
        row->addLayout(col, z == 1 ? 1 : 2);
        connect(m_zones[z], &ToolDropList::dropped, this, [this, z](const QString &p, int i) { drop(p, QString::fromLatin1(ZONE_IDS[z]), i); });
        connect(m_zones[z], &QWidget::customContextMenuRequested, this, [this, z](const QPoint &pos) { itemMenu(m_zones[z], pos); });
    }
    layout->addLayout(row);
    auto *available = new QHBoxLayout();
    available->addWidget(ui::heading(tr("Available Items"), this));
    available->addWidget(ui::hint(tr("Drag items to the toolbar and back. Right-click one there to show or hide its text"), this), 0, Qt::AlignBottom);
    available->addStretch(1);
    layout->addLayout(available);
    m_palette = new ToolDropList(QString(), this);
    m_palette->setMinimumHeight(4 * (ui::icon() + 4 * ui::unit()));
    layout->addWidget(m_palette, 1);
    connect(m_palette, &ToolDropList::dropped, this, [this](const QString &p, int) { drop(p, QString(), 0); });
    connect(m_palette, &QListWidget::itemActivated, this, [this](QListWidgetItem *it) {
        drop(it->data(PayloadRole).toString(), QStringLiteral("end"), 1 << 20);
    });

    auto *bottom = new QHBoxLayout();
    bottom->addWidget(new QLabel(tr("Show:"), this));
    m_style = new QComboBox(this);
    for (const QString &line : take(shellship_toolbar_styles()).split(QLatin1Char('\n')))
        m_style->addItem(line.section(QLatin1Char('\t'), 1), line.section(QLatin1Char('\t'), 0, 0));
    bottom->addWidget(m_style);
    bottom->addSpacing(2 * ui::unit());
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
    layout->addWidget(ui::closing(this));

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
    ui::size(this, "toolbar");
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
