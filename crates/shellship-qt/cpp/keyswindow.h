// SSH Keys (Ctrl+Shift+K): ShellShip's own keys and those in ~/.ssh (import, create, use for connections,
// copy, install on a server, agent, passphrase, saved passphrase, trash) and known hosts (search, forget).
#pragma once

#include <QDialog>

class QAction;
class QHBoxLayout;
class QLabel;
class QLineEdit;
class QPushButton;
class QTreeWidget;

// The encrypted key store in Settings: its state, and the buttons to change it.
class KeyStoreRow : public QWidget {
    Q_OBJECT
public:
    explicit KeyStoreRow(QWidget *parent);

private:
    void refresh();
    void press(const QString &id);

    QLabel *m_state;
    QHBoxLayout *m_buttons;
    QString m_controls;
};

class KeysWindow : public QDialog {
    Q_OBJECT
public:
    // `server`: the active tab's server label, offered first for Install.
    // `what`: the action of the menu that opened it.
    KeysWindow(const QString &server, const QString &what, QWidget *parent = nullptr);

private:
    void refresh();
    void refreshHosts();
    void updateButtons();
    // Of the selected key; `which`: a Fact. is() is for those that are 1 or 0.
    QString fact(int which) const;
    bool is(int which) const;
    void importKey(const QString &path);
    void savePassphrase();
    void newKey();
    void changePassphrase();
    void install();
    void trash();
    void exportKey();
    bool storeIsOn() const;

    QString m_server;
    QTreeWidget *m_keys;
    QLabel *m_agent;
    QPushButton *m_more;
    // In the menu More.
    QAction *m_forAll, *m_agentButton, *m_passphrase, *m_save, *m_forget, *m_import, *m_trash;
    // The encrypted key store: "off", "off+" (it has a file), "new", "locked" or "unlocked".
    QString m_storeState;
    QLineEdit *m_filter;
    QTreeWidget *m_hosts;
    QPushButton *m_forgetHost;
};
