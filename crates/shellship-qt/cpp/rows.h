// A list of shellship-ui as a model of Qt: only the rows that are seen are asked for. What is selected and which row the
// keys are at is said by the rows, so the views have no selection of their own.
#pragma once

#include <QAbstractTableModel>
#include <QColor>
#include <QHash>
#include <QIcon>
#include <QStyledItemDelegate>

#include "bridge.h"

class RowsModel : public QAbstractTableModel {
public:
    struct Row {
        QStringList cells;
        QString detail, tip;
        QIcon icon;
        QColor colour;
        QList<QColor> tags;
        bridge::Mark mark = bridge::Mark::Usual;
        bridge::Check check = bridge::Check::None;
        bool header = false, selected = false, current = false;
    };
    enum class Of { Files, Lines };

    RowsModel(Of of, QObject *parent);
    ~RowsModel() override;
    // The list with this number; 0: none.
    void setList(quint64 list);
    quint64 list() const { return m_list; }
    // Files that are given, in place of a list.
    void setFiles(const bridge::List<bridge::Entry> &files);
    // Said in the place of the rows when there are none.
    void setNone(const QString &text);
    // Whether they were others.
    bool setColumns(const bridge::List<bridge::Column> &columns);
    QString columnId(int column) const { return m_columns.value(column).id; }

    Row row(int n) const;
    // The rows of a list are other ones now.
    static void changed(quint64 list, bridge::RowsChange how, int at, int removed, int added);

    int rowCount(const QModelIndex &parent = {}) const override { return parent.isValid() ? 0 : m_count; }
    int columnCount(const QModelIndex &parent = {}) const override { return parent.isValid() ? 0 : qMax(1, int(m_columns.size())); }
    QVariant data(const QModelIndex &index, int role) const override;
    QVariant headerData(int section, Qt::Orientation orientation, int role) const override;
    Qt::ItemFlags flags(const QModelIndex &index) const override;

private:
    struct Column {
        QString id, title;
        bool right, mono, tags, icon;
        auto operator<=>(const Column &) const = default;
    };
    static Row of(const bridge::Entry &e);
    static Row of(const bridge::Line &l);
    int size() const { return m_list ? int(bridge::list_size(m_list)) : int(m_files.size()); }
    void resize(int count);
    void all();
    // Where the picture of a row stands.
    bool hasIcon(int column) const;

    const Of m_of;
    quint64 m_list = 0;
    int m_count = 0;
    QString m_none;
    bool m_isNone = false;
    QList<Column> m_columns;
    // The files that are given; of a list, the rows that were asked for since it changed.
    QList<Row> m_files;
    mutable QHash<int, Row> m_seen;
};

// Draws a row as its list says: selected, with the keys, and with its tags at the end of the name.
class RowDelegate : public QStyledItemDelegate {
public:
    using QStyledItemDelegate::QStyledItemDelegate;
    // The view selects nothing itself. Without a selection mode Breeze would not show which row is under the pointer.
    static void selects(QAbstractItemView *view);
    void setHeight(int height) { m_height = height; }
    void paint(QPainter *painter, const QStyleOptionViewItem &option, const QModelIndex &index) const override;
    QSize sizeHint(const QStyleOptionViewItem &option, const QModelIndex &index) const override;

protected:
    void initStyleOption(QStyleOptionViewItem *option, const QModelIndex &index) const override;

private:
    int m_height = 0;
};
