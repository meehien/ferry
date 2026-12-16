#include "mainwindow.h"

#include <QAction>
#include <QActionGroup>
#include <QApplication>
#include <QClipboard>
#include <QCloseEvent>
#include <QComboBox>
#include <QDialog>
#include <QDir>
#include <QDialogButtonBox>
#include <QFormLayout>
#include <QLabel>
#include <QLineEdit>
#include <QMenu>
#include <QMessageBox>
#include <QPushButton>
#include <QShortcut>
#include <QSplitter>
#include <QStatusBar>
#include <QTimer>
#include <QToolBar>
#include <QToolButton>
#include <QVBoxLayout>

#include <algorithm>

#include "bridge.h"
#include "dialogs.h"
#include "keyswindow.h"
#include "syncdialog.h"
#include "pane.h"
#include "quickopen.h"
#include "settingsdialog.h"
#include "sidebar.h"
#include "tabview.h"
#include "transfers.h"

namespace {
QByteArray utf8(const QString &s) { return s.toUtf8(); }
}

MainWindow::MainWindow(const QStringList &open, QWidget *parent) : QMainWindow(parent) {
    setWindowTitle(QStringLiteral("ShellShip"));
    setWindowIcon(QIcon::fromTheme(QStringLiteral("io.github.meehien.ShellShip"), QIcon::fromTheme(QStringLiteral("folder-remote"))));
    resize(1280, 800);

    // Sidebar | panes, over the transfers panel.
    m_vertical = new QSplitter(Qt::Vertical, this);
    auto *horizontal = new QSplitter(Qt::Horizontal, m_vertical);
    horizontal->setChildrenCollapsible(false);
    m_sidebar = new Sidebar(horizontal);
    m_sidebar->hide();
    connect(m_sidebar, &Sidebar::openRequested, this, &MainWindow::openHere);
    connect(m_sidebar, &Sidebar::tagRequested, this, &MainWindow::filterTag);
    auto *panes = new QSplitter(Qt::Horizontal, horizontal);
    panes->setChildrenCollapsible(false);
    for (int i = 0; i < 2; ++i) {
        m_panes[i] = new Pane(panes);
        panes->addWidget(m_panes[i]);
        connect(m_panes[i], &Pane::activated, this, &MainWindow::activate);
        connect(m_panes[i], &Pane::connectRequested, this, &MainWindow::connectDialog);
        connect(m_panes[i], &Pane::fileOpened, this, [this](const QString &enc) { openFile(enc, shellship_double_click_edits()); });
        connect(m_panes[i], &Pane::tabCreated, this, &MainWindow::watchTab);
    }
    panes->setSizes({1, 1});
    horizontal->setStretchFactor(1, 1);
    m_transfers = new TransfersPanel(m_vertical);
    m_transfers->hide();
    m_vertical->setStretchFactor(0, 1);
    setCentralWidget(m_vertical);

    m_transfersButton = new QToolButton(this);
    m_transfersButton->setAutoRaise(true);
    m_transfersButton->setToolButtonStyle(Qt::ToolButtonTextBesideIcon);
    m_transfersButton->setIcon(QIcon::fromTheme(QStringLiteral("folder-download")));
    m_transfersButton->setText(tr("No transfers"));
    statusBar()->addPermanentWidget(m_transfersButton);
    connect(m_transfers, &TransfersPanel::summaryChanged, this, [this](const QString &summary, int percent) {
        QString text = summary.isEmpty() ? tr("No transfers") : summary;
        if (!summary.isEmpty() && percent >= 0)
            text += QStringLiteral(" · %1%").arg(percent);
        m_transfersButton->setText(text);
    });

    buildActions();
    buildToolbar();
    connect(m_transfersButton, &QToolButton::clicked, m_transfersAction, &QAction::trigger);
    restoreSession(open);
}

Pane *MainWindow::otherPane() const { return m_active == m_panes[0] ? m_panes[1] : m_panes[0]; }
TabView *MainWindow::activeTab() const { return m_active ? m_active->current() : nullptr; }

void MainWindow::toast(const QString &text) { statusBar()->showMessage(text, 6000); }

void MainWindow::jobsChanged() { m_transfers->update(); }

void MainWindow::folderChanged(const QString &encoded) {
    for (TabView *t : TabView::all())
        if (t->encoded() == encoded)
            t->refresh();
}

void MainWindow::buildActions() {
    auto act = [this](const char *icon, const QString &text, const QList<QKeySequence> &keys, auto fn) {
        auto *a = new QAction(QIcon::fromTheme(QString::fromLatin1(icon)), text, this);
        a->setShortcuts(keys);
        a->setShortcutContext(Qt::WindowShortcut);
        connect(a, &QAction::triggered, this, fn);
        addAction(a);
        return a;
    };
    act("edit-copy", tr("Copy to Other Pane"), {Qt::Key_F5}, [this] { copyToOther(false); })->setObjectName(QStringLiteral("copy"));
    act("edit-cut", tr("Move to Other Pane"), {Qt::Key_F6}, [this] { copyToOther(true); })->setObjectName(QStringLiteral("move"));
    act("folder-new", tr("New Folder…"), {Qt::Key_F7}, [this] { newFolder(); })->setObjectName(QStringLiteral("new-folder"));
    act("edit-delete", tr("Delete"), {Qt::Key_F8, Qt::Key_Delete}, [this] { deleteSelection(false); })->setObjectName(QStringLiteral("delete"));
    act("edit-delete-shred", tr("Delete Permanently"), {QKeySequence(Qt::SHIFT | Qt::Key_Delete)}, [this] { deleteSelection(true); })->setObjectName(QStringLiteral("delete-permanently"));
    act("edit-rename", tr("Rename…"), {Qt::Key_F2}, [this] { renameSelection(); })->setObjectName(QStringLiteral("rename"));
    act("document-edit", tr("Edit"), {Qt::Key_F4}, [this] { openSelection(true); })->setObjectName(QStringLiteral("edit"));
    act("document-open", tr("Open with Default Application"), {}, [this] { openSelection(false); })->setObjectName(QStringLiteral("open-default"));
    act("search", tr("Quick Open…"), {QKeySequence(Qt::CTRL | Qt::Key_P)}, [this] { quickOpen(); })->setObjectName(QStringLiteral("quick-open"));
    act("configure", tr("Settings…"), {QKeySequence::Preferences, QKeySequence(Qt::CTRL | Qt::Key_Comma)}, [this] { showSettings(); })->setObjectName(QStringLiteral("settings"));
    act("utilities-terminal", tr("Terminal"), {QKeySequence(Qt::CTRL | Qt::ALT | Qt::Key_T)}, [this] { openTerminal(); })->setObjectName(QStringLiteral("terminal"));
    act("vscode", tr("Open in VS Code"), {}, [this] { openVsCode(); })->setObjectName(QStringLiteral("vscode"));
    act("bookmark-new", tr("Add to Favorites"), {QKeySequence(Qt::CTRL | Qt::Key_D)}, [this] { toggleFavorite(); })->setObjectName(QStringLiteral("favorite"));
    act("edit-select-all", tr("Select All"), {QKeySequence::SelectAll}, [this] { if (auto *t = activeTab()) t->selectAll(); });
    act("tab-new", tr("New Tab"), {QKeySequence(Qt::CTRL | Qt::Key_T)}, [this] { if (auto *t = activeTab()) m_active->openTab(t->encoded()); })->setObjectName(QStringLiteral("new-tab"));
    act("tab-close", tr("Close Tab"), {QKeySequence::Close}, [this] { if (m_active) m_active->closeCurrent(); });
    act("go-previous", tr("Back"), {QKeySequence::Back}, [this] { if (auto *t = activeTab()) t->back(); })->setObjectName(QStringLiteral("back"));
    act("go-next", tr("Forward"), {QKeySequence::Forward}, [this] { if (auto *t = activeTab()) t->forward(); })->setObjectName(QStringLiteral("forward"));
    act("go-up", tr("Up"), {QKeySequence(Qt::ALT | Qt::Key_Up)}, [this] { if (auto *t = activeTab()) t->up(); })->setObjectName(QStringLiteral("up"));
    act("view-refresh", tr("Reload"), {QKeySequence(Qt::CTRL | Qt::Key_R)}, [this] { if (auto *t = activeTab()) t->reload(); })->setObjectName(QStringLiteral("reload"));
    act("network-connect", tr("Connect…"), {QKeySequence(Qt::CTRL | Qt::Key_K)}, [this] { connectDialog(m_active); })->setObjectName(QStringLiteral("connect"));
    act("go-home", tr("Home"), {QKeySequence(Qt::ALT | Qt::Key_Home)}, [this] { if (auto *t = activeTab()) t->navigate(QStringLiteral("local|") + QDir::homePath()); })->setObjectName(QStringLiteral("home"));
    act("edit-copy-path", tr("Copy Path"), {QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_C)}, [this] { copyPath(); })->setObjectName(QStringLiteral("copy-path"));
    act("application-exit", tr("Quit"), {QKeySequence::Quit}, [this] { close(); })->setObjectName(QStringLiteral("quit"));
    act("document-properties", tr("Get Info"), {QKeySequence(Qt::CTRL | Qt::Key_I)}, [this] { getInfo(); })->setObjectName(QStringLiteral("info"));
    act("document-preview", tr("Preview"), {Qt::Key_Space}, [this] { preview(); })->setObjectName(QStringLiteral("preview"));
    act("folder-sync", tr("Compare and Sync…"), {QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_Y)}, [this] { compareAndSync(); })->setObjectName(QStringLiteral("sync"));
    act("dialog-password", tr("SSH Keys…"), {QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_K)}, [this] { sshKeys(); })->setObjectName(QStringLiteral("ssh-keys"));
    act("project-development", tr("Workspaces…"), {QKeySequence(Qt::CTRL | Qt::ALT | Qt::Key_W)}, [this] { workspaces(); })->setObjectName(QStringLiteral("workspaces"));
    act("edit-select", tr("Quick Select…"), {QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_S)}, [this] { if (auto *t = activeTab()) quickSelect(t, this); })->setObjectName(QStringLiteral("quick-select"));
    act("character-set", tr("File Name Encoding…"), {}, [this] { encoding(); })->setObjectName(QStringLiteral("encoding"));
    act("help-keyboard-shortcuts", tr("Keyboard Shortcuts"), {QKeySequence(Qt::CTRL | Qt::Key_Question), QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_Question)}, [this] {
        auto *d = new ShortcutsDialog(actions(), this);
        d->setAttribute(Qt::WA_DeleteOnClose);
        d->open();
    })->setObjectName(QStringLiteral("shortcuts"));
    m_syncBrowsing = act("view-split-left-right", tr("Sync Browsing"), {QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_B)}, [] {});
    m_syncBrowsing->setCheckable(true);
    m_syncBrowsing->setObjectName(QStringLiteral("sync-browsing"));
    connect(m_syncBrowsing, &QAction::toggled, this, [this](bool on) { toast(on ? tr("Sync Browsing on: steps repeat in the other pane") : tr("Sync Browsing off")); });
    // Views: list, icons, columns (Ctrl+1/2/3), for every tab.
    auto *views = new QActionGroup(this);
    const struct { const char *icon; QString text; int key; TabView::ViewMode mode; const char *id; } modes[] = {
        {"view-list-details", tr("List"), Qt::Key_1, TabView::List, "list"},
        {"view-list-icons", tr("Icons"), Qt::Key_2, TabView::Icons, "icons"},
        {"view-file-columns", tr("Columns"), Qt::Key_3, TabView::Columns, "columns"},
    };
    const QString saved = take(shellship_setting("view-mode"));
    for (const auto &m : modes) {
        QAction *a = act(m.icon, m.text, {QKeySequence(Qt::CTRL | m.key)}, [] {});
        a->setCheckable(true);
        a->setObjectName(QStringLiteral("view-") + QString::fromLatin1(m.id));
        // Icon only beside the labelled actions.
        a->setPriority(QAction::LowPriority);
        views->addAction(a);
        const TabView::ViewMode mode = m.mode;
        const QString id = QString::fromLatin1(m.id);
        connect(a, &QAction::triggered, this, [this, mode, id] {
            m_viewMode = mode;
            shellship_set_setting("view-mode", id.toUtf8().constData());
            for (TabView *t : TabView::all())
                t->setViewMode(mode);
        });
        if (id == saved || (saved.isEmpty() && m.mode == TabView::List)) {
            a->setChecked(true);
            m_viewMode = m.mode;
        }
    }

    m_hidden = act("view-hidden", tr("Show Hidden Files"), {QKeySequence(Qt::CTRL | Qt::Key_H)}, [] {});
    m_hidden->setCheckable(true);
    m_hidden->setChecked(shellship_setting_bool("show-hidden"));
    connect(m_hidden, &QAction::toggled, this, [this](bool on) {
        shellship_set_setting_bool("show-hidden", on);
        for (Pane *p : m_panes)
            p->setShowHidden(on);
    });
    m_sidebarAction = act("sidebar-show", tr("Show Sidebar"), {Qt::Key_F9}, [] {});
    m_sidebarAction->setCheckable(true);
    connect(m_sidebarAction, &QAction::toggled, m_sidebar, &QWidget::setVisible);
    m_transfersAction = act("folder-download", tr("Show Transfers"), {QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_T)}, [] {});
    m_transfersAction->setCheckable(true);
    connect(m_transfersAction, &QAction::toggled, m_transfers, &QWidget::setVisible);

    // Tab switches panes, as in two-pane file managers.
    auto *tab = new QShortcut(QKeySequence(Qt::Key_Tab), this);
    connect(tab, &QShortcut::activated, this, [this] {
        activate(otherPane());
        if (TabView *t = activeTab())
            t->focusList();
    });
}

void MainWindow::buildToolbar() {
    auto *tb = addToolBar(tr("Main Toolbar"));
    tb->setObjectName(QStringLiteral("main-toolbar"));
    tb->setMovable(false);
    tb->setToolButtonStyle(Qt::ToolButtonFollowStyle);
    auto named = [this](const char *name) { return findChild<QAction *>(QString::fromLatin1(name)); };
    tb->addAction(named("back"));
    tb->addAction(named("forward"));
    tb->addAction(named("up"));
    tb->addAction(named("reload"));
    tb->addSeparator();
    // Favorites: places, servers, Add/Remove Current Folder, New Connection.
    auto *fav = new QToolButton(tb);
    fav->setIcon(QIcon::fromTheme(QStringLiteral("starred")));
    fav->setText(tr("Favorites"));
    fav->setToolTip(tr("Favorites"));
    fav->setPopupMode(QToolButton::InstantPopup);
    fav->setToolButtonStyle(Qt::ToolButtonFollowStyle);
    m_favorites = new QMenu(fav);
    connect(m_favorites, &QMenu::aboutToShow, this, &MainWindow::fillFavoritesMenu);
    fav->setMenu(m_favorites);
    tb->addWidget(fav);
    tb->addAction(named("connect"));
    tb->addAction(named("terminal"));
    tb->addAction(named("edit"));
    auto *spacer = new QWidget(tb);
    spacer->setSizePolicy(QSizePolicy::Expanding, QSizePolicy::Preferred);
    tb->addWidget(spacer);
    tb->addAction(named("view-list"));
    tb->addAction(named("view-icons"));
    tb->addAction(named("view-columns"));
    tb->addSeparator();
    tb->addAction(named("quick-open"));

    // The main menu, as Dolphin's hamburger.
    auto *menu = new QMenu(this);
    menu->addAction(named("new-tab"));
    menu->addAction(named("new-folder"));
    menu->addSeparator();
    menu->addAction(m_hidden);
    menu->addAction(m_sidebarAction);
    menu->addAction(m_transfersAction);
    menu->addSeparator();
    menu->addAction(named("vscode"));
    menu->addAction(named("ssh-keys"));
    menu->addAction(named("sync"));
    menu->addAction(named("workspaces"));
    menu->addAction(m_syncBrowsing);
    menu->addAction(named("quick-select"));
    menu->addAction(named("encoding"));
    menu->addSeparator();
    menu->addAction(named("shortcuts"));
    menu->addAction(named("settings"));
    menu->addSeparator();
    menu->addAction(named("quit"));
    auto *menuButton = new QToolButton(tb);
    menuButton->setIcon(QIcon::fromTheme(QStringLiteral("application-menu")));
    menuButton->setToolTip(tr("Menu"));
    menuButton->setPopupMode(QToolButton::InstantPopup);
    menuButton->setMenu(menu);
    menuButton->setAutoRaise(true);
    tb->addWidget(menuButton);
}

// Tabs from the last run (or the command line), else home in both panes.
void MainWindow::restoreSession(const QStringList &open) {
    for (int i = 0; i < 2; ++i) {
        uint32_t selected = 0;
        const QStringList tabs = open.isEmpty() || i == 1 ? take(shellship_session_tabs(i, &selected)).split(QLatin1Char('\n'), Qt::SkipEmptyParts) : QStringList();
        const QStringList list = (i == 0 && !open.isEmpty()) ? open : tabs;
        if (list.isEmpty())
            m_panes[i]->openTab(QString());
        for (const QString &enc : list)
            m_panes[i]->openTab(enc);
        if (open.isEmpty() && int(selected) < list.size())
            m_panes[i]->setCurrentTab(int(selected));
    }
    activate(m_panes[open.isEmpty() ? shellship_session_active() : 0]);
    QTimer::singleShot(0, this, [this] {
        if (TabView *t = activeTab())
            t->focusList();
    });
}

void MainWindow::saveSession() {
    shellship_save_session(utf8(m_panes[0]->tabLocations().join(QLatin1Char('\n'))).constData(), m_panes[0]->currentIndex(),
                       utf8(m_panes[1]->tabLocations().join(QLatin1Char('\n'))).constData(), m_panes[1]->currentIndex(), m_active == m_panes[1] ? 1 : 0);
}

void MainWindow::watchTab(TabView *view) {
    connect(view, &TabView::contextMenuRequested, this, [this, view](const QPoint &pos, bool onItem) { contextMenu(view, pos, onItem); });
    connect(view, &TabView::dropped, this, [this, view](const QString &payload, bool move) { dropOn(view, payload, move); });
    connect(view, &TabView::moved, this, [this, view](const QString &from, const QString &to) { mirror(view, from, to); });
    connect(view, &TabView::columnsChanged, this, &MainWindow::columnsChanged);
    view->setViewMode(m_viewMode);
}

void MainWindow::activate(Pane *pane) {
    if (m_active == pane)
        return;
    m_active = pane;
    for (Pane *p : m_panes)
        p->setActive(p == pane);
}

void MainWindow::openHere(const QString &encoded) {
    if (m_active)
        m_active->openLocation(encoded);
}

// ---- dialogs ------------------------------------------------------------------------------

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
        const QString enc = take(shellship_server_location(utf8(server->currentText()).constData(), utf8(port->text()).constData(), utf8(folder->text()).constData(), &err));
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

QString MainWindow::askName(TabView *view, const QString &title, const QString &button, const QString &initial, bool rename, bool selectStem) {
    QDialog d(this);
    d.setWindowTitle(title);
    auto *layout = new QVBoxLayout(&d);
    auto *heading = new QLabel(QStringLiteral("<b>%1</b>").arg(title.toHtmlEscaped()), &d);
    layout->addWidget(heading);
    auto *edit = new QLineEdit(initial, &d);
    layout->addWidget(edit);
    auto *note = new QLabel(&d);
    note->setEnabled(false);
    layout->addWidget(note);
    auto *buttons = new QDialogButtonBox(QDialogButtonBox::Cancel, &d);
    QPushButton *ok = buttons->addButton(button, QDialogButtonBox::AcceptRole);
    ok->setDefault(true);
    layout->addWidget(buttons);
    connect(buttons, &QDialogButtonBox::accepted, &d, &QDialog::accept);
    connect(buttons, &QDialogButtonBox::rejected, &d, &QDialog::reject);
    auto check = [&] {
        const QString t = edit->text();
        const QString problem = take(shellship_name_problem(view->id(), utf8(t).constData(), utf8(initial).constData(), rename));
        note->setText(t.isEmpty() ? QString() : problem);
        ok->setEnabled(problem.isEmpty() && !(rename && t.trimmed() == initial));
    };
    connect(edit, &QLineEdit::textChanged, &d, check);
    check();
    // The name without its extension, as Dolphin selects it.
    const qsizetype dot = initial.lastIndexOf(QLatin1Char('.'));
    edit->setSelection(0, selectStem && dot > 0 ? dot : initial.size());
    d.resize(420, d.sizeHint().height());
    if (d.exec() != QDialog::Accepted)
        return QString();
    return edit->text().trimmed();
}

void MainWindow::fillFavoritesMenu() {
    m_favorites->clear();
    for (const QString &line : take(shellship_places()).split(QLatin1Char('\n'), Qt::SkipEmptyParts)) {
        const QStringList f = line.split(QLatin1Char('\t'));
        if (f.size() < 5)
            continue;
        QString icon = f[2];
        icon.remove(QLatin1String("-symbolic"));
        QAction *a = m_favorites->addAction(QIcon::fromTheme(icon), f[0]);
        a->setToolTip(f[1]);
        const QString enc = f[3];
        connect(a, &QAction::triggered, this, [this, enc] { openHere(enc); });
    }
    m_favorites->addSeparator();
    TabView *t = activeTab();
    const bool fav = t && shellship_is_favorite(utf8(t->encoded()).constData());
    QAction *toggle = m_favorites->addAction(QIcon::fromTheme(fav ? QStringLiteral("bookmark-remove") : QStringLiteral("bookmark-new")),
                                             fav ? tr("Remove Current Folder from Favorites") : tr("Add Current Folder to Favorites"));
    connect(toggle, &QAction::triggered, this, &MainWindow::toggleFavorite);
    QAction *c = m_favorites->addAction(QIcon::fromTheme(QStringLiteral("network-connect")), tr("New Connection…"));
    connect(c, &QAction::triggered, this, [this] { connectDialog(m_active); });
}

void MainWindow::toggleFavorite() {
    TabView *t = activeTab();
    if (!t)
        return;
    const QByteArray enc = utf8(t->encoded());
    const bool on = !shellship_is_favorite(enc.constData());
    shellship_set_favorite(enc.constData(), on);
    toast(on ? tr("Added “%1” to Favorites").arg(t->display()) : tr("Removed “%1” from Favorites").arg(t->display()));
    if (m_sidebar->isVisible())
        m_sidebar->reload();
}

void MainWindow::quickOpen(const QString &initial) {
    TabView *a = activeTab();
    TabView *o = otherPane()->current();
    if (!a)
        return;
    auto *q = new QuickOpen(a->id(), o ? o->id() : 0, initial, this);
    q->setAttribute(Qt::WA_DeleteOnClose);
    connect(q, &QuickOpen::chosen, this, [this](const QString &enc, const QString &name) {
        TabView *t = activeTab();
        if (!t)
            return;
        if (name.isEmpty())
            m_active->openLocation(enc);
        else
            t->navigateSelecting(enc, name);
        t->focusList();
    });
    q->open();
}

void MainWindow::showSettings() {
    auto *d = new SettingsDialog(this);
    d->setAttribute(Qt::WA_DeleteOnClose);
    connect(d, &SettingsDialog::columnsChanged, this, &MainWindow::columnsChanged);
    connect(d, &SettingsDialog::browsingChanged, this, [this] {
        const bool hidden = shellship_setting_bool("show-hidden");
        const bool first = shellship_setting_bool("folders-first");
        m_hidden->blockSignals(true);
        m_hidden->setChecked(hidden);
        m_hidden->blockSignals(false);
        for (TabView *t : TabView::all()) {
            t->setShowHidden(hidden);
            t->setFoldersFirst(first);
            t->refresh();
        }
    });
    d->open();
}

// ---- files ---------------------------------------------------------------------------------

void MainWindow::openFile(const QString &encoded, bool editor) { shellship_open_file(utf8(encoded).constData(), editor); }

void MainWindow::openSelection(bool editor) {
    TabView *t = activeTab();
    if (!t)
        return;
    const QString dir = t->encoded();
    QString name;
    bool isDir = false;
    if (!t->singleSelection(&name, &isDir)) {
        toast(tr("Select one file"));
        return;
    }
    // The item's location: the folder's with the name appended (encoded
    // locations, local or remote, end with the path).
    const QString child = dir + (dir.endsWith(QLatin1Char('/')) ? QString() : QStringLiteral("/")) + name;
    if (isDir)
        t->navigate(child);
    else
        openFile(child, editor);
}

void MainWindow::copyToOther(bool move) {
    TabView *src = activeTab();
    TabView *dst = otherPane()->current();
    if (!src || !dst)
        return;
    const QVector<quint32> idx = src->selectedIndices();
    if (idx.isEmpty()) {
        toast(move ? tr("Select files or folders to move first") : tr("Select files or folders to copy first"));
        return;
    }
    uint64_t plan = 0;
    char *heading = nullptr;
    char *body = nullptr;
    const int r = shellship_transfer(src->id(), idx.constData(), idx.size(), dst->id(), move, &plan, &heading, &body);
    transferAnswer(r, plan, take(heading), take(body));
}

void MainWindow::dropOn(TabView *view, const QString &payload, bool move) {
    uint64_t plan = 0;
    char *heading = nullptr;
    char *body = nullptr;
    const int r = shellship_drop(view->id(), utf8(payload).constData(), move, &plan, &heading, &body);
    transferAnswer(r, plan, take(heading), take(body));
}

void MainWindow::transferAnswer(int result, quint64 plan, const QString &heading, const QString &body) {
    if (result == SHELLSHIP_TRANSFER_REFUSED) {
        toast(heading);
        return;
    }
    if (result != SHELLSHIP_TRANSFER_ASK)
        return;
    QMessageBox box(QMessageBox::Question, tr("Names Already Taken"), QStringLiteral("<b>%1</b>").arg(heading.toHtmlEscaped()), QMessageBox::NoButton, this);
    box.setInformativeText(body);
    QPushButton *replace = box.addButton(tr("Replace"), QMessageBox::DestructiveRole);
    QPushButton *keep = box.addButton(tr("Keep Both"), QMessageBox::AcceptRole);
    QPushButton *skip = box.addButton(tr("Skip"), QMessageBox::ActionRole);
    box.addButton(QMessageBox::Cancel);
    box.setDefaultButton(keep);
    box.exec();
    QAbstractButton *b = box.clickedButton();
    shellship_transfer_resolve(plan, b == skip ? 1 : b == keep ? 2 : b == replace ? 3 : 0);
}

void MainWindow::deleteSelection(bool permanent) {
    TabView *t = activeTab();
    if (!t)
        return;
    const QVector<quint32> idx = t->selectedIndices();
    if (idx.isEmpty())
        return;
    char *heading = nullptr;
    char *body = nullptr;
    char *button = nullptr;
    if (shellship_delete_question(t->id(), idx.constData(), idx.size(), permanent, &heading, &body, &button)) {
        QMessageBox box(QMessageBox::Warning, tr("Delete"), QStringLiteral("<b>%1</b>").arg(take(heading).toHtmlEscaped()), QMessageBox::NoButton, this);
        box.setInformativeText(take(body));
        QPushButton *go = box.addButton(take(button), QMessageBox::DestructiveRole);
        go->setIcon(QIcon::fromTheme(permanent || t->remote() ? QStringLiteral("edit-delete") : QStringLiteral("user-trash")));
        box.addButton(QMessageBox::Cancel);
        box.setDefaultButton(go);
        box.exec();
        if (box.clickedButton() != go)
            return;
    }
    shellship_delete(t->id(), idx.constData(), idx.size(), permanent);
}

void MainWindow::newFolder() {
    TabView *t = activeTab();
    if (!t)
        return;
    const QString suggestion = take(shellship_new_folder_name(t->id()));
    const QString name = askName(t, tr("New Folder"), tr("Create"), suggestion, false, false);
    if (!name.isEmpty())
        shellship_make_folder(t->id(), utf8(name).constData());
}

void MainWindow::renameSelection() {
    TabView *t = activeTab();
    if (!t)
        return;
    QString old;
    bool isDir = false;
    if (!t->singleSelection(&old, &isDir)) {
        toast(t->selectedIndices().isEmpty() ? tr("Select a file or folder to rename") : tr("Select one item to rename"));
        return;
    }
    const QString name = askName(t, tr("Rename “%1”").arg(old), tr("Rename"), old, true, !isDir);
    if (!name.isEmpty())
        shellship_rename(t->id(), utf8(old).constData(), utf8(name).constData());
}

void MainWindow::openTerminal() {
    if (TabView *t = activeTab()) {
        const QString err = take(shellship_open_terminal(utf8(t->encoded()).constData()));
        if (!err.isEmpty())
            toast(err);
    }
}

void MainWindow::openVsCode() {
    if (TabView *t = activeTab()) {
        const QString err = take(shellship_open_vscode(utf8(t->encoded()).constData()));
        if (!err.isEmpty())
            toast(err);
    }
}

void MainWindow::contextMenu(TabView *view, const QPoint &pos, bool onItem) {
    auto named = [this](const char *name) { return findChild<QAction *>(QString::fromLatin1(name)); };
    QMenu menu(this);
    if (onItem) {
        QString name;
        bool isDir = false;
        const bool one = view->singleSelection(&name, &isDir);
        if (one && !isDir) {
            menu.addAction(named("edit"));
            menu.addAction(named("open-default"));
            menu.addAction(named("preview"));
            menu.addSeparator();
        }
        menu.addAction(named("copy"));
        menu.addAction(named("move"));
        menu.addSeparator();
        if (one)
            menu.addAction(named("rename"));
        menu.addAction(named("delete"));
        if (!view->remote())
            menu.addAction(named("delete-permanently"));
        menu.addSeparator();
        menu.addAction(named("copy-path"));
        menu.addAction(named("info"));
        if (!view->remote()) {
            // Colour tags (local files: servers have no extended attributes over SFTP).
            QMenu *tags = menu.addMenu(QIcon::fromTheme(QStringLiteral("tag")), tr("Tags"));
            const QVector<FileItem> sel = view->selectedItems();
            for (const QString &line : take(shellship_tag_colours()).split(QLatin1Char('\n'), Qt::SkipEmptyParts)) {
                const QString id = line.section(QLatin1Char('\t'), 0, 0);
                QAction *a = tags->addAction(FileModel::tagDots({id}), line.section(QLatin1Char('\t'), 1));
                a->setCheckable(true);
                a->setChecked(!sel.isEmpty() && std::all_of(sel.begin(), sel.end(), [&id](const FileItem &f) { return f.tags.contains(id); }));
                connect(a, &QAction::triggered, this, [this, view, id] {
                    const QVector<quint32> idx = view->selectedIndices();
                    const QString err = take(shellship_toggle_tag(view->id(), idx.constData(), idx.size(), utf8(id).constData()));
                    if (!err.isEmpty())
                        toast(err);
                });
            }
        }
    } else {
        menu.addAction(named("new-folder"));
        menu.addSeparator();
        menu.addAction(named("terminal"));
        menu.addAction(named("vscode"));
        menu.addSeparator();
        menu.addAction(named("info"));
        menu.addSeparator();
        const bool fav = shellship_is_favorite(utf8(view->encoded()).constData());
        QAction *f = menu.addAction(QIcon::fromTheme(fav ? QStringLiteral("bookmark-remove") : QStringLiteral("bookmark-new")),
                                    fav ? tr("Remove from Favorites") : tr("Add to Favorites"));
        connect(f, &QAction::triggered, this, &MainWindow::toggleFavorite);
        menu.addAction(m_hidden);
        menu.addSeparator();
        menu.addAction(named("reload"));
    }
    menu.exec(pos);
}

void MainWindow::closeEvent(QCloseEvent *event) {
    if (!m_quitConfirmed && shellship_jobs_active() > 0 && shellship_setting_bool("confirm-quit")) {
        const auto answer = QMessageBox::question(this, tr("Quit ShellShip?"), tr("Transfers are still running or waiting. Quitting stops them."),
                                                  QMessageBox::Cancel | QMessageBox::Yes, QMessageBox::Cancel);
        if (answer != QMessageBox::Yes) {
            event->ignore();
            return;
        }
        m_quitConfirmed = true;
    }
    saveSession();
    shellship_shutdown();
    QMainWindow::closeEvent(event);
}

// The selected items' full paths (or the folder's), as text.
void MainWindow::copyPath() {
    TabView *t = activeTab();
    if (!t)
        return;
    const QString dir = t->display();
    QStringList paths;
    for (const QString &n : t->selectedNames())
        paths << dir + (dir.endsWith(QLatin1Char('/')) ? QString() : QStringLiteral("/")) + n;
    if (paths.isEmpty())
        paths << dir;
    QApplication::clipboard()->setText(paths.join(QLatin1Char('\n')));
    toast(paths.size() == 1 ? tr("Copied %1").arg(paths.first()) : tr("Copied %1 paths").arg(paths.size()));
}

void MainWindow::present() {
    if (isMinimized())
        showNormal();
    show();
    raise();
    activateWindow();
}

void MainWindow::openLocations(const QStringList &encoded) {
    for (const QString &enc : encoded)
        m_active->openTab(enc);
}

void MainWindow::showConnect() {
    // After the current event: a modal dialog inside a D-Bus call would block the reply.
    QTimer::singleShot(0, this, [this] { connectDialog(m_active); });
}

// ---- more windows ------------------------------------------------------------------------------

void MainWindow::getInfo() {
    TabView *t = activeTab();
    if (!t)
        return;
    auto *d = new InfoDialog(t, this);
    d->setAttribute(Qt::WA_DeleteOnClose);
    connect(d, &InfoDialog::applied, t, &TabView::refresh);
    d->open();
}

void MainWindow::preview() {
    TabView *t = activeTab();
    if (!t)
        return;
    for (const FileItem &f : t->selectedItems()) {
        if (f.isDir)
            continue;
        const QString file = take(shellship_location_join(utf8(t->encoded()).constData(), utf8(f.name).constData()));
        auto *d = new PreviewDialog(file, f, t->display(), this);
        d->setAttribute(Qt::WA_DeleteOnClose);
        d->open();
        return;
    }
    toast(tr("Select a file to preview"));
}

void MainWindow::compareAndSync() {
    TabView *l = m_panes[0]->current();
    TabView *r = m_panes[1]->current();
    if (!l || !r)
        return;
    auto *d = new SyncDialog(l->id(), r->id(), l->display(), r->display(), shellship_setting_bool("show-hidden"), this);
    d->setAttribute(Qt::WA_DeleteOnClose);
    connect(d, &SyncDialog::synced, this, [this] { m_transfersAction->setChecked(true); });
    d->open();
}

void MainWindow::sshKeys() {
    TabView *t = activeTab();
    auto *d = new KeysWindow(t && t->remote() ? t->device() : QString(), this);
    d->setAttribute(Qt::WA_DeleteOnClose);
    d->open();
}

void MainWindow::workspaces() {
    auto *d = new WorkspacesDialog(this);
    d->setAttribute(Qt::WA_DeleteOnClose);
    connect(d, &WorkspacesDialog::saveRequested, this, [this](const QString &name) {
        shellship_save_workspace(utf8(name).constData(), utf8(m_panes[0]->tabLocations().join(QLatin1Char('\n'))).constData(), m_panes[0]->currentIndex(),
                             utf8(m_panes[1]->tabLocations().join(QLatin1Char('\n'))).constData(), m_panes[1]->currentIndex(), m_active == m_panes[1] ? 1 : 0);
        toast(tr("Saved workspace “%1”").arg(name));
    });
    connect(d, &WorkspacesDialog::openRequested, this, &MainWindow::openWorkspace);
    d->open();
}

void MainWindow::openWorkspace(const QString &name) {
    uint32_t active = 0;
    for (int i = 0; i < 2; ++i) {
        uint32_t selected = 0;
        const QStringList tabs = take(shellship_workspace_tabs(utf8(name).constData(), i, &selected, &active)).split(QLatin1Char('\n'), Qt::SkipEmptyParts);
        if (tabs.isEmpty())
            continue;
        m_panes[i]->replaceTabs(tabs, int(selected));
    }
    activate(m_panes[active == 1 ? 1 : 0]);
    toast(tr("Opened workspace “%1”").arg(name));
}

void MainWindow::encoding() {
    TabView *t = activeTab();
    if (!t || !encodingDialog(t, this))
        return;
    // Reconnected: reload every tab on that server.
    for (TabView *o : TabView::all())
        if (shellship_same_server(t->id(), o->id()) || o == t)
            o->reload();
}

// Sync Browsing: a step into a subfolder, or up, in the active pane is
// repeated in the other pane.
void MainWindow::mirror(TabView *view, const QString &from, const QString &to) {
    if (!m_syncBrowsing->isChecked() || !m_active || !m_active->tabs().contains(view) || view != m_active->current())
        return;
    TabView *other = otherPane()->current();
    if (!other)
        return;
    const QString step = take(shellship_mirror_step(utf8(from).constData(), utf8(to).constData()));
    if (step.startsWith(QLatin1String("into\t"))) {
        const QString name = step.mid(5);
        if (other->allNames().contains(name))
            other->navigate(take(shellship_location_join(utf8(other->encoded()).constData(), utf8(name).constData())));
        else
            toast(tr("Sync Browsing: no “%1” in the other pane").arg(name));
    } else if (step == QLatin1String("up")) {
        const QString pair = take(shellship_location_parent(utf8(other->encoded()).constData()));
        if (!pair.isEmpty())
            other->navigateSelecting(pair.section(QLatin1Char('\t'), 0, 0), pair.section(QLatin1Char('\t'), 1));
    }
}

// Sidebar Tags: show only items with this tag in the active tab (again: all).
void MainWindow::filterTag(const QString &tag) {
    TabView *t = activeTab();
    if (!t)
        return;
    m_tag = m_tag == tag ? QString() : tag;
    t->setTag(m_tag);
    toast(m_tag.isEmpty() ? tr("Showing all items") : tr("Showing items tagged %1").arg(m_tag));
}

void MainWindow::columnsChanged() {
    for (TabView *t : TabView::all())
        t->applyColumns();
}
