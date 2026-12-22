// The transfer queue: one row per job (what, progress, status, actions),
// updated in place whenever the queue changes.
#pragma once

#include <QHash>
#include <QWidget>

class QComboBox;
class QLabel;
class QTreeWidget;
class QTreeWidgetItem;
class QPushButton;

class TransfersPanel : public QWidget {
    Q_OBJECT
public:
    explicit TransfersPanel(QWidget *parent = nullptr);
    // Re-read the queue (on SHELLSHIP_EVENT_JOBS).
    void update();

signals:
    // A one-line summary for the status bar: "2 transfers · 45%", or empty.
    void summaryChanged(const QString &summary, int percent);

private:
    QTreeWidgetItem *rowFor(quint64 id, int op);
    // The order in the queue, and the speed limit.
    void showMenu(quint64 id, const QPoint &at);
    void fillThen();

    QTreeWidget *m_list;
    QLabel *m_empty;
    QPushButton *m_pauseAll;
    QComboBox *m_then;
    QHash<quint64, QTreeWidgetItem *> m_rows;
    QList<quint64> m_order;
    bool m_paused = false;
};
