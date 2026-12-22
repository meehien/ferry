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
#include <QMimeData>
#include <QMenuBar>
#include <QPushButton>
#include <QShortcut>
#include <QSplitter>
#include <QStatusBar>
#include <QTimer>
#include <QToolBar>
#include <QToolButton>
#include <QVBoxLayout>
#include <QWidgetAction>

#include <algorithm>
#include <utility>

#include "bridge.h"
#include "checksums.h"
#include "connectionwindow.h"
#include "hub.h"
#include "dialogs.h"
#include "keyswindow.h"
#include "logwindow.h"
#include "messagebox.h"
#include "optionrow.h"
#include "syncdialog.h"
#include "pane.h"
#include "quickopen.h"
#include "settingsdialog.h"
#include "sidebar.h"
#include "tabview.h"
#include "viewoptions.h"
#include "toolbar.h"
#include "toolwindow.h"
#include "transfers.h"

namespace {
QByteArray utf8(const QString &s) { return s.toUtf8(); }
}

MainWindow::MainWindow(const QStringList &open, QWidget *parent) : QMainWindow(parent) {
    setWindowTitle(QStringLiteral("ShellShip"));
    setWindowIcon(QIcon::fromTheme(QStringLiteral("io.github.meehien.ShellShip"), QIcon::fromTheme(QStringLiteral("folder-remote"))));
    // The size (and, on X11, the place) it had when last closed.
    {
        int32_t w = 1280, h = 800;
        bool maximized = false;
        const QByteArray geometry = QByteArray::fromBase64(take(shellship_window(&w, &h, &maximized)).toLatin1());
        if (geometry.isEmpty() || !restoreGeometry(geometry)) {
            resize(w, h);
            if (maximized)
                setWindowState(windowState() | Qt::WindowMaximized);
        }
    }

    // Sidebar | panes, over the transfers panel.
    m_vertical = new QSplitter(Qt::Vertical, this);
    auto *horizontal = new QSplitter(Qt::Horizontal, m_vertical);
    horizontal->setChildrenCollapsible(false);
    m_sidebar = new Sidebar(horizontal);
    m_sidebar->hide();
    connect(m_sidebar, &Sidebar::openRequested, this, &MainWindow::openHere);
    connect(m_sidebar, &Sidebar::editConnectionRequested, this, [this](const QString &label) { connectDialog(m_active, label); });
    connect(m_sidebar, &Sidebar::tagRequested, this, &MainWindow::filterTag);
    m_split = new QSplitter(Qt::Horizontal, horizontal);
    m_split->setChildrenCollapsible(false);
    for (int i = 0; i < 2; ++i) {
        m_panes[i] = new Pane(m_split);
        m_split->addWidget(m_panes[i]);
        connect(m_panes[i], &Pane::activated, this, &MainWindow::activate);
        connect(m_panes[i], &Pane::connectRequested, this, [this](Pane *p) { connectDialog(p); });
        connect(m_panes[i], &Pane::fileOpened, this, [this](const QString &enc) { openFile(enc, shellship_double_click_edits()); });
        connect(m_panes[i], &Pane::tabCreated, this, &MainWindow::watchTab);
        connect(m_panes[i], &Pane::tabShown, this, [this] {
            showView();
            markDifferences();
        });
        connect(m_panes[i], &Pane::tabMenuRequested, this, &MainWindow::tabMenu);
        connect(m_panes[i], &Pane::message, this, &MainWindow::toast);
    }
    m_split->setSizes({1, 1});
    // The divider snaps to the middle when dragged near it.
    connect(m_split, &QSplitter::splitterMoved, this, [this](int pos, int) {
        const int total = (m_split->orientation() == Qt::Horizontal ? m_split->width() : m_split->height()) - m_split->handleWidth();
        if (std::abs(pos - total / 2) < 28 && pos != total / 2)
            m_split->setSizes({total / 2, total - total / 2});
    });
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
    arrange();
    // The last run left some.
    if (shellship_job_count() > 0) {
        m_transfersAction->setChecked(true);
        m_transfers->update();
    }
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
    act("edit-copy", tr("Copy With Options…"), {QKeySequence(Qt::SHIFT | Qt::Key_F5)}, [this] { copyWithOptions(); })->setObjectName(QStringLiteral("copy-with-options"));
    act("edit-cut", tr("Move to Other Pane"), {Qt::Key_F6}, [this] { copyToOther(true); })->setObjectName(QStringLiteral("move"));
    act("folder-new", tr("New Folder…"), {Qt::Key_F7}, [this] { create(NewFolder); })->setObjectName(QStringLiteral("new-folder"));
    act("document-new", tr("New File…"), {QKeySequence(Qt::SHIFT | Qt::Key_F7)}, [this] { create(NewFile); })->setObjectName(QStringLiteral("new-file"));
    act("folder-new", tr("New Folder With Selection…"), {QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_N)}, [this] { create(FolderWith); })->setObjectName(QStringLiteral("new-folder-with"));
    act("insert-link", tr("New Symbolic Link…"), {}, [this] { newLink(); })->setObjectName(QStringLiteral("new-link"));
    act("edit-link", tr("Change Target of Link…"), {}, [this] { changeLink(); })->setObjectName(QStringLiteral("change-link"));
    act("go-jump", tr("Show Original"), {}, [this] { showOriginal(); })->setObjectName(QStringLiteral("show-original"));
    act("edit-find", tr("Find…"), {QKeySequence(Qt::CTRL | Qt::Key_F)}, [this] { find(); })->setObjectName(QStringLiteral("find"));
    act("kompare", tr("Compare Files"), {}, [this] { compareFiles(); })->setObjectName(QStringLiteral("compare"));
    act("archive-insert", tr("Compress…"), {}, [this] { compressSelection(); })->setObjectName(QStringLiteral("compress"));
    act("archive-extract", tr("Extract Here"), {}, [this] { extractSelection(); })->setObjectName(QStringLiteral("extract"));
    // Text fields have these keys for themselves while they have the focus.
    act("edit-cut", tr("Cut"), {QKeySequence::Cut}, [this] { toClipboard(true); })->setObjectName(QStringLiteral("clipboard-cut"));
    act("edit-copy", tr("Copy"), {QKeySequence::Copy}, [this] { toClipboard(false); })->setObjectName(QStringLiteral("clipboard-copy"));
    act("edit-paste", tr("Paste"), {QKeySequence::Paste}, [this] { paste(); })->setObjectName(QStringLiteral("clipboard-paste"));
    act("edit-copy", tr("Copy Name"), {}, [this] { copyText(false); })->setObjectName(QStringLiteral("copy-name"));
    act("edit-copy", tr("Copy URL"), {}, [this] { copyText(true); })->setObjectName(QStringLiteral("copy-url"));
    act("edit-copy", tr("Copy To…"), {QKeySequence(Qt::CTRL | Qt::Key_F5)}, [this] { copyTo(false); })->setObjectName(QStringLiteral("copy-to"));
    act("edit-cut", tr("Move To…"), {QKeySequence(Qt::CTRL | Qt::Key_F6)}, [this] { copyTo(true); })->setObjectName(QStringLiteral("move-to"));
    act("edit-delete", tr("Delete"), {Qt::Key_F8, Qt::Key_Delete}, [this] { deleteSelection(false); })->setObjectName(QStringLiteral("delete"));
    act("edit-delete-shred", tr("Delete Permanently"), {QKeySequence(Qt::SHIFT | Qt::Key_Delete)}, [this] { deleteSelection(true); })->setObjectName(QStringLiteral("delete-permanently"));
    act("edit-rename", tr("Rename…"), {Qt::Key_F2}, [this] { renameSelection(); })->setObjectName(QStringLiteral("rename"));
    act("edit-duplicate", tr("Duplicate"), {QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_D)}, [this] { duplicateSelection(); })->setObjectName(QStringLiteral("duplicate"));
    act("document-edit", tr("Edit"), {Qt::Key_F4}, [this] { openSelection(true); })->setObjectName(QStringLiteral("edit"));
    act("document-open", tr("Open with Default Application"), {}, [this] { openSelection(false); })->setObjectName(QStringLiteral("open-default"));
    act("document-open", tr("Open With…"), {}, [this] { openWith(); })->setObjectName(QStringLiteral("open-with"));
    act("tab-new", tr("Open in New Tab"), {QKeySequence(Qt::CTRL | Qt::Key_Return), QKeySequence(Qt::CTRL | Qt::Key_Enter)}, [this] {
        for (const QString &enc : chosenFolders())
            m_active->openTab(enc);
    })->setObjectName(QStringLiteral("open-in-new-tab"));
    act("view-split-left-right", tr("Open in the Other Pane"), {QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_O)}, [this] { openInOther(); })->setObjectName(QStringLiteral("open-in-other"));
    act("search", tr("Quick Open…"), {QKeySequence(Qt::CTRL | Qt::Key_P)}, [this] { quickOpen(); })->setObjectName(QStringLiteral("quick-open"));
    act("configure", tr("Settings…"), {QKeySequence::Preferences, QKeySequence(Qt::CTRL | Qt::Key_Comma)}, [this] { showSettings(); })->setObjectName(QStringLiteral("settings"));
    act("utilities-terminal", tr("Terminal"), {QKeySequence(Qt::CTRL | Qt::ALT | Qt::Key_T)}, [this] { openTerminal(); })->setObjectName(QStringLiteral("terminal"));
    act("vscode", tr("Open in VS Code"), {}, [this] { openVsCode(); })->setObjectName(QStringLiteral("vscode"));
    // VS Code's own icon where installed (its packages name it differently), else a code icon.
    findChild<QAction *>(QStringLiteral("vscode"))->setIcon([] {
        for (const char *name : {"vscode", "visual-studio-code", "com.visualstudio.code", "code-oss"})
            if (QIcon::hasThemeIcon(QString::fromLatin1(name)))
                return QIcon::fromTheme(QString::fromLatin1(name));
        return QIcon::fromTheme(QStringLiteral("code-context"));
    }());
    act("bookmark-new", tr("Add to Favorites"), {QKeySequence(Qt::CTRL | Qt::Key_D)}, [this] { toggleFavorite(); })->setObjectName(QStringLiteral("favorite"));
    act("edit-select-all", tr("Select All"), {QKeySequence::SelectAll}, [this] { if (auto *t = activeTab()) t->selectAll(); })->setObjectName(QStringLiteral("select-all"));
    act("edit-select-invert", tr("Invert Selection"), {QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_A)}, [this] { if (auto *t = activeTab()) t->invertSelection(); })->setObjectName(QStringLiteral("select-invert"));
    act("view-filter", tr("Filter Names"), {QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_F)}, [this] { if (auto *t = activeTab()) t->toggleFilter(); })->setObjectName(QStringLiteral("filter"));
    act("tab-new", tr("New Tab"), {QKeySequence(Qt::CTRL | Qt::Key_T)}, [this] { if (auto *t = activeTab()) m_active->openTab(t->encoded()); })->setObjectName(QStringLiteral("new-tab"));
    act("tab-close", tr("Close Tab"), {QKeySequence::Close}, [this] { if (m_active) m_active->closeCurrent(); })->setObjectName(QStringLiteral("close-tab"));
    act("tab-close-other", tr("Close Other Tabs"), {}, [this] { if (m_active) m_active->closeOthers(); })->setObjectName(QStringLiteral("close-other-tabs"));
    act("tab-duplicate", tr("Duplicate Tab"), {}, [this] { if (auto *t = activeTab()) m_active->openTab(take(shellship_tab_copy(t->id()))); })->setObjectName(QStringLiteral("duplicate-tab"));
    act("configure", tr("Tab Options…"), {}, [this] {
        if (auto *t = activeTab()) {
            shellship_tool_tab_options(t->id());
            showTool();
        }
    })->setObjectName(QStringLiteral("tab-options"));
    act("go-previous", tr("Back"), {QKeySequence::Back}, [this] { if (auto *t = activeTab()) t->back(); })->setObjectName(QStringLiteral("back"));
    act("go-next", tr("Forward"), {QKeySequence::Forward}, [this] { if (auto *t = activeTab()) t->forward(); })->setObjectName(QStringLiteral("forward"));
    act("go-up", tr("Up"), {QKeySequence(Qt::ALT | Qt::Key_Up)}, [this] { if (auto *t = activeTab()) t->up(); })->setObjectName(QStringLiteral("up"));
    act("view-refresh", tr("Reload"), {QKeySequence(Qt::CTRL | Qt::Key_R)}, [this] { if (auto *t = activeTab()) t->reload(); })->setObjectName(QStringLiteral("reload"));
    act("network-connect", tr("Connect…"), {QKeySequence(Qt::CTRL | Qt::Key_K)}, [this] { connectDialog(m_active); })->setObjectName(QStringLiteral("connect"));
    act("go-home", tr("Home"), {QKeySequence(Qt::ALT | Qt::Key_Home)}, [this] { if (auto *t = activeTab()) t->navigate(QStringLiteral("local|") + QDir::homePath()); })->setObjectName(QStringLiteral("home"));
    act("edit-copy-path", tr("Copy Path"), {QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_C)}, [this] { copyPath(); })->setObjectName(QStringLiteral("copy-path"));
    act("application-exit", tr("Quit"), {QKeySequence::Quit}, [this] { close(); })->setObjectName(QStringLiteral("quit"));
    act("document-properties", tr("Get Info"), {QKeySequence(Qt::CTRL | Qt::Key_I)}, [this] { getInfo(); })->setObjectName(QStringLiteral("info"));
    act("document-encrypt", tr("Checksums…"), {QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_I)}, [this] { checksums(); })->setObjectName(QStringLiteral("checksums"));
    act("document-preview", tr("Preview"), {Qt::Key_Space}, [this] { preview(); })->setObjectName(QStringLiteral("preview"));
    act("folder-sync", tr("Compare and Sync…"), {QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_Y)}, [this] { compareAndSync(); })->setObjectName(QStringLiteral("sync"));
    act("dialog-password", tr("SSH Keys…"), {QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_K)}, [this] { sshKeys(); })->setObjectName(QStringLiteral("ssh-keys"));
    act("project-development", tr("Workspaces…"), {QKeySequence(Qt::CTRL | Qt::ALT | Qt::Key_W)}, [this] { workspaces(); })->setObjectName(QStringLiteral("workspaces"));
    act("edit-select", tr("Quick Select…"), {QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_S)}, [this] { if (auto *t = activeTab()) quickSelect(t, this); })->setObjectName(QStringLiteral("quick-select"));
    act("network-server", tr("Connection Settings…"), {}, [this] { connectionSettings(); })->setObjectName(QStringLiteral("connection-settings"));
    act("help-about", tr("Server Information"), {}, [this] { serverInformation(); })->setObjectName(QStringLiteral("server-information"));
    act("view-list-text", tr("Log"), {QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_L)}, [this] { LogWindow::present(this); })->setObjectName(QStringLiteral("show-log"));
    act("help-keyboard-shortcuts", tr("Keyboard Shortcuts"), {QKeySequence(Qt::CTRL | Qt::Key_Question), QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_Question)}, [this] {
        auto *d = new ShortcutsDialog(actions(), this);
        d->setAttribute(Qt::WA_DeleteOnClose);
        d->open();
    })->setObjectName(QStringLiteral("shortcuts"));
    m_syncBrowsing = act("view-split-left-right", tr("Sync Browsing"), {QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_B)}, [] {});
    m_syncBrowsing->setCheckable(true);
    m_syncBrowsing->setObjectName(QStringLiteral("sync-browsing"));
    connect(m_syncBrowsing, &QAction::toggled, this, [this](bool on) { toast(on ? tr("Sync Browsing on: steps repeat in the other pane") : tr("Sync Browsing off")); });
    m_marking = act("vcs-diff", tr("Mark Differences"), {QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_M)}, [] {});
    m_marking->setCheckable(true);
    m_marking->setObjectName(QStringLiteral("mark-differences"));
    connect(m_marking, &QAction::toggled, this, [this](bool on) {
        if (!on)
            for (TabView *t : TabView::all())
                t->setMarks(nullptr);
        markDifferences();
    });
    act("object-flip-horizontal", tr("Swap Panes"), {QKeySequence(Qt::CTRL | Qt::Key_U)}, [this] { swapPanes(); })->setObjectName(QStringLiteral("swap-panes"));
    m_layouts = new QActionGroup(this);
    m_panesMenu = new QMenu(tr("Panes"), this);
    m_panesMenu->setIcon(QIcon::fromTheme(QStringLiteral("view-split-left-right")));
    for (const auto &[id, text] : {std::pair{"side", tr("Side by Side")}, std::pair{"stacked", tr("One Above the Other")}, std::pair{"one", tr("Only One")}}) {
        QAction *a = m_layouts->addAction(text);
        a->setCheckable(true);
        a->setData(QString::fromLatin1(id));
        connect(a, &QAction::triggered, this, [id] { shellship_set_setting("panes", id); });
    }
    m_panesMenu->addActions(m_layouts->actions());
    m_panesMenu->addSeparator();
    m_panesMenu->addAction(findChild<QAction *>(QStringLiteral("swap-panes")));
    m_panesMenu->addAction(m_marking);
    m_panesMenu->addAction(m_syncBrowsing);
    // Views: list, icons, columns (Ctrl+1/2/3).
    auto *views = new QActionGroup(this);
    const struct { const char *icon; QString text; int key; const char *id; } modes[] = {
        {"view-list-details", tr("List"), Qt::Key_1, "list"},
        {"view-list-icons", tr("Icons"), Qt::Key_2, "icons"},
        {"view-file-columns", tr("Columns"), Qt::Key_3, "columns"},
    };
    for (const auto &m : modes) {
        QAction *a = act(m.icon, m.text, {QKeySequence(Qt::CTRL | m.key)}, [] {});
        a->setCheckable(true);
        a->setObjectName(QStringLiteral("view-") + QString::fromLatin1(m.id));
        // Icon only beside the labelled actions.
        a->setPriority(QAction::LowPriority);
        views->addAction(a);
        m_viewActions << a;
        const char *id = m.id;
        a->setData(QString::fromLatin1(id));
        connect(a, &QAction::triggered, this, [this, id] {
            if (TabView *t = activeTab())
                shellship_view_set(t->id(), "view-mode", id);
        });
    }

    m_hidden = act("view-hidden", tr("Show Hidden Files"), {QKeySequence(Qt::CTRL | Qt::Key_H)}, [] {});
    m_hidden->setObjectName(QStringLiteral("show-hidden"));
    m_hidden->setCheckable(true);
    connect(m_hidden, &QAction::triggered, this, [this](bool on) {
        if (TabView *t = activeTab())
            shellship_view_set(t->id(), "show-hidden", on ? "true" : "false");
    });
    act("view-list-details", tr("View Options…"), {QKeySequence(Qt::CTRL | Qt::Key_J)}, [this] {
        if (TabView *t = activeTab()) {
            auto *d = new ViewOptions(t->id(), this);
            d->setAttribute(Qt::WA_DeleteOnClose);
            d->open();
        }
    })->setObjectName(QStringLiteral("view-options"));
    buildViewMenus();
    m_browsingTexts = browsingTexts();
    connect(Hub::instance(), &Hub::settingsChanged, this, &MainWindow::settingsChanged);
    m_sidebarAction = act("sidebar-show", tr("Show Sidebar"), {Qt::Key_F9}, [] {});
    m_sidebarAction->setObjectName(QStringLiteral("show-sidebar"));
    m_sidebarAction->setIcon(QIcon::fromTheme(QStringLiteral("sidebar-show"), QIcon::fromTheme(QStringLiteral("sidebar-expand-left"))));
    m_sidebarAction->setCheckable(true);
    connect(m_sidebarAction, &QAction::toggled, m_sidebar, &QWidget::setVisible);
    m_transfersAction = act("folder-download", tr("Show Transfers"), {QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_T)}, [] {});
    m_transfersAction->setObjectName(QStringLiteral("show-transfers"));
    m_transfersAction->setCheckable(true);
    connect(m_transfersAction, &QAction::toggled, m_transfers, &QWidget::setVisible);

    // The menu bar and the toolbar: shown or hidden, remembered. Ctrl+M as in
    // KDE applications; while either is hidden the file list's right-click
    // menu offers it back, so neither can be lost.
    const ToolLayout bars = ToolLayout::load();
    m_menuBarAction = act("show-menu", tr("Show Menu Bar"), {QKeySequence(Qt::CTRL | Qt::Key_M)}, [] {});
    m_menuBarAction->setObjectName(QStringLiteral("show-menu-bar"));
    m_menuBarAction->setCheckable(true);
    m_menuBarAction->setChecked(bars.menuBar);
    connect(m_menuBarAction, &QAction::toggled, this, [this](bool on) {
        shellship_toolbar_set("menu-bar", on ? "true" : "false");
        menuBar()->setVisible(on);
        if (!on)
            toast(tr("Menu bar hidden: Ctrl+M or ☰ › Show Menu Bar shows it again"));
        toolbarChanged();
    });
    m_toolbarAction = act("configure-toolbars", tr("Show Toolbar"), {}, [] {});
    m_toolbarAction->setObjectName(QStringLiteral("show-toolbar"));
    m_toolbarAction->setCheckable(true);
    m_toolbarAction->setChecked(bars.visible);
    connect(m_toolbarAction, &QAction::toggled, this, [this](bool on) {
        shellship_toolbar_set("visible", on ? "true" : "false");
        m_toolbar->setVisible(on);
        if (!on)
            toast(m_menuBarAction->isChecked() ? tr("Toolbar hidden: Settings › Show Toolbar shows it again")
                                               : tr("Toolbar hidden: right-click the file list, or Ctrl+M for the menu bar, to show it again"));
    });
    act("configure-toolbars", tr("Customize Toolbar…"), {}, [this] { customizeToolbar(); })->setObjectName(QStringLiteral("customize-toolbar"));
    act("system-run", tr("Edit Commands…"), {}, [this] { showSettings(QStringLiteral("commands")); })->setObjectName(QStringLiteral("edit-commands"));
    act("help-about", tr("About ShellShip"), {}, [this] {
        MessageBox box(QMessageBox::NoIcon, tr("About ShellShip"), tr("<h3>ShellShip</h3><p>A dual-pane SFTP and SCP file manager.</p><p>This window uses Qt %1; ShellShip also has a GTK version for other desktops.</p>")
                               .arg(QString::fromLatin1(qVersion())), QMessageBox::Ok, this);
        box.setTextFormat(Qt::RichText);
        box.setIconPixmap(windowIcon().pixmap(64));
        box.exec();
    })->setObjectName(QStringLiteral("about"));

    // The shortcuts so far are ShellShip's own: a command of the user's can't have them.
    QStringList taken;
    for (const QAction *a : actions())
        for (const QKeySequence &k : a->shortcuts())
            taken << k.toString(QKeySequence::PortableText) + QChar(0x1f) + QString(a->text()).remove(QLatin1Char('&'));
    shellship_shortcuts_taken(utf8(taken.join(QChar(0x1e))).constData());
    m_commands = new QMenu(tr("&Commands"), this);
    m_commands->setIcon(QIcon::fromTheme(QStringLiteral("system-run")));
    commandsChanged();

    // Tab switches panes, as in two-pane file managers.
    auto *tab = new QShortcut(QKeySequence(Qt::Key_Tab), this);
    connect(tab, &QShortcut::activated, this, [this] {
        activate(otherPane());
        if (TabView *t = activeTab())
            t->focusList();
    });
}

// The user's own commands: the menu and the actions, which have the shortcuts.
void MainWindow::commandsChanged() {
    m_commands->clear();
    qDeleteAll(m_ownCommands);
    m_ownCommands.clear();
    QList<QKeySequence> used;
    for (const QAction *a : actions())
        used += a->shortcuts();
    for (const QString &line : take(shellship_commands("commands")).split(QChar(0x1e), Qt::SkipEmptyParts)) {
        const QStringList f = line.split(QChar(0x1f));
        auto *a = new QAction(QIcon::fromTheme(QStringLiteral("system-run")), QString(f.value(1)).replace(QLatin1Char('&'), QLatin1String("&&")), this);
        const QByteArray id = utf8(f.value(0));
        a->setObjectName(QStringLiteral("command:") + f.value(0));
        // The GTK version has some other shortcuts: two actions with one would both stop working.
        const QKeySequence keys(f.value(3), QKeySequence::PortableText);
        if (!keys.isEmpty() && !used.contains(keys)) {
            a->setShortcut(keys);
            used << keys;
        }
        connect(a, &QAction::triggered, this, [this, id] {
            if (TabView *t = activeTab()) {
                const QVector<quint32> idx = t->selectedIndices();
                shellship_command_run(id.constData(), t->id(), idx.constData(), idx.size());
            }
        });
        addAction(a);
        m_commands->addAction(a);
        m_ownCommands << a;
    }
    if (!m_ownCommands.isEmpty())
        m_commands->addSeparator();
    m_commands->addAction(findChild<QAction *>(QStringLiteral("edit-commands")));
}

void MainWindow::buildToolbar() {
    m_toolbar = new QToolBar(tr("Main Toolbar"), this);
    m_toolbar->setObjectName(QStringLiteral("main-toolbar"));
    m_toolbar->setMovable(false);
    m_toolbar->setFloatable(false);
    // Our menu instead of Qt's "Main Toolbar" checkbox, which hid the toolbar
    // and the ☰ menu with it, with nothing left to bring them back.
    m_toolbar->setContextMenuPolicy(Qt::CustomContextMenu);
    connect(m_toolbar, &QWidget::customContextMenuRequested, this, [this](const QPoint &pos) {
        // The item under the pointer, if any: its button carries its id and place.
        QWidget *w = m_toolbar->childAt(pos);
        while (w && w != m_toolbar && !w->property("tbItem").isValid())
            w = w->parentWidget();
        QMenu *menu = w && w != m_toolbar ? toolbarMenu(w->property("tbItem").toString(), w->property("tbZone").toString(), w->property("tbIndex").toInt())
                                          : toolbarMenu();
        menu->setAttribute(Qt::WA_DeleteOnClose);
        menu->popup(m_toolbar->mapToGlobal(pos));
    });
    m_favorites = new QMenu(tr("&Favorites"), this);
    m_favorites->setIcon(QIcon::fromTheme(QStringLiteral("starred")));
    connect(m_favorites, &QMenu::aboutToShow, this, &MainWindow::fillFavoritesMenu);

    auto named = [this](const char *name) { return findChild<QAction *>(QString::fromLatin1(name)); };
    // The ☰ menu, as Dolphin's while its menu bar is hidden.
    m_appMenu = new QMenu(this);
    m_appMenu->addAction(named("new-tab"));
    m_appMenu->addAction(named("connect"));
    m_appMenu->addAction(named("new-folder"));
    m_appMenu->addSeparator();
    m_appMenu->addMenu(m_sortBy);
    m_appMenu->addMenu(m_groupBy);
    m_appMenu->addAction(m_hidden);
    m_appMenu->addAction(named("view-options"));
    m_appMenu->addAction(named("filter"));
    m_appMenu->addMenu(m_panesMenu);
    m_appMenu->addAction(m_sidebarAction);
    m_appMenu->addAction(m_transfersAction);
    m_appMenu->addSeparator();
    m_appMenu->addAction(named("vscode"));
    m_appMenu->addMenu(m_commands);
    m_appMenu->addAction(named("ssh-keys"));
    m_appMenu->addAction(named("sync"));
    m_appMenu->addAction(named("workspaces"));
    m_appMenu->addAction(named("quick-select"));
    m_appMenu->addAction(named("select-invert"));
    m_appMenu->addAction(named("connection-settings"));
    m_appMenu->addAction(named("server-information"));
    m_appMenu->addAction(named("show-log"));
    m_appMenu->addSeparator();
    m_appMenu->addAction(m_menuBarAction);
    m_appMenu->addAction(m_toolbarAction);
    m_appMenu->addAction(named("customize-toolbar"));
    m_appMenu->addAction(named("settings"));
    m_appMenu->addSeparator();
    m_appMenu->addAction(named("shortcuts"));
    m_appMenu->addAction(named("about"));
    m_appMenu->addSeparator();
    m_appMenu->addAction(named("quit"));

    buildMenuBar();
    rebuildToolbar();
}

// The menu bar, as in KDE applications (Ctrl+M shows or hides it). Plasma's
// title-bar menu button and global menu show these menus too.
void MainWindow::buildMenuBar() {
    auto named = [this](const char *name) { return findChild<QAction *>(QString::fromLatin1(name)); };
    QMenuBar *bar = menuBar();
    QMenu *file = bar->addMenu(tr("&File"));
    file->addAction(named("new-tab"));
    file->addAction(named("connect"));
    file->addAction(named("new-folder"));
    file->addAction(named("new-file"));
    file->addAction(named("new-folder-with"));
    file->addAction(named("new-link"));
    file->addSeparator();
    file->addAction(named("edit"));
    file->addAction(named("open-default"));
    file->addAction(named("open-with"));
    file->addAction(named("open-in-new-tab"));
    file->addAction(named("open-in-other"));
    file->addAction(named("preview"));
    file->addSeparator();
    file->addAction(named("rename"));
    file->addAction(named("duplicate"));
    file->addAction(named("delete"));
    file->addAction(named("delete-permanently"));
    file->addSeparator();
    file->addAction(named("info"));
    file->addAction(named("checksums"));
    file->addAction(named("compare"));
    file->addAction(named("compress"));
    file->addAction(named("extract"));
    file->addAction(named("show-original"));
    file->addSeparator();
    file->addAction(named("workspaces"));
    file->addSeparator();
    file->addAction(named("duplicate-tab"));
    file->addAction(named("tab-options"));
    file->addAction(named("close-tab"));
    file->addAction(named("close-other-tabs"));
    file->addAction(named("quit"));
    QMenu *edit = bar->addMenu(tr("&Edit"));
    edit->addAction(named("clipboard-cut"));
    edit->addAction(named("clipboard-copy"));
    edit->addAction(named("clipboard-paste"));
    copyAsText(edit);
    edit->addSeparator();
    edit->addAction(named("copy"));
    edit->addAction(named("copy-with-options"));
    edit->addAction(named("move"));
    edit->addAction(named("copy-to"));
    edit->addAction(named("move-to"));
    edit->addSeparator();
    edit->addAction(named("select-all"));
    edit->addAction(named("select-invert"));
    edit->addAction(named("quick-select"));
    edit->addAction(named("find"));
    QMenu *view = bar->addMenu(tr("&View"));
    for (QAction *a : m_viewActions)
        view->addAction(a);
    view->addSeparator();
    view->addMenu(m_sortBy);
    view->addMenu(m_groupBy);
    view->addAction(m_hidden);
    view->addAction(named("view-options"));
    view->addAction(named("filter"));
    view->addSeparator();
    view->addMenu(m_panesMenu);
    view->addAction(m_sidebarAction);
    view->addAction(m_transfersAction);
    view->addSeparator();
    view->addAction(named("reload"));
    QMenu *go = bar->addMenu(tr("&Go"));
    go->addAction(named("back"));
    go->addAction(named("forward"));
    go->addAction(named("up"));
    go->addAction(named("home"));
    go->addSeparator();
    go->addAction(named("quick-open"));
    go->addMenu(m_favorites);
    go->addAction(named("favorite"));
    QMenu *tools = bar->addMenu(tr("&Tools"));
    tools->addAction(named("terminal"));
    tools->addAction(named("vscode"));
    tools->addMenu(m_commands);
    tools->addSeparator();
    tools->addAction(named("sync"));
    tools->addSeparator();
    tools->addAction(named("ssh-keys"));
    tools->addAction(named("connection-settings"));
    tools->addAction(named("server-information"));
    tools->addAction(named("show-log"));
    QMenu *settings = bar->addMenu(tr("&Settings"));
    settings->addAction(m_menuBarAction);
    settings->addAction(m_toolbarAction);
    settings->addAction(named("customize-toolbar"));
    settings->addSeparator();
    settings->addAction(named("settings"));
    QMenu *help = bar->addMenu(tr("&Help"));
    help->addAction(named("shortcuts"));
    help->addAction(named("about"));
    // Right-click on the bar: the toolbar menu (createPopupMenu).
    bar->setVisible(m_menuBarAction->isChecked());
}

// The toolbar from the settings: left zone, centre zone (centred), right
// zone, then ☰ while the menu bar is hidden. Rebuilt whenever they change.
void MainWindow::rebuildToolbar() {
    const ToolLayout l = ToolLayout::load();
    m_toolbar->clear();
    // The widgets and separators the last build added (not the show/hide action Qt keeps here).
    for (QAction *a : m_toolbar->findChildren<QAction *>(Qt::FindDirectChildrenOnly))
        if (a != m_toolbar->toggleViewAction())
            a->deleteLater();
    const Qt::ToolBarArea area = l.position == QLatin1String("bottom") ? Qt::BottomToolBarArea
                                 : l.position == QLatin1String("left")  ? Qt::LeftToolBarArea
                                 : l.position == QLatin1String("right") ? Qt::RightToolBarArea
                                                                        : Qt::TopToolBarArea;
    if (!m_toolbar->property("placed").toBool() || toolBarArea(m_toolbar) != area) {
        m_toolbar->setProperty("placed", true);
        removeToolBar(m_toolbar);
        addToolBar(area, m_toolbar);
    }
    const bool vertical = area == Qt::LeftToolBarArea || area == Qt::RightToolBarArea;
    auto tag = [](QWidget *w, const char *id, int zone, int index) {
        w->setProperty("tbOwned", true);
        w->setProperty("tbItem", QString::fromLatin1(id));
        w->setProperty("tbZone", QString::fromLatin1(ZONE_IDS[zone]));
        w->setProperty("tbIndex", index);
    };
    auto spacer = [this](bool flexible) {
        auto *w = new QWidget(m_toolbar);
        w->setProperty("tbOwned", true);
        if (flexible)
            w->setSizePolicy(QSizePolicy::Expanding, QSizePolicy::Expanding);
        else
            w->setFixedSize(14, 14);
        return w;
    };
    auto button = [this](QAction *a, const QString &text, const QString &tip, Qt::ToolButtonStyle style) {
        auto *b = new QToolButton(m_toolbar);
        b->setAutoRaise(true);
        b->setIcon(a->icon());
        b->setText(text);
        b->setToolTip(tip);
        b->setToolButtonStyle(style);
        b->setIconSize(m_toolbar->iconSize());
        b->setEnabled(a->isEnabled());
        if (a->isCheckable()) {
            b->setCheckable(true);
            b->setChecked(a->isChecked());
            connect(a, &QAction::toggled, b, &QToolButton::setChecked);
        }
        connect(a, &QAction::changed, b, [a, b] { b->setEnabled(a->isEnabled()); });
        connect(b, &QToolButton::clicked, a, [a, b] {
            a->trigger();
            // The button has toggled itself, and an action of a group can stay as it was.
            b->setChecked(a->isChecked());
        });
        return b;
    };
    for (int z = 0; z < 3; ++z) {
        if (z == 1 && !l.zones[1].isEmpty())
            m_toolbar->addWidget(spacer(true));
        if (z == 2)
            m_toolbar->addWidget(spacer(true));
        for (int i = 0; i < l.zones[z].size(); ++i) {
            const std::optional<ToolItem> it = findToolItem(l.zones[z][i]);
            if (!it)
                continue;
            switch (it->kind) {
            case ToolItem::Action: {
                QAction *a = findChild<QAction *>(QString::fromLatin1(it->action));
                if (!a)
                    break;
                QToolButton *b = button(a, it->text(), QString::fromUtf8(it->tooltip), ::toolButtonStyle(*it, l.style));
                tag(b, it->id, z, i);
                m_toolbar->addWidget(b);
                break;
            }
            case ToolItem::BackForward:
                for (const char *name : {"back", "forward"}) {
                    QAction *a = findChild<QAction *>(QString::fromLatin1(name));
                    QToolButton *b = button(a, a->text(), a->text(), Qt::ToolButtonIconOnly);
                    tag(b, it->id, z, i);
                    m_toolbar->addWidget(b);
                }
                break;
            case ToolItem::Views:
                for (QAction *a : m_viewActions) {
                    QToolButton *b = button(a, a->text(), a->text() + QStringLiteral(" (") + a->shortcut().toString(QKeySequence::NativeText) + QLatin1Char(')'),
                                            Qt::ToolButtonIconOnly);
                    tag(b, it->id, z, i);
                    m_toolbar->addWidget(b);
                }
                break;
            case ToolItem::Favorites: {
                auto *b = new QToolButton(m_toolbar);
                b->setAutoRaise(true);
                b->setIcon(QIcon::fromTheme(QStringLiteral("starred")));
                b->setText(it->text());
                b->setToolTip(QString::fromUtf8(it->tooltip));
                b->setPopupMode(QToolButton::InstantPopup);
                b->setToolButtonStyle(::toolButtonStyle(*it, l.style));
                b->setIconSize(m_toolbar->iconSize());
                b->setMenu(m_favorites);
                tag(b, it->id, z, i);
                m_toolbar->addWidget(b);
                break;
            }
            case ToolItem::Search: {
                // Typing here opens Quick Open with what was typed.
                auto *e = new QLineEdit(m_toolbar);
                e->setPlaceholderText(tr("Search or jump to…  (Ctrl+P)"));
                e->setClearButtonEnabled(false);
                e->addAction(QIcon::fromTheme(QStringLiteral("search")), QLineEdit::LeadingPosition);
                e->setMinimumWidth(vertical ? 0 : 200);
                e->setMaximumWidth(vertical ? 160 : 420);
                e->setSizePolicy(QSizePolicy::Preferred, QSizePolicy::Fixed);
                connect(e, &QLineEdit::textEdited, this, [this, e](const QString &text) {
                    if (text.isEmpty())
                        return;
                    e->clear();
                    quickOpen(text);
                });
                tag(e, it->id, z, i);
                m_toolbar->addWidget(e);
                break;
            }
            case ToolItem::Space:
            case ToolItem::FlexSpace: {
                QWidget *w = spacer(it->kind == ToolItem::FlexSpace);
                tag(w, it->id, z, i);
                m_toolbar->addWidget(w);
                break;
            }
            case ToolItem::Separator:
                m_toolbar->addSeparator();
                break;
            }
        }
    }
    if (!l.zones[1].isEmpty() && l.zones[2].isEmpty())
        m_toolbar->addWidget(spacer(true));
    // ☰, only while the menu bar is hidden: one of the two always holds every menu.
    if (!m_menuBarAction->isChecked()) {
        auto *menuButton = new QToolButton(m_toolbar);
        menuButton->setProperty("tbOwned", true);
        menuButton->setIcon(QIcon::fromTheme(QStringLiteral("application-menu")));
        menuButton->setToolTip(tr("Menu"));
        menuButton->setPopupMode(QToolButton::InstantPopup);
        menuButton->setMenu(m_appMenu);
        menuButton->setAutoRaise(true);
        menuButton->setIconSize(m_toolbar->iconSize());
        m_toolbar->addWidget(menuButton);
    }
    m_toolbar->setVisible(m_toolbarAction->isChecked());
}

QMenu *MainWindow::toolbarMenu(const QString &item, const QString &zone, int index) {
    auto *menu = new QMenu(this);
    const std::optional<ToolItem> it = findToolItem(item);
    if (it) {
        if (it->hasLabel()) {
            const QByteArray id(it->id);
            const bool shown = shellship_toolbar_shows_label(it->id, it->actionLabel);
            menu->addAction(shown ? tr("Hide Text on “%1”").arg(it->text()) : tr("Show Text on “%1”").arg(it->text()), this, [this, id, shown] {
                shellship_toolbar_set_label(id.constData(), shown ? 0 : 1);
                toolbarChanged();
            });
        }
        const QByteArray payload = QStringLiteral("tb:%1:%2").arg(zone).arg(index).toUtf8();
        menu->addAction(QIcon::fromTheme(QStringLiteral("list-remove")), tr("Remove “%1” from Toolbar").arg(it->text()), this, [this, payload] {
            if (shellship_toolbar_drop(payload.constData(), "", 0))
                toolbarChanged();
        });
        menu->addSeparator();
    }
    const ToolLayout l = ToolLayout::load();
    QMenu *text = menu->addMenu(tr("Text Position"));
    auto *styles = new QActionGroup(text);
    const QList<QPair<QString, QString>> options{
        {QStringLiteral("action-labels"), tr("Icons, Labels on Actions")}, {QStringLiteral("icons-and-labels"), tr("Text Beside Icons")},
        {QStringLiteral("text-under-icons"), tr("Text Under Icons")},      {QStringLiteral("icons"), tr("Icons Only")},
        {QStringLiteral("text"), tr("Text Only")},
    };
    for (const auto &[id, label] : options) {
        QAction *a = text->addAction(label);
        a->setCheckable(true);
        a->setChecked(l.style == id);
        styles->addAction(a);
        const QByteArray v = id.toUtf8();
        connect(a, &QAction::triggered, this, [this, v] {
            shellship_toolbar_set("style", v.constData());
            toolbarChanged();
        });
    }
    QMenu *where = menu->addMenu(tr("Toolbar Position"));
    auto *positions = new QActionGroup(where);
    const QList<QPair<QString, QString>> places{{QStringLiteral("top"), tr("Top")}, {QStringLiteral("bottom"), tr("Bottom")}, {QStringLiteral("left"), tr("Left")}, {QStringLiteral("right"), tr("Right")}};
    for (const auto &[id, label] : places) {
        QAction *a = where->addAction(label);
        a->setCheckable(true);
        a->setChecked(l.position == id);
        positions->addAction(a);
        const QByteArray v = id.toUtf8();
        connect(a, &QAction::triggered, this, [this, v] {
            shellship_toolbar_set("position", v.constData());
            toolbarChanged();
        });
    }
    menu->addSeparator();
    menu->addAction(m_menuBarAction);
    menu->addAction(m_toolbarAction);
    menu->addAction(findChild<QAction *>(QStringLiteral("customize-toolbar")));
    return menu;
}

QMenu *MainWindow::createPopupMenu() { return toolbarMenu(); }

// The toolbar settings changed (its menu, Customize Toolbar).
void MainWindow::toolbarChanged() {
    // Later: this can run from a button of the toolbar being rebuilt.
    QTimer::singleShot(0, this, [this] {
        rebuildToolbar();
        if (m_editor)
            m_editor->refill();
    });
}

void MainWindow::customizeToolbar() {
    if (!m_toolbarAction->isChecked())
        m_toolbarAction->setChecked(true);
    if (!m_editor) {
        m_editor = new ToolbarEditor(this);
        m_editor->setAttribute(Qt::WA_DeleteOnClose);
        connect(m_editor, &ToolbarEditor::changed, this, &MainWindow::toolbarChanged);
    }
    m_editor->show();
    m_editor->raise();
    m_editor->activateWindow();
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
    shellship_save_session(utf8(m_panes[0]->storedTabs().join(QLatin1Char('\n'))).constData(), m_panes[0]->currentIndex(),
                       utf8(m_panes[1]->storedTabs().join(QLatin1Char('\n'))).constData(), m_panes[1]->currentIndex(), m_active == m_panes[1] ? 1 : 0);
}

void MainWindow::watchTab(TabView *view) {
    connect(view, &TabView::contextMenuRequested, this, [this, view](const QPoint &pos, bool onItem) { contextMenu(view, pos, onItem); });
    connect(view, &TabView::dropped, this, [this, view](const QString &payload, bool move) { dropOn(view, payload, move); });
    connect(view, &TabView::moved, this, [this, view](const QString &from, const QString &to) { mirror(view, from, to); });
    connect(view, &TabView::loaded, this, [this, view] {
        if (view == m_panes[0]->current() || view == m_panes[1]->current())
            markDifferences();
    });
    connect(view, &TabView::viewChanged, this, [this, view] {
        if (view == activeTab())
            showView();
    });
}

void MainWindow::activate(Pane *pane) {
    if (m_active == pane)
        return;
    m_active = pane;
    for (Pane *p : m_panes)
        p->setActive(p == pane);
    if (take(shellship_setting("panes")) == QLatin1String("one"))
        arrange();
    showView();
}

void MainWindow::openHere(const QString &encoded) {
    if (m_active)
        m_active->openLocation(encoded);
}

// ---- dialogs ------------------------------------------------------------------------------

// The connections (Ctrl+K), with `label` in the form or a new one. The server
// opens in a new tab of `pane`.
void MainWindow::connectDialog(Pane *pane, const QString &label) {
    if (!pane)
        pane = m_panes[0];
    auto *d = new ConnectionWindow(label, this);
    d->setAttribute(Qt::WA_DeleteOnClose);
    connect(d, &ConnectionWindow::connectTo, this, [this, pane](const QString &server, const QString &local) {
        // The other pane first: the server's tab is the one to work in.
        if (!local.isEmpty())
            m_panes[pane == m_panes[0] ? 1 : 0]->openLocation(local);
        activate(pane);
        pane->openTab(server);
    });
    connect(d, &ConnectionWindow::closed, this, [](const QString &server) {
        for (TabView *t : TabView::all())
            if (shellship_browser_on_server(t->id(), utf8(server).constData()))
                t->reload();
    });
    if (m_sidebar->isVisible())
        connect(d, &QObject::destroyed, m_sidebar, &Sidebar::reload);
    d->open();
}

// The connection of the active tab.
void MainWindow::connectionSettings() {
    TabView *t = activeTab();
    const QString server = t ? take(shellship_location_server(utf8(t->encoded()).constData())) : QString();
    if (server.isEmpty())
        toast(tr("This tab is not on a server"));
    else
        connectDialog(m_active, server);
}

void MainWindow::serverInformation() {
    TabView *t = activeTab();
    if (!t || !t->remote()) {
        toast(tr("This tab is not on a server"));
        return;
    }
    auto *d = new ServerInfoDialog(t, this);
    d->setAttribute(Qt::WA_DeleteOnClose);
    d->open();
}

QString MainWindow::askName(TabView *view, const QString &title, const QString &button, const QString &initial, bool rename, bool selectStem) {
    QDialog d(this);
    d.setWindowTitle(title);
    auto *layout = new QVBoxLayout(&d);
    auto *heading = new QLabel(QStringLiteral("<b>%1</b>").arg(title.toHtmlEscaped()), &d);
    heading->setTextFormat(Qt::RichText);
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

void MainWindow::showSettings(const QString &page) {
    auto *d = new SettingsDialog(this, page);
    d->setAttribute(Qt::WA_DeleteOnClose);
    connect(d, &SettingsDialog::customizeToolbar, this, &MainWindow::customizeToolbar);
    d->open();
}

// Settings changed, in the Settings window, a menu or an import.
void MainWindow::settingsChanged(const QString &kind) {
    if (kind == QLatin1String("Theme")) {
        applyHighlight();
        for (TabView *t : TabView::all())
            t->applyLook();
    } else if (kind == QLatin1String("Toolbar")) {
        const ToolLayout l = ToolLayout::load();
        m_menuBarAction->setChecked(l.menuBar);
        m_toolbarAction->setChecked(l.visible);
        toolbarChanged();
    } else if (kind == QLatin1String("Commands")) {
        // Later: this can run from one of the actions.
        QTimer::singleShot(0, this, [this] {
            commandsChanged();
            toolbarChanged();
        });
    } else if (kind == QLatin1String("Layout")) {
        arrange();
    } else if (kind == QLatin1String("Views")) {
        for (TabView *t : TabView::all())
            t->applyView();
    } else if (kind == QLatin1String("Browsing")) {
        // These are part of the rows: read the folders again.
        const QString texts = browsingTexts();
        if (texts != std::exchange(m_browsingTexts, texts))
            for (TabView *t : TabView::all())
                t->refresh();
    }
}

// The settings that the texts of the rows depend on.
QString MainWindow::browsingTexts() {
    return take(shellship_setting("parent-row")) + take(shellship_setting("relative-dates")) + take(shellship_setting("binary-sizes"));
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
        const QVector<FileItem> all = t->selectedItems();
        if (std::any_of(all.begin(), all.end(), [](const FileItem &f) { return !f.isDir; })) {
            const QVector<quint32> idx = t->selectedIndices();
            shellship_open_files(t->id(), idx.constData(), idx.size(), editor);
        } else {
            toast(tr("Select a file"));
        }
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

void MainWindow::copyWithOptions() {
    TabView *src = activeTab();
    TabView *dst = otherPane()->current();
    if (!src || !dst)
        return;
    const QVector<quint32> idx = src->selectedIndices();
    const QString title = take(shellship_copying_begin(src->id(), idx.constData(), idx.size(), dst->id()));
    if (title.isEmpty()) {
        toast(tr("Select files or folders to copy first"));
        return;
    }
    QDialog d(this);
    d.setWindowTitle(title);
    auto *l = new QVBoxLayout(&d);
    for (const QString &line : take(shellship_copying_rows()).split(QChar(0x1e), Qt::SkipEmptyParts))
        l->addWidget(new OptionRow(line.split(QChar(0x1f)), OptionRow::Copy, &d));
    l->addStretch(1);
    auto *buttons = new QDialogButtonBox(QDialogButtonBox::Cancel, &d);
    QPushButton *copy = buttons->addButton(tr("Copy"), QDialogButtonBox::AcceptRole);
    copy->setDefault(true);
    l->addWidget(buttons);
    connect(buttons, &QDialogButtonBox::accepted, &d, &QDialog::accept);
    connect(buttons, &QDialogButtonBox::rejected, &d, &QDialog::reject);
    d.resize(560, d.sizeHint().height());
    if (d.exec() != QDialog::Accepted)
        return;
    uint64_t plan = 0;
    char *heading = nullptr;
    char *body = nullptr;
    const int r = shellship_copying_start(&plan, &heading, &body);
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
    if (result != SHELLSHIP_TRANSFER_ASK && result != SHELLSHIP_TRANSFER_ASK_OLDER)
        return;
    MessageBox box(QMessageBox::Question, tr("Names Already Taken"), QString(), QMessageBox::NoButton, this);
    box.setHeading(heading);
    box.setInformativeText(body);
    QPushButton *replace = box.addButton(tr("Replace"), QMessageBox::DestructiveRole);
    QPushButton *older = result == SHELLSHIP_TRANSFER_ASK_OLDER ? box.addButton(tr("Replace Older"), QMessageBox::ActionRole) : nullptr;
    QPushButton *keep = box.addButton(tr("Keep Both"), QMessageBox::AcceptRole);
    QPushButton *skip = box.addButton(tr("Skip"), QMessageBox::ActionRole);
    box.addButton(QMessageBox::Cancel);
    box.setDefaultButton(keep);
    box.exec();
    QAbstractButton *b = box.clickedButton();
    shellship_transfer_resolve(plan, b == skip ? 1 : b == keep ? 2 : b == replace ? 3 : b && b == older ? 4 : 0);
}

void MainWindow::copyTo(bool move) {
    TabView *t = activeTab();
    if (!t)
        return;
    const QVector<quint32> idx = t->selectedIndices();
    if (idx.isEmpty())
        return toast(tr("Select files or folders first"));
    QStringList tabs;
    if (TabView *o = otherPane()->current())
        tabs << o->encoded();
    for (const Pane *p : m_panes)
        for (const TabView *v : p->tabs())
            tabs << v->encoded();
    shellship_tool_copy_to(t->id(), idx.constData(), idx.size(), utf8(tabs.join(QLatin1Char('\n'))).constData(), move);
    showTool();
}

void MainWindow::openWith() {
    TabView *t = activeTab();
    if (!t)
        return;
    const QVector<FileItem> all = t->selectedItems();
    if (std::all_of(all.begin(), all.end(), [](const FileItem &f) { return f.isDir; }))
        return toast(tr("Select a file first"));
    const QVector<quint32> idx = t->selectedIndices();
    shellship_tool_open_with(t->id(), idx.constData(), idx.size());
    showTool();
}

QStringList MainWindow::chosenFolders() const {
    QStringList out;
    TabView *t = activeTab();
    if (!t)
        return out;
    const QByteArray here = utf8(t->encoded());
    for (const FileItem &f : t->selectedItems())
        if (f.isDir)
            out << take(shellship_location_join(here.constData(), utf8(f.name).constData()));
    return out.isEmpty() ? QStringList{t->encoded()} : out;
}

void MainWindow::openInOther() {
    Pane *other = otherPane();
    QStringList all = chosenFolders();
    if (all.isEmpty() || !other->current())
        return;
    other->current()->navigate(all.takeFirst());
    for (const QString &enc : std::as_const(all))
        other->openTab(enc);
}

void MainWindow::arrange() {
    const QString how = take(shellship_setting("panes"));
    for (QAction *a : m_layouts->actions())
        a->setChecked(a->data().toString() == how);
    const Qt::Orientation o = how == QLatin1String("stacked") ? Qt::Vertical : Qt::Horizontal;
    if (o != m_split->orientation()) {
        m_split->setOrientation(o);
        m_split->setSizes({1, 1});
    }
    // The one that comes first, so that the focus has a place to go to.
    if (m_active)
        m_active->show();
    otherPane()->setVisible(how != QLatin1String("one"));
}

void MainWindow::swapPanes() {
    const QList<int> sizes = m_split->sizes();
    m_split->insertWidget(0, m_panes[1]);
    std::swap(m_panes[0], m_panes[1]);
    m_split->setSizes(sizes);
    if (TabView *t = activeTab())
        t->focusList();
}

void MainWindow::markDifferences() {
    TabView *a = m_panes[0]->current();
    TabView *b = m_panes[1]->current();
    if (!m_marking || !m_marking->isChecked() || !a || !b)
        return;
    // A list that is not there says nothing about the other one.
    const bool both = a->listed() && b->listed();
    a->setMarks(both ? b : nullptr);
    b->setMarks(both ? a : nullptr);
}

void MainWindow::tabMenu(const QPoint &pos) {
    TabView *t = activeTab();
    if (!t)
        return;
    auto named = [this](const char *name) { return findChild<QAction *>(QString::fromLatin1(name)); };
    QMenu menu(this);
    menu.addAction(named("duplicate-tab"));
    connect(menu.addAction(QIcon::fromTheme(QStringLiteral("view-split-left-right")), tr("Open in the Other Pane")), &QAction::triggered, this, [this, t] { otherPane()->openTab(t->encoded()); });
    menu.addSeparator();
    QAction *pin = menu.addAction(tr("Pinned"));
    pin->setCheckable(true);
    pin->setChecked(shellship_tab_pinned(t->id()));
    connect(pin, &QAction::triggered, this, [t](bool on) { shellship_tab_pin(t->id(), on); });
    menu.addAction(named("tab-options"));
    menu.addSeparator();
    menu.addAction(named("close-tab"));
    menu.addAction(named("close-other-tabs"));
    menu.exec(pos);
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
        MessageBox box(QMessageBox::Warning, tr("Delete"), QString(), QMessageBox::NoButton, this);
        box.setHeading(take(heading));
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

void MainWindow::create(int kind) {
    TabView *t = activeTab();
    if (!t)
        return;
    const QVector<quint32> idx = kind == FolderWith ? t->selectedIndices() : QVector<quint32>();
    if (kind == FolderWith && idx.isEmpty())
        return toast(tr("Select files or folders first"));
    const QString title = kind == NewFile ? tr("New File") : kind == NewFolder ? tr("New Folder") : tr("New Folder With Selection");
    const QString suggestion = take(kind == NewFile ? shellship_new_file_name(t->id()) : shellship_new_folder_name(t->id()));
    const QString name = askName(t, title, tr("Create"), suggestion, false, false);
    if (!name.isEmpty())
        shellship_make(t->id(), kind, utf8(name).constData(), idx.constData(), idx.size());
}

void MainWindow::find() {
    if (TabView *t = activeTab()) {
        shellship_tool_find(t->id());
        showTool();
    }
}

void MainWindow::newLink() {
    if (TabView *t = activeTab()) {
        const QStringList names = t->selectedNames();
        shellship_tool_link(t->id(), utf8(names.size() == 1 ? names.first() : QString()).constData());
        showTool();
    }
}

// The link that is selected alone, or empty.
QString MainWindow::selectedLink() {
    TabView *t = activeTab();
    const QVector<FileItem> all = t ? t->selectedItems() : QVector<FileItem>();
    if (all.size() == 1 && all.first().isLink)
        return all.first().name;
    toast(tr("Select a symbolic link first"));
    return QString();
}

void MainWindow::changeLink() {
    const QString name = selectedLink();
    if (name.isEmpty())
        return;
    const quint64 req = Hub::instance()->request(this, [this](const QString &error) { error.isEmpty() ? showTool() : toast(error); });
    shellship_tool_change_link(req, activeTab()->id(), utf8(name).constData());
}

void MainWindow::showOriginal() {
    const QString name = selectedLink();
    if (!name.isEmpty())
        shellship_show_original(activeTab()->id(), utf8(name).constData());
}

void MainWindow::compareFiles() {
    TabView *a = activeTab();
    TabView *b = otherPane()->current();
    if (!a || !b)
        return;
    const QVector<quint32> here = a->selectedIndices();
    const QVector<quint32> there = b->selectedIndices();
    shellship_compare(a->id(), here.constData(), here.size(), b->id(), there.constData(), there.size());
}

void MainWindow::toClipboard(bool cut) {
    TabView *t = activeTab();
    if (!t)
        return;
    const QVector<quint32> idx = t->selectedIndices();
    if (idx.isEmpty())
        return toast(tr("Select files or folders first"));
    auto *data = new QMimeData();
    shellship_clipboard_offer(t->id(), idx.constData(), idx.size(), cut, data, [](void *to, const char *type, const char *content) {
        static_cast<QMimeData *>(to)->setData(QString::fromUtf8(type), QByteArray(content));
    });
    QApplication::clipboard()->setMimeData(data);
    const QStringList names = t->selectedNames();
    const QString what = names.size() == 1 ? tr("“%1”").arg(names.first()) : tr("%1 items").arg(names.size());
    toast((cut ? tr("Cut %1. Paste with Ctrl+V") : tr("Copied %1. Paste with Ctrl+V")).arg(what));
}

void MainWindow::paste() {
    TabView *t = activeTab();
    const QMimeData *data = QApplication::clipboard()->mimeData();
    if (!t || !data)
        return;
    QList<QByteArray> texts;
    QVector<const char *> contents;
    const QStringList forms = take(shellship_clipboard_forms()).split(QChar(0x1f));
    texts.reserve(forms.size());
    for (const QString &form : forms) {
        const bool plain = form == QLatin1String("text/plain");
        const bool there = plain ? data->hasText() : data->hasFormat(form);
        texts << (plain ? data->text().toUtf8() : there ? data->data(form) : QByteArray());
        contents << (there ? texts.last().constData() : nullptr);
    }
    bool moved = false;
    uint64_t plan = 0;
    char *heading = nullptr;
    char *body = nullptr;
    const int r = shellship_clipboard_paste(t->id(), contents.constData(), &moved, &plan, &heading, &body);
    // What was cut is moved once.
    if (moved)
        QApplication::clipboard()->clear();
    transferAnswer(r, plan, take(heading), take(body));
}

void MainWindow::copyText(bool urls) {
    TabView *t = activeTab();
    if (!t)
        return;
    const QVector<quint32> idx = t->selectedIndices();
    QApplication::clipboard()->setText(take(shellship_names_text(t->id(), idx.constData(), idx.size(), urls)));
    toast(urls ? tr("URL copied") : tr("Name copied"));
}

void MainWindow::compressSelection() {
    TabView *t = activeTab();
    if (!t)
        return;
    const QVector<quint32> idx = t->selectedIndices();
    if (idx.isEmpty())
        return toast(tr("Select files or folders first"));
    shellship_tool_compress(t->id(), idx.constData(), idx.size());
    showTool();
}

void MainWindow::extractSelection() {
    TabView *t = activeTab();
    if (!t)
        return;
    const QVector<quint32> idx = t->selectedIndices();
    if (!shellship_archives(t->id(), idx.constData(), idx.size(), true))
        toast(tr("Select an archive first"));
}

void MainWindow::renameSelection() {
    TabView *t = activeTab();
    if (!t)
        return;
    QString old;
    bool isDir = false;
    if (!t->singleSelection(&old, &isDir)) {
        const QVector<quint32> idx = t->selectedIndices();
        if (idx.isEmpty())
            return toast(tr("Select a file or folder to rename"));
        shellship_tool_rename(t->id(), idx.constData(), idx.size());
        showTool();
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

void MainWindow::copyAsText(QMenu *menu) {
    QMenu *m = menu->addMenu(QIcon::fromTheme(QStringLiteral("edit-copy")), tr("Copy as Text"));
    for (const char *name : {"copy-name", "copy-path", "copy-url"})
        m->addAction(findChild<QAction *>(QString::fromLatin1(name)));
}

void MainWindow::contextMenu(TabView *view, const QPoint &pos, bool onItem) {
    auto named = [this](const char *name) { return findChild<QAction *>(QString::fromLatin1(name)); };
    QMenu menu(this);
    if (onItem) {
        QString name;
        bool isDir = false;
        const bool one = view->singleSelection(&name, &isDir);
        const QVector<FileItem> all = view->selectedItems();
        if (std::any_of(all.begin(), all.end(), [](const FileItem &f) { return !f.isDir; })) {
            menu.addAction(named("edit"));
            menu.addAction(named("open-default"));
            menu.addAction(named("open-with"));
            if (one)
                menu.addAction(named("preview"));
        }
        if (std::any_of(all.begin(), all.end(), [](const FileItem &f) { return f.isDir; })) {
            menu.addAction(named("open-in-new-tab"));
            menu.addAction(named("open-in-other"));
        }
        menu.addSeparator();
        menu.addAction(named("copy"));
        menu.addAction(named("copy-with-options"));
        menu.addAction(named("move"));
        menu.addAction(named("copy-to"));
        menu.addAction(named("move-to"));
        menu.addSeparator();
        menu.addAction(named("clipboard-cut"));
        menu.addAction(named("clipboard-copy"));
        copyAsText(&menu);
        menu.addSeparator();
        menu.addAction(named("rename"));
        menu.addAction(named("duplicate"));
        menu.addAction(named("delete"));
        if (!view->remote())
            menu.addAction(named("delete-permanently"));
        menu.addSeparator();
        menu.addAction(named("info"));
        QMenu *more = menu.addMenu(QIcon::fromTheme(QStringLiteral("tools")), tr("Tools"));
        more->addAction(named("new-folder-with"));
        more->addAction(named("new-link"));
        if (all.size() == 1 && all.first().isLink) {
            more->addAction(named("change-link"));
            more->addAction(named("show-original"));
        }
        more->addAction(named("compress"));
        const QVector<quint32> chosen = view->selectedIndices();
        if (shellship_archives(view->id(), chosen.constData(), chosen.size(), false))
            more->addAction(named("extract"));
        if (std::any_of(all.begin(), all.end(), [](const FileItem &f) { return !f.isDir; })) {
            more->addAction(named("compare"));
            more->addAction(named("checksums"));
        }
        menu.addMenu(m_commands);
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
        QMenu *make = menu.addMenu(QIcon::fromTheme(QStringLiteral("document-new")), tr("New"));
        make->addAction(named("new-folder"));
        make->addAction(named("new-file"));
        make->addAction(named("new-link"));
        menu.addAction(named("clipboard-paste"));
        copyAsText(&menu);
        menu.addAction(named("find"));
        menu.addSeparator();
        menu.addAction(named("terminal"));
        menu.addAction(named("vscode"));
        menu.addMenu(m_commands);
        menu.addSeparator();
        menu.addAction(named("info"));
        menu.addSeparator();
        const bool fav = shellship_is_favorite(utf8(view->encoded()).constData());
        QAction *f = menu.addAction(QIcon::fromTheme(fav ? QStringLiteral("bookmark-remove") : QStringLiteral("bookmark-new")),
                                    fav ? tr("Remove from Favorites") : tr("Add to Favorites"));
        connect(f, &QAction::triggered, this, &MainWindow::toggleFavorite);
        menu.addMenu(m_sortBy);
        menu.addMenu(m_groupBy);
        menu.addAction(m_hidden);
        menu.addAction(named("view-options"));
        menu.addSeparator();
        menu.addAction(named("reload"));
        // A way back while the bars are hidden.
        if (!m_toolbarAction->isChecked() || !m_menuBarAction->isChecked())
            menu.addSeparator();
        if (!m_menuBarAction->isChecked())
            menu.addAction(m_menuBarAction);
        if (!m_toolbarAction->isChecked())
            menu.addAction(m_toolbarAction);
    }
    menu.exec(pos);
}

void MainWindow::closeEvent(QCloseEvent *event) {
    const QString question = take(shellship_quit_question());
    if (!m_quitConfirmed && !question.isEmpty() && shellship_setting_bool("confirm-quit")) {
        MessageBox box(QMessageBox::Question, QStringLiteral("ShellShip"), QString(), QMessageBox::NoButton, this);
        box.setHeading(question.section(QChar(0x1f), 0, 0));
        box.setInformativeText(question.section(QChar(0x1f), 1));
        QPushButton *keep = box.addButton(tr("Keep Running"), QMessageBox::RejectRole);
        QPushButton *quit = box.addButton(tr("Quit"), QMessageBox::AcceptRole);
        box.setDefaultButton(keep);
        box.setEscapeButton(keep);
        box.exec();
        if (box.clickedButton() != quit) {
            event->ignore();
            return;
        }
        m_quitConfirmed = true;
    }
    shellship_save_window(normalGeometry().width(), normalGeometry().height(), isMaximized(), saveGeometry().toBase64().constData());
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
    connect(d, &InfoDialog::queued, this, [this] { toast(tr("The change runs in the transfers")); });
    d->open();
}

void MainWindow::checksums() {
    TabView *t = activeTab();
    TabView *o = otherPane()->current();
    if (t && o)
        ChecksumsDialog::present(t, o, this);
}

// The window of the tool that was just opened.
void MainWindow::showTool() {
    auto *w = new ToolWindow(this);
    connect(w, &ToolWindow::finished, this, [this](const QString &folder, const QString &name) {
        TabView *t = activeTab();
        const bool here = t && t->encoded() == folder && !name.isEmpty();
        folderChanged(folder);
        if (here)
            t->navigateSelecting(folder, name);
    });
    connect(w, &ToolWindow::transferWanted, this, [this] {
        uint64_t plan = 0;
        char *heading = nullptr;
        char *body = nullptr;
        const int r = shellship_tool_transfer(&plan, &heading, &body);
        transferAnswer(r, plan, take(heading), take(body));
    });
    connect(w, &ToolWindow::wanted, this, [this](const QString &folder, const QString &name) {
        if (TabView *t = activeTab())
            t->navigateSelecting(folder, name);
    });
    w->open();
}

void MainWindow::duplicateSelection() {
    TabView *t = activeTab();
    if (!t)
        return;
    const QVector<quint32> idx = t->selectedIndices();
    shellship_duplicate(t->id(), idx.constData(), idx.size());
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
    auto *d = new SyncDialog(l->id(), r->id(), l->display(), r->display(), activeTab()->viewOption(TabView::ShowHidden) == QLatin1String("1"), this);
    d->setAttribute(Qt::WA_DeleteOnClose);
    connect(d, &SyncDialog::synced, this, [this] { m_transfersAction->setChecked(true); });
    d->open();
}

void MainWindow::sshKeys() {
    TabView *t = activeTab();
    auto *d = new KeysWindow(t ? take(shellship_location_server(utf8(t->encoded()).constData())) : QString(), this);
    d->setAttribute(Qt::WA_DeleteOnClose);
    d->open();
}

void MainWindow::workspaces() {
    auto *d = new WorkspacesDialog(this);
    d->setAttribute(Qt::WA_DeleteOnClose);
    connect(d, &WorkspacesDialog::saveRequested, this, [this](const QString &name) {
        shellship_save_workspace(utf8(name).constData(), utf8(m_panes[0]->storedTabs().join(QLatin1Char('\n'))).constData(), m_panes[0]->currentIndex(),
                             utf8(m_panes[1]->storedTabs().join(QLatin1Char('\n'))).constData(), m_panes[1]->currentIndex(), m_active == m_panes[1] ? 1 : 0);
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

void MainWindow::buildViewMenus() {
    // One of each is checked, see showView().
    auto choice = [this](QMenu *menu, QActionGroup *group, const QString &id, const QString &text, auto &&chosen) {
        QAction *a = menu->addAction(text);
        a->setCheckable(true);
        a->setData(id);
        group->addAction(a);
        connect(a, &QAction::triggered, this, [this, chosen] {
            if (TabView *t = activeTab())
                chosen(t);
        });
    };
    m_sortBy = new QMenu(tr("Sort By"), this);
    m_sortBy->setIcon(QIcon::fromTheme(QStringLiteral("view-sort")));
    auto *columns = new QActionGroup(m_sortBy);
    FileModel titles;
    for (int c : {FileModel::Name, FileModel::Size, FileModel::Modified, FileModel::Kind, FileModel::Extension, FileModel::Owner}) {
        const QString id = QString::fromLatin1(FileModel::columnId(c));
        choice(m_sortBy, columns, id, titles.headerData(c, Qt::Horizontal, Qt::DisplayRole).toString(),
               [id](TabView *t) { t->sortBy(id, t->viewOption(TabView::Descending) == QLatin1String("1")); });
    }
    m_sortBy->addSeparator();
    auto *orders = new QActionGroup(m_sortBy);
    choice(m_sortBy, orders, QStringLiteral("0"), tr("Ascending"), [](TabView *t) { t->sortBy(t->viewOption(TabView::Sort), false); });
    choice(m_sortBy, orders, QStringLiteral("1"), tr("Descending"), [](TabView *t) { t->sortBy(t->viewOption(TabView::Sort), true); });
    m_groupBy = new QMenu(tr("Group By"), this);
    m_groupBy->setIcon(QIcon::fromTheme(QStringLiteral("view-group")));
    auto *kinds = new QActionGroup(m_groupBy);
    for (const QString &line : take(shellship_view_group_kinds()).split(QChar(0x1e))) {
        const QString id = line.section(QChar(0x1f), 0, 0);
        choice(m_groupBy, kinds, id, line.section(QChar(0x1f), 1), [id](TabView *t) { shellship_view_set(t->id(), "group", utf8(id).constData()); });
    }
}

void MainWindow::showView() {
    TabView *t = activeTab();
    if (!t || !m_sortBy)
        return;
    m_hidden->setChecked(t->viewOption(TabView::ShowHidden) == QLatin1String("1"));
    const QStringList now{t->viewOption(TabView::Mode), t->viewOption(TabView::Sort), t->viewOption(TabView::Descending), t->viewOption(TabView::GroupBy)};
    for (QAction *a : m_viewActions + m_sortBy->actions() + m_groupBy->actions())
        a->setChecked(a->isCheckable() && now.contains(a->data().toString()));
}
