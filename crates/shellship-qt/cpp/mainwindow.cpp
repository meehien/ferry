#include "mainwindow.h"

#include <QAction>
#include <QComboBox>
#include <QDesktopServices>
#include <QDialog>
#include <QDialogButtonBox>
#include <QFormLayout>
#include <QLabel>
#include <QLineEdit>
#include <QMenu>
#include <QMessageBox>
#include <QPushButton>
#include <QSplitter>
#include <QToolBar>
#include <QToolButton>
#include <QUrl>
#include <QVBoxLayout>

#include "bridge.h"
#include "pane.h"
#include "tabview.h"

MainWindow::MainWindow(const QStringList &open, QWidget *parent) : QMainWindow(parent) {
    setWindowTitle(QStringLiteral("ShellShip"));
    setWindowIcon(QIcon::fromTheme(QStringLiteral("io.github.meehien.ShellShip"), QIcon::fromTheme(QStringLiteral("folder-remote"))));
    resize(1280, 800);

    auto *split = new QSplitter(Qt::Horizontal, this);
    split->setChildrenCollapsible(false);
    for (int i = 0; i < 2; ++i) {
        m_panes[i] = new Pane(split);
        split->addWidget(m_panes[i]);
        connect(m_panes[i], &Pane::activated, this, &MainWindow::activate);
        connect(m_panes[i], &Pane::connectRequested, this, &MainWindow::connectDialog);
        connect(m_panes[i], &Pane::fileOpened, this, &MainWindow::openFile);
    }
    split->setSizes({1, 1});
    setCentralWidget(split);

    // Toolbar: the actions Dolphin users know, with the theme's icons; text
    // beside icons follows the desktop's toolbar style.
    auto *tb = addToolBar(tr("Main Toolbar"));
    tb->setObjectName(QStringLiteral("main-toolbar"));
    tb->setMovable(false);
    tb->setToolButtonStyle(Qt::ToolButtonFollowStyle);
    auto act = [this, tb](const char *icon, const QString &text, const QKeySequence &key, auto fn) {
        QAction *a = tb->addAction(QIcon::fromTheme(QString::fromLatin1(icon)), text);
        a->setShortcut(key);
        connect(a, &QAction::triggered, this, fn);
        return a;
    };
    act("go-previous", tr("Back"), QKeySequence::Back, [this] { if (auto *t = activeTab()) t->back(); });
    act("go-next", tr("Forward"), QKeySequence::Forward, [this] { if (auto *t = activeTab()) t->forward(); });
    act("go-up", tr("Up"), QKeySequence(Qt::ALT | Qt::Key_Up), [this] { if (auto *t = activeTab()) t->up(); });
    act("view-refresh", tr("Reload"), QKeySequence::Refresh, [this] { if (auto *t = activeTab()) t->reload(); });
    tb->addSeparator();
    act("tab-new", tr("New Tab"), QKeySequence::AddTab, [this] {
        if (auto *t = activeTab())
            m_active->openTab(t->encoded());
    });
    act("network-connect", tr("Connect"), QKeySequence(Qt::CTRL | Qt::Key_K), [this] { connectDialog(m_active); });

    auto *spacer = new QWidget(tb);
    spacer->setSizePolicy(QSizePolicy::Expanding, QSizePolicy::Preferred);
    tb->addWidget(spacer);

    // The main menu, as Dolphin's hamburger.
    auto *menu = new QMenu(this);
    m_hidden = menu->addAction(QIcon::fromTheme(QStringLiteral("view-hidden")), tr("Show Hidden Files"));
    m_hidden->setCheckable(true);
    m_hidden->setChecked(shellship_setting_bool("show-hidden"));
    m_hidden->setShortcut(QKeySequence(Qt::CTRL | Qt::Key_H));
    addAction(m_hidden);
    connect(m_hidden, &QAction::toggled, this, [this](bool on) {
        shellship_set_setting_bool("show-hidden", on);
        for (Pane *p : m_panes)
            p->setShowHidden(on);
    });
    menu->addSeparator();
    QAction *closeTab = menu->addAction(QIcon::fromTheme(QStringLiteral("tab-close")), tr("Close Tab"));
    closeTab->setShortcut(QKeySequence::Close);
    addAction(closeTab);
    connect(closeTab, &QAction::triggered, this, [this] {
        if (m_active)
            m_active->closeCurrent();
    });
    QAction *quit = menu->addAction(QIcon::fromTheme(QStringLiteral("application-exit")), tr("Quit"));
    quit->setShortcut(QKeySequence::Quit);
    addAction(quit);
    connect(quit, &QAction::triggered, this, &QWidget::close);
    auto *menuButton = new QToolButton(tb);
    menuButton->setIcon(QIcon::fromTheme(QStringLiteral("application-menu")));
    menuButton->setToolTip(tr("Menu"));
    menuButton->setPopupMode(QToolButton::InstantPopup);
    menuButton->setMenu(menu);
    menuButton->setAutoRaise(true);
    tb->addWidget(menuButton);

    // Tabs: locations from the command line in the left pane, home elsewhere.
    if (open.isEmpty())
        m_panes[0]->openTab(QString());
    for (const QString &enc : open)
        m_panes[0]->openTab(enc);
    m_panes[1]->openTab(QString());
    activate(m_panes[0]);
}

TabView *MainWindow::activeTab() const { return m_active ? m_active->current() : nullptr; }

void MainWindow::activate(Pane *pane) {
    if (m_active == pane)
        return;
    m_active = pane;
    for (Pane *p : m_panes)
        p->setActive(p == pane);
}

// Connect to Server (Ctrl+K): an alias from ~/.ssh/config, a host or
// user@host, optional port and folder; opens in a new tab of `pane`.
void MainWindow::connectDialog(Pane *pane) {
    if (!pane)
        pane = m_panes[0];
    QDialog d(this);
    d.setWindowTitle(tr("Connect to Server"));
    auto *layout = new QVBoxLayout(&d);
    auto *intro = new QLabel(tr("ShellShip connects with your OpenSSH setup: ~/.ssh/config, keys, agent, jump hosts and known_hosts all apply."), &d);
    intro->setWordWrap(true);
    layout->addWidget(intro);
    auto *form = new QFormLayout();
    form->setFieldGrowthPolicy(QFormLayout::AllNonFixedFieldsGrow);
    auto *server = new QComboBox(&d);
    server->setEditable(true);
    server->addItems(take(shellship_servers()).split(QLatin1Char('\n'), Qt::SkipEmptyParts));
    server->setCurrentText(QString());
    server->lineEdit()->setPlaceholderText(tr("alias, host or user@host"));
    auto *port = new QLineEdit(&d);
    port->setPlaceholderText(tr("optional"));
    auto *folder = new QLineEdit(&d);
    folder->setPlaceholderText(tr("optional, default: login folder"));
    form->addRow(tr("&Server:"), server);
    form->addRow(tr("&Port:"), port);
    form->addRow(tr("&Folder:"), folder);
    layout->addLayout(form);
    auto *error = new QLabel(&d);
    error->setWordWrap(true);
    QPalette ep = error->palette();
    ep.setColor(QPalette::WindowText, QColor(0xda, 0x44, 0x53));
    error->setPalette(ep);
    error->hide();
    layout->addWidget(error);
    auto *buttons = new QDialogButtonBox(QDialogButtonBox::Cancel, &d);
    QPushButton *go = buttons->addButton(tr("Connect"), QDialogButtonBox::AcceptRole);
    go->setIcon(QIcon::fromTheme(QStringLiteral("network-connect")));
    go->setDefault(true);
    layout->addWidget(buttons);
    connect(buttons, &QDialogButtonBox::rejected, &d, &QDialog::reject);
    QString target;
    connect(buttons, &QDialogButtonBox::accepted, &d, [&] {
        char *err = nullptr;
        const QString enc = take(shellship_server_location(server->currentText().toUtf8().constData(), port->text().toUtf8().constData(),
                                                       folder->text().toUtf8().constData(), &err));
        if (enc.isEmpty()) {
            error->setText(take(err));
            error->show();
            return;
        }
        target = enc;
        d.accept();
    });
    d.resize(520, d.sizeHint().height());
    if (d.exec() == QDialog::Accepted && !target.isEmpty()) {
        activate(pane);
        pane->openTab(target);
    }
}

void MainWindow::openFile(const QString &encoded) {
    // Local files open with the desktop's default application. (Editing server
    // files with upload on save comes with shellship_model::edit in the next step.)
    if (encoded.startsWith(QLatin1String("local|"))) {
        QDesktopServices::openUrl(QUrl::fromLocalFile(encoded.mid(6)));
        return;
    }
    QMessageBox::information(this, tr("Not Yet"), tr("Opening server files is not in the Qt version yet; use the GTK version for now."));
}

void MainWindow::closeEvent(QCloseEvent *event) {
    shellship_shutdown();
    QMainWindow::closeEvent(event);
}
