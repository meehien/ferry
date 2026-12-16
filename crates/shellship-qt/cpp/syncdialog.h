// Compare and Sync (Ctrl+Shift+Y): the two panes' folders, recursively. The
// differences are listed with what ShellShip will do for each (copy →, copy ←,
// delete); untick any, and Sync queues the rest as ordinary jobs.
#pragma once

#include <QDialog>

class QCheckBox;
class QComboBox;
class QLabel;
class QPushButton;
class QStackedWidget;
class QTreeWidget;

class SyncDialog : public QDialog {
    Q_OBJECT
public:
    SyncDialog(quint64 left, quint64 right, const QString &leftName, const QString &rightName, bool hidden, QWidget *parent = nullptr);

signals:
    // Sync queued jobs: show the transfers panel.
    void synced();

private:
    void compare();
    void showResult(const QString &error);
    void updateSummary();

    quint64 m_left, m_right;
    QComboBox *m_mode;
    QCheckBox *m_subfolders, *m_hidden, *m_orphans, *m_sizeOnly;
    QPushButton *m_compare, *m_sync;
    QStackedWidget *m_pages;
    QTreeWidget *m_list;
    QLabel *m_summary;
};
