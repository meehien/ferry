// Connect to Server (Ctrl+K): only what is needed to get there.
// The window of all connections: the connections at the left, and at the
// right everything that belongs to the one selected, or to a new one. What the
// form has is described in shellship-model (sites.rs), as for the GTK version.
#pragma once

#include <QDialog>

#include "layout.h"

class QLabel;
class QLineEdit;
class QPushButton;
class QTreeWidget;
class QTreeWidgetItem;

class QuickConnect : public QDialog {
    Q_OBJECT
public:
    explicit QuickConnect(QWidget *parent = nullptr);

signals:
    // As those of the ConnectionWindow.
    void connectTo(const QString &server, const QString &local);
    void closed(const QString &server);
    // All options, with what was typed here.
    void more();

private:
    void connectNow();

    QWidget *m_form;
    QLabel *m_message;
};

class ConnectionWindow : public QDialog {
    Q_OBJECT
public:
    // `label`: the connection to show; empty: a new one; null: the one of the QuickConnect.
    explicit ConnectionWindow(const QString &label, QWidget *parent = nullptr);
    void reject() override;

signals:
    // Encoded: the server, and the folder for the other pane (or empty).
    void connectTo(const QString &server, const QString &local);
    // Its connection was closed for new values: tabs on it read their folder again.
    void closed(const QString &server);

private:
    QWidget *listSide();
    QWidget *formSide();
    void fillList();
    // The arrow of a group was used.
    void fold(QTreeWidgetItem *group);
    void siteMenu(const QPoint &pos);
    void duplicate();
    void fillForm();
    void showState();
    void showSite(const QString &label);
    void focusRow(const QString &id);
    bool store(bool list, QStringList *done);
    void save();
    void connectNow();
    void remove();
    void importFrom(bool folder);

    QLineEdit *m_search;
    QTreeWidget *m_list;
    QLabel *m_title;
    ui::ScrollArea *m_form;
    QLabel *m_message;
    QPushButton *m_save;
    QPushButton *m_delete;
    QPushButton *m_copy;
};
