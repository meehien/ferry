#include "toolwindow.h"

#include <QAbstractTableModel>
#include <QApplication>
#include <QGridLayout>
#include <QHBoxLayout>
#include <QHeaderView>
#include <QInputDialog>
#include <QKeyEvent>
#include <QLabel>
#include <QMenu>
#include <QPushButton>
#include <QStyledItemDelegate>
#include <QTreeView>
#include <QVBoxLayout>

#include "bridge.h"
#include "dialogs.h"
#include "hub.h"
#include "layout.h"
#include "optionrow.h"
#include "style.h"

namespace {
constexpr QChar RowEnd(0x1e);
constexpr QChar FieldEnd(0x1f);
} // namespace

// The lines stay in Rust; only those that are visible are asked for.
class LineModel : public QAbstractTableModel {
public:
    LineModel(const QStringList &heads, QObject *parent) : QAbstractTableModel(parent), m_heads(heads) {}

    int rowCount(const QModelIndex &parent = {}) const override { return parent.isValid() ? 0 : m_count; }
    int columnCount(const QModelIndex &parent = {}) const override { return parent.isValid() ? 0 : m_heads.size(); }

    QVariant headerData(int section, Qt::Orientation o, int role) const override {
        return o == Qt::Horizontal && role == Qt::DisplayRole ? QVariant(m_heads.value(section)) : QVariant();
    }

    QVariant data(const QModelIndex &i, int role) const override {
        if (role != Qt::DisplayRole && role != Qt::ToolTipRole && role != Qt::ForegroundRole && role != Qt::CheckStateRole)
            return {};
        if (m_at != i.row()) {
            m_at = i.row();
            m_line = take(shellship_tool_line(m_at)).split(FieldEnd);
        }
        const QString marks = m_line.value(0);
        if (role == Qt::CheckStateRole) {
            const QChar box = marks.size() > 1 ? marks[1] : QLatin1Char(' ');
            return i.column() > 0 || box == QLatin1Char(' ') ? QVariant() : QVariant(box == QLatin1Char('1') ? Qt::Checked : Qt::Unchecked);
        }
        if (role == Qt::ForegroundRole) {
            if (marks.startsWith(QLatin1Char('2')))
                return QColor(0xda, 0x44, 0x53);
            return marks.startsWith(QLatin1Char('1')) ? QVariant(QGuiApplication::palette().color(QPalette::PlaceholderText)) : QVariant();
        }
        const QString text = m_line.value(i.column() + 2);
        return role == Qt::ToolTipRole && !m_line.value(1).isEmpty() ? m_line.value(1) : text;
    }

    Qt::ItemFlags flags(const QModelIndex &i) const override {
        const Qt::ItemFlags f = QAbstractTableModel::flags(i);
        return i.column() == 0 && data(i, Qt::CheckStateRole).isValid() ? f | Qt::ItemIsUserCheckable : f;
    }

    bool setData(const QModelIndex &i, const QVariant &, int role) override {
        if (role != Qt::CheckStateRole)
            return false;
        const quint32 line = i.row();
        shellship_tool_act("check", &line, 1);
        return true;
    }

    void refresh() {
        m_at = -1;
        const int now = shellship_tool_count();
        if (now > m_count) {
            beginInsertRows({}, m_count, now - 1);
            m_count = now;
            endInsertRows();
        } else if (now < m_count) {
            beginRemoveRows({}, now, m_count - 1);
            m_count = now;
            endRemoveRows();
        }
        if (m_count)
            emit dataChanged(index(0, 0), index(m_count - 1, m_heads.size() - 1));
    }

private:
    QStringList m_heads;
    int m_count = 0;
    mutable int m_at = -1;
    mutable QStringList m_line;
};

// Rows as high as those of a pane, where the icon sets the height.
class LineDelegate : public QStyledItemDelegate {
public:
    using QStyledItemDelegate::QStyledItemDelegate;

    QSize sizeHint(const QStyleOptionViewItem &option, const QModelIndex &index) const override {
        QStyleOptionViewItem o = option;
        initStyleOption(&o, index);
        o.features |= QStyleOptionViewItem::HasDecoration;
        const QStyle *style = o.widget ? o.widget->style() : QApplication::style();
        return style->sizeFromContents(QStyle::CT_ItemViewItem, &o, QSize(), o.widget);
    }
};

ToolWindow::ToolWindow(QWidget *parent) : QDialog(parent) {
    setAttribute(Qt::WA_DeleteOnClose);
    setWindowTitle(take(shellship_tool_title()));
    auto *l = new QVBoxLayout(this);
    const QString heads = take(shellship_tool_columns());

    auto *form = new QWidget(this);
    auto *grid = new QGridLayout(form);
    grid->setHorizontalSpacing(4 * ui::unit());
    const int columns = shellship_tool_halves() ? 2 : 1;
    for (int c = 0; c < columns; ++c)
        grid->setColumnStretch(c, 1);
    int count = 0;
    QWidget *first = nullptr;
    const QStringList options = take(shellship_tool_rows()).split(RowEnd, Qt::SkipEmptyParts);
    for (const QString &line : options) {
        auto *row = new OptionRow(line.split(FieldEnd), OptionRow::Tool, form);
        if (!first && row->control() && row->control()->focusPolicy() != Qt::NoFocus)
            first = row->control();
        connect(row, &OptionRow::edited, this, [this] {
            // One option can change another one.
            reloadOptions();
            refresh();
        });
        grid->addWidget(row, count / columns, count % columns, Qt::AlignTop);
        ++count;
    }
    if (options.isEmpty())
        delete form;
    else
        l->addWidget(ui::scrolled(form, this));
    if (!heads.isEmpty()) {
        m_lines = new LineModel(heads.split(FieldEnd), this);
        auto *view = new QTreeView(this);
        view->setModel(m_lines);
        view->setRootIsDecorated(false);
        view->setUniformRowHeights(true);
        const int icon = rowIconSize(take(shellship_setting("density")));
        view->setIconSize(QSize(icon, icon));
        view->setItemDelegate(new LineDelegate(view));
        view->setItemsExpandable(false);
        view->setAllColumnsShowFocus(true);
        view->setAlternatingRowColors(shellship_setting_bool("zebra"));
        view->setTextElideMode(Qt::ElideMiddle);
        view->header()->setSectionResizeMode(QHeaderView::Stretch);
        connect(view, &QTreeView::activated, this, [](const QModelIndex &i) { shellship_tool_open(i.row()); });
        view->setSelectionMode(QAbstractItemView::ExtendedSelection);
        view->setContextMenuPolicy(Qt::CustomContextMenu);
        m_view = view;
        connect(view, &QTreeView::customContextMenuRequested, this, &ToolWindow::menu);
        view->installEventFilter(this);
        l->addWidget(view, 1);
    }
    m_status = ui::note(QString(), this);
    l->addWidget(m_status);
    auto *buttons = ui::closing(this);
    QList<QPushButton *> further;
    for (const QString &line : take(shellship_tool_buttons()).split(RowEnd, Qt::SkipEmptyParts)) {
        const QStringList f = line.split(FieldEnd);
        auto *b = new QPushButton(f.value(1), this);
        b->setAutoDefault(false);
        const QByteArray id = f[0].toUtf8();
        connect(b, &QPushButton::clicked, this, [this, id] {
            const QVector<quint32> lines = m_view ? chosen() : QVector<quint32>();
            shellship_tool_act(id.constData(), lines.constData(), lines.size());
        });
        further << b;
    }
    m_further = further;
    m_go = buttons->addButton(QString(), QDialogButtonBox::ActionRole);
    m_go->setDefault(true);
    auto *bottom = ui::bottom({}, buttons);
    for (int i = 0; i < further.size(); ++i)
        bottom->insertWidget(i, further[i]);
    l->addLayout(bottom);
    connect(m_go, &QPushButton::clicked, this, [] { shellship_tool_press(); });
    refresh();
    wait();
    if (first) {
        first->setFocus();
    } else if (m_view) {
        // Only a table: the first line can be used at once.
        m_view->setFocus();
        m_view->setCurrentIndex(m_lines->index(0, 0));
    }
    ui::size(this, take(shellship_tool_window()).toUtf8().constData());
    shellship_tool_begin();
}

ToolWindow::~ToolWindow() {
    if (!m_replaced)
        shellship_tool_close();
}

QVector<quint32> ToolWindow::chosen() const {
    QVector<quint32> out;
    for (const QModelIndex &i : m_view->selectionModel()->selectedRows())
        out << i.row();
    return out;
}

void ToolWindow::menu(const QPoint &at) {
    const QVector<quint32> lines = chosen();
    const QStringList all = take(shellship_tool_menu(lines.constData(), lines.size())).split(RowEnd, Qt::SkipEmptyParts);
    if (all.isEmpty())
        return;
    auto *m = new QMenu(this);
    m->setAttribute(Qt::WA_DeleteOnClose);
    for (const QString &line : all) {
        const QByteArray id = line.section(FieldEnd, 0, 0).toUtf8();
        m->addAction(line.section(FieldEnd, 1), this, [id, lines] { shellship_tool_act(id.constData(), lines.constData(), lines.size()); });
    }
    m->popup(m_view->viewport()->mapToGlobal(at));
}

bool ToolWindow::eventFilter(QObject *watched, QEvent *event) {
    // Space ticks all of the selected lines, not only the present one.
    if (watched == m_view && event->type() == QEvent::KeyPress && static_cast<QKeyEvent *>(event)->key() == Qt::Key_Space && shellship_tool_checks()) {
        const QVector<quint32> lines = chosen();
        shellship_tool_act("check", lines.constData(), lines.size());
        return true;
    }
    return QDialog::eventFilter(watched, event);
}

void ToolWindow::wait() {
    shellship_tool_wait(Hub::instance()->request(this, [this](const QString &text) { news(text); }));
}

void ToolWindow::reloadOptions() {
    for (OptionRow *r : findChildren<OptionRow *>())
        r->reload();
}

void ToolWindow::news(const QString &text) {
    const QStringList f = text.split(FieldEnd);
    if (f[0] == QLatin1String("done")) {
        emit finished(f.value(1), f.value(2));
        close();
        return;
    }
    if (f[0] == QLatin1String("show")) {
        emit wanted(f.value(1), f.value(2));
        close();
        return;
    }
    if (f[0] == QLatin1String("started")) {
        emit started();
        close();
        return;
    }
    if (f[0] == QLatin1String("replace")) {
        m_replaced = shellship_tool_replace();
        close();
        if (m_replaced)
            emit replaced();
        return;
    }
    if (f[0] == QLatin1String("ask")) {
        wait();
        auto *d = new QInputDialog(this);
        d->setAttribute(Qt::WA_DeleteOnClose);
        d->setWindowTitle(f.value(1));
        d->setLabelText(tr("Name:"));
        d->setTextValue(f.value(2));
        connect(d, &QInputDialog::textValueSelected, this, [](const QString &text) {
            if (!text.trimmed().isEmpty())
                shellship_tool_answered(text.trimmed().toUtf8().constData());
        });
        d->open();
        return;
    }
    if (f[0] == QLatin1String("transfer") || f[0] == QLatin1String("close")) {
        close();
        if (f[0] == QLatin1String("transfer"))
            emit transferWanted();
        return;
    }
    if (f[0] == QLatin1String("options"))
        reloadOptions();
    if (f[0] == QLatin1String("failed"))
        showErrors(f.value(1), parentWidget());
    refresh();
    wait();
}

void ToolWindow::refresh() {
    if (m_lines)
        m_lines->refresh();
    const QStringList s = take(shellship_tool_state()).split(RowEnd);
    m_status->setText(s.value(0));
    m_status->setVisible(!s.value(0).isEmpty());
    const QStringList further = take(shellship_tool_buttons()).split(RowEnd, Qt::SkipEmptyParts);
    for (int i = 0; i < m_further.size() && i < further.size(); ++i)
        m_further[i]->setEnabled(further[i].endsWith(QLatin1Char('1')));
    m_go->setVisible(!s.value(1).isEmpty());
    m_go->setText(s.value(1));
    m_go->setEnabled(s.value(2) == QLatin1String("1"));
}
