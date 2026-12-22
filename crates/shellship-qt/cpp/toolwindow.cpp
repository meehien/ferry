#include "toolwindow.h"

#include <QAbstractTableModel>
#include <QGuiApplication>
#include <QHBoxLayout>
#include <QHeaderView>
#include <QLabel>
#include <QPushButton>
#include <QScrollArea>
#include <QTreeView>
#include <QVBoxLayout>

#include "bridge.h"
#include "dialogs.h"
#include "hub.h"
#include "optionrow.h"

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
        if (role != Qt::DisplayRole && role != Qt::ToolTipRole && role != Qt::ForegroundRole)
            return {};
        if (m_at != i.row()) {
            m_at = i.row();
            m_line = take(shellship_tool_line(m_at)).split(FieldEnd);
        }
        if (role == Qt::ForegroundRole) {
            if (m_line.value(0) == QLatin1String("2"))
                return QColor(0xda, 0x44, 0x53);
            return m_line.value(0) == QLatin1String("1") ? QVariant(QGuiApplication::palette().color(QPalette::PlaceholderText)) : QVariant();
        }
        const QString text = m_line.value(i.column() + 2);
        return role == Qt::ToolTipRole && !m_line.value(1).isEmpty() ? m_line.value(1) : text;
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

ToolWindow::ToolWindow(QWidget *parent) : QDialog(parent) {
    setAttribute(Qt::WA_DeleteOnClose);
    setWindowTitle(take(shellship_tool_title()));
    auto *l = new QVBoxLayout(this);
    const QString heads = take(shellship_tool_columns());

    auto *form = new QWidget(this);
    auto *rows = new QVBoxLayout(form);
    rows->setContentsMargins(0, 0, 0, 0);
    QWidget *first = nullptr;
    for (const QString &line : take(shellship_tool_rows()).split(RowEnd, Qt::SkipEmptyParts)) {
        auto *row = new OptionRow(line.split(FieldEnd), OptionRow::Tool, form);
        if (!first)
            first = row->control();
        connect(row, &OptionRow::edited, this, [this] {
            // One option can change another one.
            for (OptionRow *r : findChildren<OptionRow *>())
                r->reload();
            refresh();
        });
        rows->addWidget(row);
    }
    rows->addStretch(1);
    l->addWidget(form);
    if (!heads.isEmpty()) {
        m_lines = new LineModel(heads.split(FieldEnd), this);
        auto *view = new QTreeView(this);
        view->setModel(m_lines);
        view->setRootIsDecorated(false);
        view->setUniformRowHeights(true);
        view->setAlternatingRowColors(true);
        view->setTextElideMode(Qt::ElideMiddle);
        view->header()->setSectionResizeMode(QHeaderView::Stretch);
        connect(view, &QTreeView::activated, this, [](const QModelIndex &i) { shellship_tool_open(i.row()); });
        l->addWidget(view, 1);
    }
    m_status = new QLabel(this);
    m_status->setWordWrap(true);
    l->addWidget(m_status);
    auto *bottom = new QHBoxLayout();
    auto *close = new QPushButton(QIcon::fromTheme(QStringLiteral("dialog-close")), tr("Close"), this);
    close->setAutoDefault(false);
    m_go = new QPushButton(this);
    m_go->setDefault(true);
    bottom->addStretch(1);
    bottom->addWidget(m_go);
    bottom->addWidget(close);
    l->addLayout(bottom);
    connect(close, &QPushButton::clicked, this, &QDialog::close);
    connect(m_go, &QPushButton::clicked, this, [] { shellship_tool_press(); });
    refresh();
    wait();
    if (first)
        first->setFocus();
    resize(heads.isEmpty() ? 520 : 760, heads.isEmpty() ? sizeHint().height() : 680);
}

ToolWindow::~ToolWindow() { shellship_tool_close(); }

void ToolWindow::wait() {
    shellship_tool_wait(Hub::instance()->request(this, [this](const QString &text) { news(text); }));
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
    m_go->setText(s.value(1));
    m_go->setEnabled(s.value(2) == QLatin1String("1"));
}
