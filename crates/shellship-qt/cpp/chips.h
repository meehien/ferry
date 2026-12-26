// Items that wrap like words and are dragged from one list to another.
#pragma once

#include <QListWidget>

#include "bridge.h"

class Chips : public QListWidget {
public:
    // `row`: its id. `among`: the lists that share their items. `ordered`: a dropped one gets a place in it.
    Chips(QByteArray row, const QByteArray &among, bool ordered, QWidget *parent);
    void show(const bridge::List<bridge::Tool> &tools);

protected:
    QStringList mimeTypes() const override;
    QMimeData *mimeData(const QList<QListWidgetItem *> &items) const override;
    void startDrag(Qt::DropActions supported) override;
    void dragEnterEvent(QDragEnterEvent *e) override;
    void dragMoveEvent(QDragMoveEvent *e) override;
    void dragLeaveEvent(QDragLeaveEvent *e) override;
    void dropEvent(QDropEvent *e) override;
    void paintEvent(QPaintEvent *e) override;
    void resizeEvent(QResizeEvent *e) override;

private:
    QByteArray id(const QListWidgetItem *i) const { return i->data(Qt::UserRole).toByteArray(); }
    // All of them show.
    void fit();
    // Before the first item whose center is right of the pointer.
    int indexAtPointer(const QPoint &pos) const;
    // Where a drop would insert; -1: nothing is dragged here.
    void mark(int index);

    const QByteArray m_row;
    const QString m_mime;
    const bool m_ordered;
    int m_mark = -1;
};
