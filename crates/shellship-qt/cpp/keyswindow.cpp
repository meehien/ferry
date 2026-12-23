#include "keyswindow.h"

#include <QApplication>
#include <QClipboard>
#include <QComboBox>
#include <QDialogButtonBox>
#include <QDir>
#include <QFile>
#include <QFileInfo>
#include <QFileDialog>
#include <QFormLayout>
#include <QGroupBox>
#include <QHBoxLayout>
#include <QHeaderView>
#include <QLabel>
#include <QLineEdit>
#include <QMenu>
#include <QPushButton>
#include <QTabWidget>
#include <QTreeWidget>
#include <QVBoxLayout>

#include "bridge.h"
#include "hub.h"
#include "layout.h"
#include "keyring.h"
#include "messagebox.h"

namespace {
constexpr int PathRole = Qt::UserRole + 1;
constexpr int EncryptedRole = Qt::UserRole + 2; // "1", "0" or "-"
constexpr int AgentRole = Qt::UserRole + 3;
constexpr int LineRole = Qt::UserRole + 4;

QByteArray u8(const QString &s) { return s.toUtf8(); }

QLineEdit *passwordField(const QString &placeholder, QWidget *parent) {
    auto *e = new QLineEdit(parent);
    e->setEchoMode(QLineEdit::Password);
    e->setPlaceholderText(placeholder);
    return e;
}

// Asks for a new password twice, after the current one if `old` is given.
bool askNew(QWidget *parent, const QString &title, const QString &text, const QString &action, QString *old, QString *now, bool mayBeEmpty) {
    QDialog d(parent);
    d.setWindowTitle(title);
    auto *layout = new QVBoxLayout(&d);
    if (!text.isEmpty()) {
        layout->addWidget(ui::intro(text, &d));
    }
    auto *form = ui::form();
    auto *current = passwordField(QString(), &d);
    auto *first = passwordField(mayBeEmpty ? QObject::tr("recommended") : QString(), &d);
    auto *again = passwordField(QString(), &d);
    if (old)
        form->addRow(QObject::tr("Current:"), current);
    else
        current->hide();
    form->addRow(old ? QObject::tr("New:") : mayBeEmpty ? QObject::tr("Passphrase:") : QObject::tr("Master password:"), first);
    form->addRow(QObject::tr("Again:"), again);
    layout->addLayout(form);
    QPushButton *ok;
    layout->addWidget(ui::answer(&d, action, &ok));
    auto check = [&] { ok->setEnabled(first->text() == again->text() && (mayBeEmpty || !first->text().isEmpty())); };
    QObject::connect(first, &QLineEdit::textChanged, &d, check);
    QObject::connect(again, &QLineEdit::textChanged, &d, check);
    check();
    ui::size(&d, "answer");
    if (d.exec() != QDialog::Accepted)
        return false;
    if (old)
        *old = current->text();
    *now = first->text();
    return true;
}
} // namespace

KeysWindow::KeysWindow(const QString &server, QWidget *parent) : QDialog(parent), m_server(server) {
    setWindowTitle(tr("SSH Keys"));
    auto *layout = new QVBoxLayout(this);
    auto *tabs = new QTabWidget(this);
    tabs->setDocumentMode(true);
    layout->addWidget(tabs);

    // Keys.
    auto *keysPage = new QWidget(tabs);
    auto *kl = new QVBoxLayout(keysPage);
    m_keys = new QTreeWidget(keysPage);
    m_keys->setColumnCount(2);
    m_keys->setHeaderLabels({tr("Key"), tr("Status")});
    m_keys->setRootIsDecorated(false);
    m_keys->setIconSize(QSize(ui::icon(), ui::icon()));
    m_keys->setWordWrap(true);
    m_keys->header()->setStretchLastSection(false);
    m_keys->header()->setSectionResizeMode(0, QHeaderView::Stretch);
    m_keys->header()->setSectionResizeMode(1, QHeaderView::ResizeToContents);
    m_keys->setContextMenuPolicy(Qt::CustomContextMenu);
    kl->addWidget(m_keys, 1);
    auto *newKey = ui::button("list-add", tr("New Key…"), keysPage);
    m_copy = ui::button("edit-copy", tr("Copy Public Key"), keysPage);
    m_install = ui::button("network-server", tr("Install on Server…"), keysPage);
    m_more = ui::button("overflow-menu", tr("More"), keysPage);
    auto *more = new QMenu(m_more);
    const auto action = [more](const char *icon, const QString &text) { return more->addAction(QIcon::fromTheme(QString::fromLatin1(icon)), text); };
    m_agentButton = action("dialog-password", tr("Add to Agent"));
    m_passphrase = action("document-encrypt", tr("Change Passphrase…"));
    m_forget = action("edit-clear", tr("Forget Saved Passphrase"));
    m_import = action("document-import", tr("Copy to Key Store"));
    more->addSeparator();
    m_trash = action("user-trash", tr("Move to Trash…"));
    m_more->setMenu(more);
    kl->addLayout(ui::bottom({newKey, m_copy, m_install, m_more}, nullptr));
    auto *storeBox = new QGroupBox(tr("Encrypted Key Store"), keysPage);
    auto *sl = new QHBoxLayout(storeBox);
    m_store = ui::intro(QString(), storeBox);
    sl->addWidget(m_store, 1);
    m_storeButton = new QPushButton(storeBox);
    sl->addWidget(m_storeButton);
    m_storeMenu = new QPushButton(tr("More"), storeBox);
    auto *storeMenu = new QMenu(m_storeMenu);
    connect(storeMenu->addAction(tr("Import Key File…")), &QAction::triggered, this, [this] {
        const QString f = QFileDialog::getOpenFileName(this, tr("Import a Private Key"), take(shellship_ssh_dir()));
        if (!f.isEmpty())
            shellship_keystore_import(u8(f).constData());
    });
    connect(storeMenu->addAction(tr("Change Master Password…")), &QAction::triggered, this, [this] {
        QString old, now;
        if (askNew(this, tr("Change Master Password"), QString(), tr("Change"), &old, &now, false))
            shellship_keystore_change_password(u8(old).constData(), u8(now).constData());
    });
    connect(storeMenu->addAction(tr("Turn Off")), &QAction::triggered, this, [this] {
        shellship_set_setting("key-store", "false");
        refresh();
    });
    m_storeMenu->setMenu(storeMenu);
    sl->addWidget(m_storeMenu);
    connect(m_storeButton, &QPushButton::clicked, this, &KeysWindow::storeButton);
    kl->addWidget(storeBox);
    m_agent = ui::note(QString(), keysPage);
    kl->addWidget(m_agent);
    tabs->addTab(keysPage, QIcon::fromTheme(QStringLiteral("dialog-password")), tr("Keys"));

    // Known hosts.
    auto *hostsPage = new QWidget(tabs);
    auto *hl = new QVBoxLayout(hostsPage);
    m_filter = new QLineEdit(hostsPage);
    m_filter->setPlaceholderText(tr("Filter by host or fingerprint"));
    m_filter->setClearButtonEnabled(true);
    hl->addWidget(m_filter);
    m_hosts = new QTreeWidget(hostsPage);
    m_hosts->setHeaderLabels({tr("Host"), tr("Type"), tr("Fingerprint")});
    m_hosts->setRootIsDecorated(false);
    m_hosts->header()->setSectionResizeMode(0, QHeaderView::Stretch);
    m_hosts->header()->setSectionResizeMode(1, QHeaderView::ResizeToContents);
    m_hosts->header()->setSectionResizeMode(2, QHeaderView::ResizeToContents);
    hl->addWidget(m_hosts, 1);
    auto *hrow = new QHBoxLayout();
    m_forgetHost = ui::button("edit-delete", tr("Forget This Key…"), hostsPage);
    hrow->addWidget(m_forgetHost);
    hrow->addStretch(1);
    hl->addLayout(hrow);
    tabs->addTab(hostsPage, QIcon::fromTheme(QStringLiteral("network-server")), tr("Known Hosts"));

    layout->addWidget(ui::closing(this));

    connect(m_keys, &QTreeWidget::itemSelectionChanged, this, &KeysWindow::updateButtons);
    connect(newKey, &QPushButton::clicked, this, &KeysWindow::newKey);
    connect(m_copy, &QPushButton::clicked, this, [this] {
        QApplication::clipboard()->setText(take(shellship_key_public(u8(selectedPath()).constData())));
    });
    connect(m_install, &QPushButton::clicked, this, &KeysWindow::install);
    connect(m_agentButton, &QAction::triggered, this, [this] {
        QTreeWidgetItem *i = m_keys->currentItem();
        if (i)
            shellship_key_agent(u8(selectedPath()).constData(), !i->data(0, AgentRole).toBool());
    });
    connect(m_passphrase, &QAction::triggered, this, [this] { storeKey() ? exportKey() : changePassphrase(); });
    connect(m_import, &QAction::triggered, this, [this] { shellship_keystore_import(u8(selectedPath()).constData()); });
    connect(m_forget, &QAction::triggered, this, [this] {
        keyring::forget(keyring::keyAttributes(selectedPath()), [this](int) { refresh(); });
    });
    connect(m_trash, &QAction::triggered, this, &KeysWindow::trash);
    connect(m_keys, &QWidget::customContextMenuRequested, this, [this](const QPoint &pos) {
        if (!m_keys->itemAt(pos))
            return;
        QMenu menu(this);
        for (QPushButton *b : {m_copy, m_install}) {
            QAction *a = menu.addAction(b->icon(), b->text());
            a->setEnabled(b->isEnabled());
            connect(a, &QAction::triggered, b, &QPushButton::click);
        }
        menu.addSeparator();
        menu.addActions(m_more->menu()->actions());
        menu.exec(m_keys->viewport()->mapToGlobal(pos));
    });
    connect(m_filter, &QLineEdit::textChanged, this, &KeysWindow::refreshHosts);
    connect(m_hosts, &QTreeWidget::itemSelectionChanged, this, [this] { m_forgetHost->setEnabled(m_hosts->currentItem() != nullptr); });
    connect(m_forgetHost, &QPushButton::clicked, this, [this] {
        QTreeWidgetItem *i = m_hosts->currentItem();
        if (!i)
            return;
        const QString host = i->text(0);
        if (MessageBox::question(this, tr("Forget Host Key"), tr("Forget the key of %1?\n\nThe next connection will show its key again and ask whether to trust it.").arg(host),
                                  QMessageBox::Cancel | QMessageBox::Yes, QMessageBox::Cancel) != QMessageBox::Yes)
            return;
        const QString err = take(shellship_forget_known_host(i->data(0, LineRole).toUInt()));
        if (!err.isEmpty())
            MessageBox::warning(this, tr("Forget Host Key"), err);
        refreshHosts();
    });
    // Keys and the agent change in the background.
    connect(Hub::instance(), &Hub::keysChanged, this, [this](const QString &text) {
        // After a passphrase change the saved one is wrong: forget it.
        if (text.startsWith(QLatin1String("passphrase:")))
            keyring::forget(keyring::keyAttributes(text.mid(11)), [this](int) { refresh(); });
        refresh();
    });

    ui::size(this, "keys");
    refresh();
    refreshHosts();
}

QString KeysWindow::selectedPath() const {
    QTreeWidgetItem *i = m_keys->currentItem();
    return i ? i->data(0, PathRole).toString() : QString();
}

bool KeysWindow::storeKey() const {
    QTreeWidgetItem *i = m_keys->currentItem();
    return i && i->data(0, EncryptedRole).toString() == QLatin1String("s");
}

void KeysWindow::refreshStore() {
    const QString s = take(shellship_keystore_state());
    m_storeState = s.section(QLatin1Char('\t'), 0, 0);
    m_store->setText(s.section(QLatin1Char('\t'), 1));
    const bool on = m_storeState == QLatin1String("locked") || m_storeState == QLatin1String("unlocked");
    m_storeButton->setText(m_storeState == QLatin1String("locked") ? tr("Unlock…")
                           : on                                    ? tr("Lock")
                           : m_storeState == QLatin1String("off+") ? tr("Turn On")
                                                                   : tr("Set Up…"));
    m_storeMenu->setVisible(on);
}

void KeysWindow::storeButton() {
    if (m_storeState == QLatin1String("locked")) {
        shellship_keystore_unlock();
    } else if (m_storeState == QLatin1String("unlocked")) {
        shellship_keystore_lock();
    } else if (m_storeState == QLatin1String("off+")) {
        shellship_set_setting("key-store", "true");
        refresh();
    } else {
        QString password;
        if (askNew(this, tr("Set Up the Key Store"),
                   take(shellship_keystore_set_up_text()),
                   tr("Set Up"), nullptr, &password, false))
            shellship_keystore_create(u8(password).constData());
    }
}

void KeysWindow::exportKey() {
    const QString id = selectedPath();
    QString pass;
    if (!askNew(this, tr("Export Private Key"), tr("The file gets its own passphrase."), tr("Choose File…"), nullptr, &pass, true))
        return;
    const QString f = QFileDialog::getSaveFileName(this, tr("Export Private Key"), QDir::home().filePath(QStringLiteral("exported_key")));
    if (!f.isEmpty())
        shellship_keystore_export(u8(id).constData(), u8(f).constData(), u8(pass).constData());
}

void KeysWindow::refresh() {
    refreshStore();
    const QString current = selectedPath();
    m_keys->clear();
    const QStringList lines = take(shellship_keys()).split(QLatin1Char('\n'), Qt::SkipEmptyParts);
    for (const QString &line : lines) {
        const QStringList f = line.split(QLatin1Char('\t'));
        if (f.size() < 7)
            continue;
        auto *i = new QTreeWidgetItem(m_keys);
        i->setIcon(0, QIcon::fromTheme(QStringLiteral("dialog-password")));
        i->setText(0, f[0] + QLatin1Char('\n') + f[2] + (f[3].isEmpty() ? QString() : QStringLiteral(" · ") + f[3]) + QLatin1Char('\n') + f[4]);
        i->setToolTip(0, f[1]);
        i->setData(0, PathRole, f[1]);
        i->setData(0, EncryptedRole, f[5]);
        i->setData(0, AgentRole, f[6] == QLatin1String("1"));
        QStringList status;
        if (f[6] == QLatin1String("1"))
            status << tr("In agent");
        status << (f[5] == QLatin1String("1") ? tr("Passphrase") : f[5] == QLatin1String("0") ? tr("No passphrase")
                   : f[5] == QLatin1String("s") ? tr("Key store") : tr("Public key only"));
        i->setText(1, status.join(QStringLiteral(" · ")));
        if (f[1] == current)
            m_keys->setCurrentItem(i);
        // "Passphrase saved" once the keyring answers.
        if (f[5] == QLatin1String("1")) {
            const QString path = f[1];
            keyring::has(keyring::keyAttributes(path), [this, path](bool saved) {
                for (int r = 0; r < m_keys->topLevelItemCount(); ++r) {
                    QTreeWidgetItem *it = m_keys->topLevelItem(r);
                    if (it->data(0, PathRole).toString() == path && saved && !it->text(1).contains(tr("saved"))) {
                        it->setText(1, it->text(1) + QStringLiteral(" · ") + tr("Passphrase saved"));
                        it->setData(1, Qt::UserRole, true);
                    }
                }
                updateButtons();
            });
        }
    }
    if (lines.isEmpty()) {
        auto *i = new QTreeWidgetItem(m_keys, {tr("No keys yet")});
        i->setFlags(Qt::NoItemFlags);
    }
    const int agent = shellship_agent_count();
    m_agent->setText(agent < 0 ? tr("ssh-agent is not running")
                               : agent == 1 ? tr("ssh-agent has 1 key") : tr("ssh-agent has %1 keys").arg(agent));
    updateButtons();
}

void KeysWindow::updateButtons() {
    QTreeWidgetItem *i = m_keys->currentItem();
    const bool any = i && !selectedPath().isEmpty();
    const QString enc = any ? i->data(0, EncryptedRole).toString() : QString();
    const bool stored = any && enc == QLatin1String("s");
    const bool privateKey = any && !stored && enc != QLatin1String("-");
    for (QPushButton *b : {m_copy, m_install, m_more})
        b->setEnabled(any);
    m_trash->setEnabled(any);
    m_agentButton->setEnabled(privateKey && shellship_agent_count() >= 0);
    m_agentButton->setText(any && i->data(0, AgentRole).toBool() ? tr("Remove from Agent") : tr("Add to Agent"));
    m_import->setVisible(m_storeMenu->isVisibleTo(this));
    m_import->setEnabled(privateKey);
    m_trash->setText(stored ? tr("Delete…") : tr("Move to Trash…"));
    m_passphrase->setEnabled(privateKey || stored);
    m_passphrase->setText(stored ? tr("Export…") : enc == QLatin1String("1") ? tr("Change Passphrase…") : tr("Set Passphrase…"));
    m_forget->setEnabled(any && i->data(1, Qt::UserRole).toBool());
}

void KeysWindow::refreshHosts() {
    m_hosts->clear();
    const QString filter = m_filter->text().toLower();
    int total = 0;
    for (const QString &line : take(shellship_known_hosts()).split(QLatin1Char('\n'), Qt::SkipEmptyParts)) {
        const QStringList f = line.split(QLatin1Char('\t'));
        if (f.size() < 5)
            continue;
        ++total;
        const QString host = f[1].isEmpty() ? tr("Hashed host name") : f[1];
        if (!filter.isEmpty() && !host.toLower().contains(filter) && !f[4].toLower().contains(filter))
            continue;
        auto *i = new QTreeWidgetItem(m_hosts, {host, (f[2].isEmpty() ? QString() : f[2] + QStringLiteral(" · ")) + f[3], f[4]});
        i->setData(0, LineRole, f[0].toUInt());
        i->setIcon(0, QIcon::fromTheme(QStringLiteral("network-server")));
    }
    m_forgetHost->setEnabled(false);
    if (total == 0)
        (new QTreeWidgetItem(m_hosts, {tr("No known hosts yet")}))->setFlags(Qt::NoItemFlags);
}

void KeysWindow::newKey() {
    QDialog d(this);
    d.setWindowTitle(tr("New SSH Key"));
    auto *layout = new QVBoxLayout(&d);
    auto *form = ui::form();
    auto *kind = new QComboBox(&d);
    QStringList files;
    for (const QString &line : take(shellship_key_types()).split(QLatin1Char('\n'), Qt::SkipEmptyParts)) {
        const QStringList f = line.split(QLatin1Char('\t'));
        kind->addItem(f.value(0));
        files << f.value(1);
    }
    const QString dir = take(shellship_ssh_dir());
    auto freeName = [dir](const QString &base) {
        for (int n = 1;; ++n) {
            const QString name = n == 1 ? base : base + QStringLiteral("_%1").arg(n);
            if (!QFile::exists(dir + QLatin1Char('/') + name) && !QFile::exists(dir + QLatin1Char('/') + name + QStringLiteral(".pub")))
                return name;
        }
    };
    auto *file = new QLineEdit(freeName(files.value(0)), &d);
    auto *comment = new QLineEdit(take(shellship_key_default_comment()), &d);
    auto *pass = passwordField(tr("recommended"), &d);
    auto *again = passwordField(tr("again"), &d);
    auto *place = new QComboBox(&d);
    place->addItems({tr("File in ~/.ssh"), tr("Encrypted key store")});
    form->addRow(tr("Type:"), kind);
    if (m_storeMenu->isVisibleTo(this))
        form->addRow(tr("Keep it in:"), place);
    else
        place->hide();
    form->addRow(tr("File in ~/.ssh:"), file);
    form->addRow(tr("Comment:"), comment);
    form->addRow(tr("Passphrase:"), pass);
    form->addRow(QString(), again);
    layout->addLayout(form);
    QLabel *note = ui::problem(&d);
    layout->addWidget(note);
    QPushButton *create;
    layout->addWidget(ui::answer(&d, tr("Create"), &create));
    connect(kind, &QComboBox::currentIndexChanged, &d, [&](int k) { file->setText(freeName(files.value(k))); });
    auto check = [&] {
        const QString name = file->text();
        QString problem;
        const bool stored = place->currentIndex() == 1;
        for (QWidget *w : {file, pass, again})
            form->setRowVisible(w, !stored);
        if (stored)
            problem = files.value(kind->currentIndex()).endsWith(QLatin1String("_sk")) ? tr("Keys on a security key can't be kept in the key store") : QString();
        else if (name.isEmpty() || name.contains(QLatin1Char('/')))
            problem = tr("Enter a file name (no folders)");
        else if (QFile::exists(dir + QLatin1Char('/') + name))
            problem = tr("A key with this file name exists");
        else if (pass->text() != again->text())
            problem = tr("The passphrases differ");
        ui::showProblem(note, problem);
        create->setEnabled(problem.isEmpty());
    };
    for (QLineEdit *e : {file, pass, again})
        connect(e, &QLineEdit::textChanged, &d, check);
    connect(kind, &QComboBox::currentIndexChanged, &d, check);
    connect(place, &QComboBox::currentIndexChanged, &d, check);
    check();
    ui::size(&d, "form");
    if (d.exec() != QDialog::Accepted)
        return;
    if (place->currentIndex() == 1) {
        shellship_keystore_generate(kind->currentIndex(), u8(comment->text()).constData());
        return;
    }
    shellship_key_generate(kind->currentIndex(), u8(file->text()).constData(), u8(comment->text()).constData(), u8(pass->text()).constData());
}

void KeysWindow::changePassphrase() {
    QTreeWidgetItem *i = m_keys->currentItem();
    if (!i)
        return;
    const bool encrypted = i->data(0, EncryptedRole).toString() == QLatin1String("1");
    QDialog d(this);
    d.setWindowTitle(tr("Passphrase"));
    auto *layout = new QVBoxLayout(&d);
    auto *form = ui::form();
    auto *old = passwordField(QString(), &d);
    auto *now = passwordField(tr("empty for none"), &d);
    auto *again = passwordField(QString(), &d);
    if (encrypted)
        form->addRow(tr("Current:"), old);
    form->addRow(tr("New:"), now);
    form->addRow(tr("Again:"), again);
    layout->addLayout(form);
    QPushButton *change;
    layout->addWidget(ui::answer(&d, tr("Change"), &change));
    ui::size(&d, "answer");
    auto check = [&] { change->setEnabled(now->text() == again->text()); };
    connect(now, &QLineEdit::textChanged, &d, check);
    connect(again, &QLineEdit::textChanged, &d, check);
    if (d.exec() != QDialog::Accepted)
        return;
    shellship_key_change_passphrase(u8(selectedPath()).constData(), u8(old->text()).constData(), u8(now->text()).constData());
}

void KeysWindow::install() {
    QDialog d(this);
    d.setWindowTitle(tr("Install on a Server"));
    auto *layout = new QVBoxLayout(&d);
    auto *server = new QComboBox(&d);
    server->setEditable(true);
    QStringList servers;
    if (!m_server.isEmpty())
        servers << m_server;
    for (const QString &s : take(shellship_servers()).split(QLatin1Char('\n'), Qt::SkipEmptyParts))
        if (!servers.contains(s))
            servers << s;
    server->addItems(servers);
    server->lineEdit()->setPlaceholderText(tr("alias, host or user@host[:port]"));
    layout->addWidget(server);
    layout->addWidget(ui::answer(&d, tr("Install")));
    ui::size(&d, "form");
    if (d.exec() != QDialog::Accepted)
        return;
    shellship_key_install(u8(selectedPath()).constData(), u8(server->currentText()).constData());
}

void KeysWindow::trash() {
    const QString path = selectedPath();
    if (path.isEmpty())
        return;
    if (storeKey()) {
        if (MessageBox::question(this, tr("Delete Key"), tr("Delete %1?\n\nThe key can't be restored unless you exported it. Servers that only accept this key will refuse you.").arg(m_keys->currentItem()->text(0).section(QLatin1Char('\n'), 0, 0)),
                                 QMessageBox::Cancel | QMessageBox::Yes, QMessageBox::Cancel) == QMessageBox::Yes)
            shellship_keystore_remove(u8(path).constData());
        return;
    }
    const QString name = QFileInfo(path).fileName();
    if (MessageBox::question(this, tr("Move to Trash"), tr("Move %1 to the Trash?\n\nServers that only accept this key will refuse you. You can restore it from the Trash.").arg(name),
                             QMessageBox::Cancel | QMessageBox::Yes, QMessageBox::Cancel) != QMessageBox::Yes)
        return;
    const QString err = take(shellship_key_trash(u8(path).constData()));
    if (!err.isEmpty())
        MessageBox::warning(this, tr("Move to Trash"), err);
    refresh();
}
