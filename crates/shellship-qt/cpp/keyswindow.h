// SSH Keys (Ctrl+Shift+K): your key pairs (create, copy, install on a server,
// agent, passphrase, saved passphrase, trash), the encrypted key store and known hosts (search, forget).
#pragma once

#include <QDialog>

class QAction;
class QLabel;
class QLineEdit;
class QPushButton;
class QTreeWidget;

class KeysWindow : public QDialog {
    Q_OBJECT
public:
    // `server`: the active tab's server label, offered first for Install.
    explicit KeysWindow(const QString &server, QWidget *parent = nullptr);

private:
    void refresh();
    void refreshHosts();
    void updateButtons();
    QString selectedPath() const;
    void newKey();
    void changePassphrase();
    void install();
    void trash();
    void refreshStore();
    void storeButton();
    void exportKey();
    bool storeKey() const;

    QString m_server;
    QTreeWidget *m_keys;
    QLabel *m_agent;
    QPushButton *m_copy, *m_install, *m_more;
    // In the menu More.
    QAction *m_agentButton, *m_passphrase, *m_forget, *m_import, *m_trash;
    // The encrypted key store: "off", "off+" (it has a file), "new", "locked" or "unlocked".
    QString m_storeState;
    QLabel *m_store;
    QPushButton *m_storeButton, *m_storeMenu;
    QLineEdit *m_filter;
    QTreeWidget *m_hosts;
    QPushButton *m_forgetHost;
};
