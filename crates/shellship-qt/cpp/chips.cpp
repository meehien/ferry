#include "chips.h"

#include <QDrag>
#include <QDragEnterEvent>
#include <QMimeData>
#include <QPainter>

#include <utility>

#include "layout.h"
#include "look.h"
#include "window.h"

namespace {

// A space or a line has no icon: it is drawn as it looks on the toolbar.
QIcon iconOf(const QString &name) {
    const bool line = name == QLatin1String("separator"), wide = name == QLatin1String("flex-space");
    if (!line && !wide && name != QLatin1String("space"))
        return look::tool(name);
    QPixmap pm(48, 24);
    pm.fill(Qt::transparent);
    QPainter p(&pm);
    p.setRenderHint(QPainter::Antialiasing);
    QPen pen(QColor(128, 128, 128));
    if (line) {
        p.setPen(pen);
        p.drawLine(24, 2, 24, 22);
        return QIcon(pm);
    }
    pen.setStyle(Qt::DashLine);
    p.setPen(pen);
    const int w = wide ? 44 : 20;
    p.drawRoundedRect(QRectF((48 - w) / 2.0, 4, w, 16), 3, 3);
    if (wide)
        p.drawText(QRectF(2, 4, 44, 16), Qt::AlignCenter, QStringLiteral("⟷"));
    return QIcon(pm);
}

} // namespace

Chips::Chips(QByteArray row, const QByteArray &among, bool ordered, QWidget *parent)
    : QListWidget(parent), m_row(std::move(row)), m_mime(QStringLiteral("application/x-shellship-") + QString::fromUtf8(among)), m_ordered(ordered) {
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
    setContextMenuPolicy(Qt::CustomContextMenu);
    connect(this, &QWidget::customContextMenuRequested, this, [this](const QPoint &pos) {
        if (const QModelIndex i = indexAt(pos); i.isValid())
            bridge::user_row_button(id(i.row()), QByteArrayLiteral("more"), MainWindow::at(viewport(), pos));
    });
    connect(this, &QListWidget::itemActivated, this, [this](QListWidgetItem *i) { bridge::user_row_button(id(indexFromItem(i).row()), QByteArrayLiteral("open"), {}); });
}

void Chips::show(const bridge::List<bridge::Line> &lines) {
    while (count() > int(lines.size))
        delete takeItem(count() - 1);
    int n = 0;
    for (const bridge::Line &l : lines) {
        QListWidgetItem *i = item(n++);
        if (!i)
            i = new QListWidgetItem(this);
        i->setText(l.cells.begin()[0]);
        i->setIcon(iconOf(l.icon));
        i->setToolTip(l.tip);
        i->setData(Qt::ForegroundRole, l.mark == bridge::Mark::Dim ? QVariant(palette().color(QPalette::Disabled, QPalette::Text)) : QVariant());
    }
    fit();
}

void Chips::fit() {
    const int columns = qMax(1, viewport()->width() / ui::chars(24));
    setGridSize(QSize(viewport()->width() / columns - spacing(), ui::icon() + ui::unit()));
    setFixedHeight(qMax(1, (count() + columns - 1) / columns) * gridSize().height() + 2 * frameWidth() + ui::unit());
}

void Chips::resizeEvent(QResizeEvent *e) {
    QListWidget::resizeEvent(e);
    fit();
}

// ---- dragged to another place -------------------------------------------------------------

QStringList Chips::mimeTypes() const { return {m_mime}; }

QMimeData *Chips::mimeData(const QList<QListWidgetItem *> &items) const {
    auto *d = new QMimeData();
    if (!items.isEmpty())
        d->setData(m_mime, id(indexFromItem(items.first()).row()));
    return d;
}

// Our own: the view would remove the item after a move, but the lists are filled again by shellship-ui.
void Chips::startDrag(Qt::DropActions) {
    QListWidgetItem *i = currentItem();
    if (!i)
        return;
    auto *drag = new QDrag(this);
    drag->setMimeData(mimeData({i}));
    drag->setPixmap(i->icon().pixmap(iconSize()));
    drag->exec(Qt::MoveAction | Qt::CopyAction, Qt::MoveAction);
    // Its place can be another item's now.
    setCurrentItem(nullptr);
    clearSelection();
}

void Chips::dragEnterEvent(QDragEnterEvent *e) { e->setAccepted(e->mimeData()->hasFormat(m_mime)); }

void Chips::dragMoveEvent(QDragMoveEvent *e) {
    e->setAccepted(e->mimeData()->hasFormat(m_mime));
    if (e->isAccepted() && m_ordered)
        mark(indexAtPointer(e->position().toPoint()));
}

void Chips::dragLeaveEvent(QDragLeaveEvent *) { mark(-1); }

void Chips::dropEvent(QDropEvent *e) {
    mark(-1);
    if (!e->mimeData()->hasFormat(m_mime))
        return e->ignore();
    const QByteArray to = id(indexAtPointer(e->position().toPoint())), from = e->mimeData()->data(m_mime);
    e->setDropAction(Qt::CopyAction);
    e->accept();
    // After the drag has ended: it still has the item.
    QMetaObject::invokeMethod(this, [from, to] { bridge::user_row_moved(from, to, false); }, Qt::QueuedConnection);
}

int Chips::indexAtPointer(const QPoint &pos) const {
    for (int i = 0; i < count(); ++i) {
        const QRect r = visualItemRect(item(i));
        if (pos.y() < r.top() || (pos.y() <= r.bottom() && pos.x() < r.center().x()))
            return i;
    }
    return count();
}

void Chips::mark(int index) {
    if (std::exchange(m_mark, index) != index)
        viewport()->update();
}

void Chips::paintEvent(QPaintEvent *e) {
    QListWidget::paintEvent(e);
    if (m_mark < 0)
        return;
    const QListWidgetItem *before = item(m_mark - 1), *after = item(m_mark);
    const QRect near = after ? visualItemRect(after) : before ? visualItemRect(before) : QRect(QPoint(0, 0), gridSize());
    const int x = after || !before ? near.left() : near.right();
    QPainter(viewport()).fillRect(QRect(qBound(0, x - 1, viewport()->width() - 3), near.top(), 3, near.height()), palette().color(QPalette::Highlight));
}
