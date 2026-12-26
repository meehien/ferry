#include "rows.h"

#include <QAbstractItemView>
#include <QApplication>
#include <QItemSelectionModel>
#include <QPainter>

#include "look.h"

namespace {

// Those that show a list, to tell them what changes.
QMultiHash<quint64, RowsModel *> s_shown;
// More rows than a screen has. The older ones are asked for again.
constexpr int Seen = 1000;

void spots(QPainter *p, const QList<QColor> &colours, int x, int y, int size) {
    p->setRenderHint(QPainter::Antialiasing);
    p->setPen(Qt::NoPen);
    for (const QColor &c : colours) {
        p->setBrush(c);
        p->drawEllipse(x, y, size, size);
        x += size + 3;
    }
}

QIcon tagIcon(const QList<QColor> &tags) {
    if (tags.isEmpty())
        return {};
    QPixmap pm(int(tags.size()) * 13, 10);
    pm.fill(Qt::transparent);
    QPainter p(&pm);
    spots(&p, tags, 0, 0, 10);
    return QIcon(pm);
}

RowsModel::Row rowOf(const QModelIndex &index) {
    return static_cast<const RowsModel *>(index.model())->row(index.row());
}

} // namespace

RowsModel::RowsModel(Of of, QObject *parent) : QAbstractTableModel(parent), m_of(of) {}

RowsModel::~RowsModel() { s_shown.remove(m_list, this); }

RowsModel::Row RowsModel::of(const bridge::Entry &e) {
    Row r;
    for (const bridge::Text &c : e.cells)
        r.cells << c;
    // The names are the first column.
    const QString sign = e.sign;
    r.cells.resize(qMax(1, int(r.cells.size())));
    r.cells[0] = sign.isEmpty() ? QString(e.name) : e.name + QStringLiteral("  ") + sign;
    r.tip = e.tip;
    r.icon = e.header ? QIcon::fromTheme(e.open ? QStringLiteral("arrow-down") : QStringLiteral("arrow-right")) : look::named(e.icon);
    r.colour = look::colour(e.sign_colour);
    for (const bridge::Colour &c : e.tags)
        r.tags << look::colour(&c);
    r.mark = e.dim ? bridge::Mark::Dim : bridge::Mark::Usual;
    r.header = e.header;
    r.selected = e.selected;
    r.current = e.current;
    return r;
}

RowsModel::Row RowsModel::of(const bridge::Line &l) {
    Row r;
    for (const bridge::Text &c : l.cells)
        r.cells << c;
    r.detail = l.detail;
    r.tip = l.tip;
    r.icon = look::named(l.icon, look::colour(l.colour));
    r.mark = l.mark;
    r.check = l.check;
    r.header = l.header;
    r.selected = l.selected;
    r.current = l.current;
    return r;
}

void RowsModel::setList(quint64 list) {
    if (list == m_list)
        return;
    s_shown.remove(m_list, this);
    m_list = list;
    if (list)
        s_shown.insert(list, this);
    all();
}

void RowsModel::setFiles(const bridge::List<bridge::Entry> &files) {
    m_files.clear();
    for (const bridge::Entry &e : files)
        m_files << of(e);
    all();
}

void RowsModel::setNone(const QString &text) {
    if (std::exchange(m_none, text) != text)
        all();
}

bool RowsModel::hasIcon(int column) const {
    for (const Column &c : m_columns)
        if (c.icon)
            return m_columns[column].icon;
    return column == 0;
}

bool RowsModel::setColumns(const bridge::List<bridge::Column> &columns) {
    QList<Column> now;
    for (const bridge::Column &c : columns)
        now.append({c.id, c.title, c.right, c.mono, c.tags, c.icon});
    if (now == m_columns)
        return false;
    const int before = columnCount(), after = qMax(1, int(now.size()));
    if (after > before)
        beginInsertColumns({}, before, after - 1);
    else if (after < before)
        beginRemoveColumns({}, after, before - 1);
    m_columns = now;
    if (after > before)
        endInsertColumns();
    else if (after < before)
        endRemoveColumns();
    emit headerDataChanged(Qt::Horizontal, 0, after - 1);
    all();
    return true;
}

void RowsModel::resize(int count) {
    const int before = m_count;
    if (count > before) {
        beginInsertRows({}, before, count - 1);
        m_count = count;
        endInsertRows();
    } else if (count < before) {
        beginRemoveRows({}, count, before - 1);
        m_count = count;
        endRemoveRows();
    }
}

// The views keep their place: nothing in them belongs to a row.
void RowsModel::all() {
    m_seen.clear();
    const int count = size();
    m_isNone = !count && !m_none.isEmpty();
    resize(m_isNone ? 1 : count);
    if (m_count)
        emit dataChanged(index(0, 0), index(m_count - 1, columnCount() - 1));
}

void RowsModel::changed(quint64 list, bridge::RowsChange how, int at, int removed, int added) {
    for (RowsModel *m : s_shown.values(list)) {
        if (m->m_isNone || (!m->m_none.isEmpty() && !m->size())) {
            m->all();
            continue;
        }
        switch (how) {
        case bridge::RowsChange::All:
            m->all();
            break;
        case bridge::RowsChange::Some:
            m->m_seen.clear();
            if (removed) {
                m->beginRemoveRows({}, at, at + removed - 1);
                m->m_count -= removed;
                m->endRemoveRows();
            }
            if (added) {
                m->beginInsertRows({}, at, at + added - 1);
                m->m_count += added;
                m->endInsertRows();
            }
            break;
        case bridge::RowsChange::One:
            m->m_seen.remove(at);
            emit m->dataChanged(m->index(at, 0), m->index(at, m->columnCount() - 1));
            break;
        }
    }
}

RowsModel::Row RowsModel::row(int n) const {
    if (m_isNone) {
        Row r;
        r.cells << m_none;
        return r;
    }
    if (!m_list)
        return m_files.value(n);
    if (const auto known = m_seen.constFind(n); known != m_seen.constEnd())
        return *known;
    Row r;
    switch (m_of) {
    case Of::Files:
        bridge::list_entry(m_list, n, &r, [](void *to, const bridge::Entry *e) { *static_cast<Row *>(to) = of(*e); });
        break;
    case Of::Lines:
        bridge::list_line(m_list, n, &r, [](void *to, const bridge::Line *l) { *static_cast<Row *>(to) = of(*l); });
        break;
    }
    if (m_seen.size() >= Seen)
        m_seen.clear();
    m_seen.insert(n, r);
    return r;
}

QVariant RowsModel::data(const QModelIndex &index, int role) const {
    if (!index.isValid() || index.row() >= m_count)
        return {};
    const Row r = row(index.row());
    const int column = index.column();
    const Column c = m_columns.value(column);
    switch (role) {
    case Qt::DisplayRole:
        if (c.tags)
            return {};
        // The rest of a line stands after its text, or below it where there is more in the line.
        if (column == 0 && !r.detail.isEmpty())
            return QString(r.cells.value(0) + (m_columns.size() > 1 ? QStringLiteral("\n") : QStringLiteral("  —  ")) + r.detail);
        return r.cells.value(column);
    case Qt::DecorationRole:
        return c.tags ? tagIcon(r.tags) : hasIcon(column) ? r.icon : QIcon();
    case Qt::CheckStateRole:
        if (column != 0 || r.check == bridge::Check::None)
            return {};
        return r.check == bridge::Check::On ? Qt::Checked : Qt::Unchecked;
    case Qt::TextAlignmentRole:
        return QVariant((c.right ? Qt::AlignRight : Qt::AlignLeft) | Qt::AlignVCenter);
    case Qt::ToolTipRole:
        return column == 0 && !r.tip.isEmpty() ? r.tip : c.tags || m_of == Of::Files ? QVariant() : QVariant(r.cells.value(column));
    case Qt::ForegroundRole:
        if (r.mark == bridge::Mark::Problem)
            return QColor(0xda, 0x44, 0x53);
        if (r.mark == bridge::Mark::Dim)
            return QApplication::palette().color(QPalette::PlaceholderText);
        return column == 0 && m_of == Of::Files && r.colour.isValid() ? QVariant(r.colour) : QVariant();
    case Qt::BackgroundRole:
        return r.header && m_of == Of::Files ? QVariant(QApplication::palette().color(QPalette::Window)) : QVariant();
    case Qt::FontRole:
        if (r.header) {
            QFont f = QApplication::font();
            f.setBold(true);
            return f;
        }
        if (c.mono) {
            QFont f(QStringLiteral("monospace"));
            f.setStyleHint(QFont::Monospace);
            return f;
        }
        return {};
    }
    return {};
}

QVariant RowsModel::headerData(int section, Qt::Orientation orientation, int role) const {
    if (orientation != Qt::Horizontal)
        return {};
    const Column c = m_columns.value(section);
    return role == Qt::DisplayRole ? QVariant(c.title) : QVariant();
}

Qt::ItemFlags RowsModel::flags(const QModelIndex &index) const {
    if (!index.isValid() || m_isNone)
        return Qt::NoItemFlags;
    return Qt::ItemIsEnabled | Qt::ItemIsSelectable | Qt::ItemIsUserCheckable | Qt::ItemNeverHasChildren;
}

// ---- drawing ------------------------------------------------------------------------------

class Unselected : public QItemSelectionModel {
public:
    using QItemSelectionModel::QItemSelectionModel;
    void select(const QItemSelection &, QItemSelectionModel::SelectionFlags) override {}
};

void RowDelegate::selects(QAbstractItemView *view) {
    QItemSelectionModel *own = view->selectionModel();
    view->setSelectionModel(new Unselected(view->model(), view));
    delete own;
}

void RowDelegate::initStyleOption(QStyleOptionViewItem *option, const QModelIndex &index) const {
    QStyledItemDelegate::initStyleOption(option, index);
    const RowsModel::Row r = rowOf(index);
    option->state.setFlag(QStyle::State_Selected, r.selected);
    if (option->decorationPosition == QStyleOptionViewItem::Top)
        option->displayAlignment = Qt::AlignCenter;
    option->state.setFlag(QStyle::State_HasFocus, r.current && option->widget && option->widget->hasFocus());
}

void RowDelegate::paint(QPainter *painter, const QStyleOptionViewItem &option, const QModelIndex &index) const {
    QStyledItemDelegate::paint(painter, option, index);
    const RowsModel::Row r = rowOf(index);
    if (index.column() != 0 || r.tags.isEmpty())
        return;
    painter->save();
    spots(painter, r.tags, option.rect.right() - 6 - int(r.tags.size()) * 11, option.rect.center().y() - 4, 8);
    painter->restore();
}

QSize RowDelegate::sizeHint(const QStyleOptionViewItem &option, const QModelIndex &index) const {
    const QSize s = QStyledItemDelegate::sizeHint(option, index);
    return m_height ? QSize(s.width(), m_height) : s;
}
