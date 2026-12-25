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
#include <QMouseEvent>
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
#include "layout.h"
#include "look.h"
#include "buttonmenu.h"
#include "dialogs.h"
#include "keyswindow.h"
#include "logwindow.h"
#include "messagebox.h"
#include "optionrow.h"
#include "pane.h"
#include "quickopen.h"
#include "settingsdialog.h"
#include "sidebar.h"
#include "tabview.h"
#include "viewoptions.h"
#include "toolbar.h"
#include "toolwindow.h"
#include "transfers.h"
#include "windowtop.h"

namespace {
QByteArray utf8(const QString &s) { return s.toUtf8(); }

// A double click on the divider makes both sides equal.
class EqualSides : public QObject {
public:
    explicit EqualSides(QSplitter *split) : QObject(split), m_split(split) { qApp->installEventFilter(this); }
    bool eventFilter(QObject *o, QEvent *e) override {
        if (e->type() != QEvent::MouseButtonDblClick || static_cast<QMouseEvent *>(e)->button() != Qt::LeftButton)
            return false;
        const auto *handle = m_split->handle(1);
        if (o != handle) {
            // Breeze puts a wider widget of its own over a divider, which does not pass this on.
            if (!QByteArray(o->metaObject()->className()).endsWith("SplitterProxy"))
                return false;
            const QPoint at = handle->mapFromGlobal(static_cast<QMouseEvent *>(e)->globalPosition().toPoint());
            if (!handle->rect().adjusted(-8, -8, 8, 8).contains(at))
                return false;
        }
        m_split->setSizes({1000000, 1000000});
        return true;
    }

private:
    QSplitter *m_split;
};
}

static QString plain(QString name) { return name.replace(QLatin1Char('&'), QStringLiteral("&&")); }

MainWindow::MainWindow(const QStringList &open, QWidget *parent) : QMainWindow(parent) {
    setWindowTitle(QStringLiteral("ShellShip"));
    setWindowIcon(QIcon::fromTheme(QStringLiteral("io.github.meehien.ShellShip"), QIcon(QStringLiteral(":/io.github.meehien.ShellShip.svg"))));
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
    connect(m_sidebar, &Sidebar::editFavoriteRequested, this, &MainWindow::editFavorite);
    connect(m_sidebar, &Sidebar::editConnectionRequested, this, [this](const QString &label) { connectDialog(m_active, label); });
    connect(m_sidebar, &Sidebar::tagRequested, this, &MainWindow::filterTag);
    m_split = new QSplitter(Qt::Horizontal, horizontal);
    m_split->setChildrenCollapsible(false);
    for (int i = 0; i < 2; ++i) {
        m_panes[i] = new Pane(m_split);
        m_panes[i]->setSide(i);
        m_split->addWidget(m_panes[i]);
        connect(m_panes[i], &Pane::activated, this, &MainWindow::activate);
        connect(m_panes[i], &Pane::newTabMenuOpens, this, &MainWindow::fillNewTabMenu);
        connect(m_panes[i], &Pane::fileOpened, this, [this](const QString &enc) { openFile(enc, shellship_double_click_edits()); });
        connect(m_panes[i], &Pane::allOpened, this, &MainWindow::openAll);
        connect(m_panes[i], &Pane::tabCreated, this, &MainWindow::watchTab);
        connect(m_panes[i], &Pane::tabShown, this, [this] {
            showView();
            showFilter();
            markDifferences();
        });
        connect(m_panes[i], &Pane::tabMenuRequested, this, &MainWindow::tabMenu);
        connect(m_panes[i], &Pane::message, this, &MainWindow::toast);
    }
    m_split->setSizes({1, 1});
    new EqualSides(m_split);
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
    m_kept = new QToolButton(this);
    m_kept->setAutoRaise(true);
    m_kept->setToolButtonStyle(Qt::ToolButtonTextBesideIcon);
    statusBar()->addPermanentWidget(m_kept);
    statusBar()->addPermanentWidget(m_transfersButton);
    showKept();
    connect(m_transfers, &TransfersPanel::summaryChanged, this, [this](const QString &summary, int percent) {
        QString text = summary.isEmpty() ? tr("No transfers") : summary;
        if (!summary.isEmpty() && percent >= 0)
            text += QStringLiteral(" · %1%").arg(percent);
        m_transfersButton->setText(text);
        m_summary = summary;
        showStatus();
    });
    connect(statusBar(), &QStatusBar::messageChanged, this, &MainWindow::showStatus);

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

void MainWindow::jobsChanged() {
    m_transfers->update();
    showKept();
}

// Folders that are kept in sync, in the status bar.
void MainWindow::showKept() {
    const QString text = take(shellship_kept());
    const bool wrong = text.startsWith(QLatin1Char('!'));
    m_kept->setIcon(QIcon::fromTheme(wrong ? QStringLiteral("dialog-warning") : QStringLiteral("folder-sync")));
    m_kept->setText(wrong ? text.mid(1) : text);
    m_kept->setVisible(!text.isEmpty());
    showStatus();
}

void MainWindow::showStatus() {
    // Called first while the window is still being made.
    const bool on = !m_statusAction || m_statusAction->isChecked();
    statusBar()->setVisible(on || !m_summary.isEmpty() || !m_kept->text().isEmpty() || !statusBar()->currentMessage().isEmpty());
    for (Pane *p : m_panes)
        p->showStatus(on);
}

void MainWindow::folderChanged(const QString &encoded) {
    for (TabView *t : TabView::all())
        if (t->encoded() == encoded)
            t->refresh();
}

// The keys that the action has now.
void MainWindow::setKeys(QAction *action) {
    QList<QKeySequence> keys;
    for (const QString &k : take(shellship_action(utf8(action->objectName()).constData())).section(QChar(0x1f), 1, 1).split(QLatin1Char(' '), Qt::SkipEmptyParts))
        keys << QKeySequence(k, QKeySequence::PortableText);
    action->setShortcuts(keys + m_fixedKeys.value(action));
}

void MainWindow::buildActions() {
    // Names and keys are those of all front ends (actions.rs); `fixed` are keys that are the same everywhere.
    auto act = [this](const char *icon, const char *id, auto fn, const QList<QKeySequence> &fixed = {}) {
        const QStringList about = take(shellship_action(id)).split(QChar(0x1f));
        auto *a = new QAction(QIcon::fromTheme(QString::fromLatin1(icon)), about.value(0), this);
        a->setObjectName(QString::fromLatin1(id));
        m_fixedKeys.insert(a, fixed);
        setKeys(a);
        a->setShortcutContext(Qt::WindowShortcut);
        connect(a, &QAction::triggered, this, fn);
        addAction(a);
        return a;
    };
    act("edit-copy", "copy-to-other", [this] { copyToOther(false); });
    act("edit-copy", "copy-with-options", [this] { copyWithOptions(); });
    act("edit-cut", "move-to-other", [this] { copyToOther(true); });
    act("folder-new", "new-folder", [this] { create(NewFolder); });
    act("document-new", "new-file", [this] { create(NewFile); });
    act("folder-new", "new-folder-with", [this] { create(FolderWith); });
    act("insert-link", "new-link", [this] { newLink(); });
    act("edit-link", "change-link", [this] { changeLink(); });
    act("go-jump", "show-original", [this] { showOriginal(); });
    act("edit-find", "find", [this] { find(); });
    act("kompare", "compare", [this] { compareFiles(); });
    act("archive-insert", "compress", [this] { compressSelection(); });
    act("archive-extract", "extract", [this] { extractSelection(); });
    // Text fields have these keys for themselves while they have the focus.
    act("edit-cut", "clipboard-cut", [this] { toClipboard(true); }, {QKeySequence::Cut});
    act("edit-copy", "clipboard-copy", [this] { toClipboard(false); }, {QKeySequence::Copy});
    act("edit-paste", "clipboard-paste", [this] { paste(); }, {QKeySequence::Paste});
    act("edit-copy", "copy-name", [this] { copyText(false); });
    act("edit-copy", "copy-url", [this] { copyText(true); });
    act("edit-copy", "copy-to", [this] { copyTo(false); });
    act("edit-cut", "move-to", [this] { copyTo(true); });
    act("edit-delete", "delete", [this] { deleteSelection(false); }, {Qt::Key_Delete});
    act("edit-delete-shred", "delete-permanently", [this] { deleteSelection(true); }, {QKeySequence(Qt::SHIFT | Qt::Key_Delete)});
    act("edit-rename", "rename", [this] { renameSelection(); });
    act("edit-duplicate", "duplicate", [this] { duplicateSelection(); });
    act("document-edit", "edit", [this] { openFiles(true); });
    act("document-open", "open-selected", [this] {
        if (TabView *t = activeTab())
            t->openSelected();
    });
    act("document-open", "open-default", [this] { openFiles(false); });
    act("document-open", "open-with", [this] { openWith(); });
    act("tab-new", "open-in-new-tab", [this] {
        for (const QString &enc : chosenFolders())
            m_active->openTab(enc);
    }, {QKeySequence(Qt::CTRL | Qt::Key_Enter)});
    act("view-split-left-right", "open-in-other", [this] { openInOther(); });
    act("search", "quick-open", [this] { quickOpen(); });
    act("configure", "preferences", [this] { showSettings(); });
    act("utilities-terminal", "terminal", [this] { openTerminal(); });
    act("vscode", "open-vscode", [this] { openVsCode(); });
    // VS Code's own icon where installed (its packages name it differently), else a code icon.
    findChild<QAction *>(QStringLiteral("open-vscode"))->setIcon([] {
        for (const char *name : {"vscode", "visual-studio-code", "com.visualstudio.code", "code-oss"})
            if (QIcon::hasThemeIcon(QString::fromLatin1(name)))
                return QIcon::fromTheme(QString::fromLatin1(name));
        return QIcon::fromTheme(QStringLiteral("code-context"));
    }());
    act("bookmark-new", "add-favorite", [this] { addFavorite(); });
    act("edit-select-all", "select-all", [this] { if (auto *t = activeTab()) t->selectAll(); }, {QKeySequence::SelectAll});
    act("edit-select-invert", "select-invert", [this] { if (auto *t = activeTab()) t->invertSelection(); });
    act("view-filter", "filter", [this] { if (auto *t = activeTab()) t->toggleFilter(); });
    act("tab-new", "new-tab", [this] { if (auto *t = activeTab()) m_active->openTab(take(shellship_tab_copy(t->id()))); });
    act("tab-close", "close-tab", [this] { if (m_active) m_active->closeCurrent(); });
    act("tab-close-other", "close-other-tabs", [this] { if (m_active) m_active->closeOthers(); });
    act("tab-duplicate", "duplicate-tab", [this] { if (auto *t = activeTab()) m_active->openTab(take(shellship_tab_copy(t->id()))); });
    act("configure", "tab-options", [this] {
        if (auto *t = activeTab()) {
            shellship_tool_tab_options(t->id());
            showTool();
        }
    });
    act("view-split-left-right", "tab-to-other", [this] { if (auto *t = activeTab()) otherPane()->openTab(t->encoded()); });
    act("window-pin", "pin-tab", [this] { if (auto *t = activeTab()) shellship_tab_pin(t->id(), !shellship_tab_pinned(t->id())); })->setCheckable(true);
    act("go-previous", "back", [this] { if (auto *t = activeTab()) t->back(); });
    act("go-next", "forward", [this] { if (auto *t = activeTab()) t->forward(); });
    act("go-up", "go-up", [this] { if (auto *t = activeTab()) t->up(); });
    act("view-refresh", "reload", [this] { if (auto *t = activeTab()) t->reload(); });
    act("network-connect", "connect", [this] { quickConnect(m_active); });
    act("network-server", "manage-connections", [this] { connectDialog(m_active, QLatin1String("")); });
    act("go-home", "go-home", [this] { if (auto *t = activeTab()) t->navigate(QStringLiteral("local|") + QDir::homePath()); });
    act("edit-copy-path", "copy-path", [this] { copyPath(); });
    act("application-exit", "quit", [this] { close(); });
    act("document-properties", "get-info", [this] { getInfo(); });
    act("document-encrypt", "checksums", [this] { checksums(); });
    act("document-preview", "preview", [this] { preview(); }, {Qt::Key_Space});
    act("folder-sync", "sync", [this] { compareAndSync(); });
    QAction *saved = act("folder-saved-search", "saved", [this] {
        shellship_tool_saved();
        showTool();
    });
    connect(m_kept, &QToolButton::clicked, saved, &QAction::trigger);
    act("dialog-password", "ssh-keys", [this] { sshKeys(QString()); });
    act("list-add", "new-key", [this] { sshKeys(QStringLiteral("new-key")); });
    act("document-import", "import-key", [this] { sshKeys(QStringLiteral("import-key")); });
    act("network-server", "known-hosts", [this] { sshKeys(QStringLiteral("known-hosts")); });
    act("document-encrypt", "key-settings", [this] { showSettings(QStringLiteral("keys")); });
    act("project-development", "workspaces", [this] { workspaces(); });
    act("edit-select", "quick-select", [this] { if (auto *t = activeTab()) quickSelect(t, this); });
    act("network-disconnect", "disconnect", [this] {
        if (auto *t = activeTab(); t && t->remote())
            shellship_disconnect(utf8(take(shellship_location_server(utf8(t->encoded()).constData()))).constData());
        else
            toast(tr("This tab is not on a server"));
    });
    act("network-server", "connection-settings", [this] { connectionSettings(); });
    act("help-about", "server-information", [this] { serverInformation(); });
    act("view-list-text", "show-log", [this] { LogWindow::present(this); });
    act("help-keyboard-shortcuts", "shortcuts", [this] {
        auto *d = new ShortcutsDialog(this);
        connect(d, &ShortcutsDialog::change, this, [this] { showSettings(QStringLiteral("shortcuts")); });
        d->setAttribute(Qt::WA_DeleteOnClose);
        d->open();
    }, {QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_Question)});
    m_syncBrowsing = act("view-split-left-right", "sync-browsing", [] {});
    m_syncBrowsing->setCheckable(true);
    connect(m_syncBrowsing, &QAction::toggled, this, [this](bool on) { toast(on ? tr("Sync Browsing on: steps repeat in the other pane") : tr("Sync Browsing off")); });
    m_marking = act("vcs-diff", "mark-differences", [] {});
    m_marking->setCheckable(true);
    connect(m_marking, &QAction::toggled, this, [this](bool on) {
        if (!on)
            for (TabView *t : TabView::all())
                t->setMarks(nullptr);
        markDifferences();
    });
    act("object-flip-horizontal", "swap-panes", [this] { swapPanes(); });
    m_layouts = new QActionGroup(this);
    for (const auto &[action, id] : {std::pair{"panes::side", "side"}, std::pair{"panes::stacked", "stacked"}, std::pair{"panes::one", "one"}}) {
        QAction *a = act("", action, [id] { shellship_set_setting("panes", id); });
        a->setCheckable(true);
        a->setData(QString::fromLatin1(id));
        m_layouts->addAction(a);
    }
    // Views: list, icons, columns (Ctrl+1/2/3).
    auto *views = new QActionGroup(this);
    const struct { const char *icon, *action, *id; } modes[] = {
        {"view-list-details", "view-mode::list", "list"},
        {"view-list-icons", "view-mode::icons", "icons"},
        {"view-file-columns", "view-mode::columns", "columns"},
    };
    for (const auto &m : modes) {
        QAction *a = act(m.icon, m.action, [] {});
        a->setCheckable(true);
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

    m_hidden = act("view-hidden", "show-hidden", [] {});
    m_hidden->setCheckable(true);
    connect(m_hidden, &QAction::triggered, this, [this](bool on) {
        if (TabView *t = activeTab())
            shellship_view_set(t->id(), "show-hidden", on ? "true" : "false");
    });
    act("view-list-details", "view-options", [this] {
        if (TabView *t = activeTab()) {
            auto *d = new ViewOptions(t->id(), this);
            d->setAttribute(Qt::WA_DeleteOnClose);
            d->open();
        }
    });
    buildViewMenus();
    m_browsingTexts = browsingTexts();
    connect(Hub::instance(), &Hub::settingsChanged, this, &MainWindow::settingsChanged);
    m_sidebarAction = act("sidebar-show", "show-sidebar", [] {});
    m_sidebarAction->setIcon(QIcon::fromTheme(QStringLiteral("sidebar-show"), QIcon::fromTheme(QStringLiteral("sidebar-expand-left"))));
    m_sidebarAction->setCheckable(true);
    connect(m_sidebarAction, &QAction::toggled, m_sidebar, &QWidget::setVisible);
    m_transfersAction = act("folder-download", "show-transfers", [] {});
    m_transfersAction->setCheckable(true);
    connect(m_transfersAction, &QAction::toggled, m_transfers, &QWidget::setVisible);

    // The menu bar and the toolbar: shown or hidden, remembered. Ctrl+M as in
    // KDE applications; while either is hidden the file list's right-click
    // menu offers it back, so neither can be lost.
    const ToolLayout bars = ToolLayout::load();
    m_menuBarAction = act("show-menu", "show-menu-bar", [] {});
    m_menuBarAction->setCheckable(true);
    m_menuBarAction->setChecked(bars.menuBar);
    connect(m_menuBarAction, &QAction::toggled, this, [this](bool on) {
        shellship_toolbar_set("menu-bar", on ? "true" : "false");
        menuBar()->setVisible(on);
        if (!on)
            toast(tr("Menu bar hidden: ☰ › Show Menu Bar shows it again"));
        toolbarChanged();
    });
    m_toolbarAction = act("configure-toolbars", "show-toolbar", [] {});
    m_toolbarAction->setCheckable(true);
    m_toolbarAction->setChecked(bars.visible);
    connect(m_toolbarAction, &QAction::toggled, this, [this](bool on) {
        shellship_toolbar_set("visible", on ? "true" : "false");
        m_toolbar->setVisible(on);
        dressTop();
        if (!on)
            toast(tr("Toolbar hidden: Settings › Show Toolbar shows it again"));
    });
    m_statusAction = act("kt-show-statusbar", "show-status-bar", [] {});
    m_statusAction->setCheckable(true);
    m_statusAction->setChecked(shellship_setting_bool("status-bar"));
    connect(m_statusAction, &QAction::toggled, this, [this](bool on) {
        shellship_set_setting_bool("status-bar", on);
        showStatus();
    });
    statusBar()->setContextMenuPolicy(Qt::ActionsContextMenu);
    statusBar()->addAction(m_statusAction);
    for (Pane *p : m_panes)
        p->statusLine()->addAction(m_statusAction);
    act("configure-toolbars", "customize-toolbar", [this] { showSettings(QStringLiteral("toolbar")); });
    act("system-run", "edit-commands", [this] { showSettings(QStringLiteral("commands")); });
    act("help-about", "about", [this] {
        const QStringList f = take(shellship_about()).split(QLatin1Char('\n'));
        MessageBox box(QMessageBox::NoIcon, tr("About ShellShip"), QStringLiteral("<h3>%1 %2</h3><p>%3</p><p>%4<br><a href=\"%5\">%6</a></p><p>%7<br>Qt %8</p>")
                               .arg(f.value(0), f.value(1), f.value(2), f.value(3), f.value(4), f.value(5), f.value(6), QString::fromLatin1(qVersion())), QMessageBox::Ok, this);
        box.setTextFormat(Qt::RichText);
        box.setIconPixmap(windowIcon().pixmap(64));
        box.exec();
    });

    m_commands = new QMenu(tr("&Commands"), this);
    m_tags = new QMenu(tr("Tags"), this);
    m_tags->setObjectName(QStringLiteral("menu-tags"));
    m_tags->setIcon(QIcon::fromTheme(QStringLiteral("tag")));
    connect(m_tags, &QMenu::aboutToShow, this, &MainWindow::fillTags);
    m_commands->setObjectName(QStringLiteral("menu-commands"));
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
        // The item under the pointer, if any: its widget has its place.
        QWidget *w = m_toolbar->childAt(pos);
        while (w && w != m_toolbar && !w->property("tbItem").isValid())
            w = w->parentWidget();
        QMenu *menu = toolbarMenu(w && w != m_toolbar ? w->property("tbItem").toString() : QString());
        menu->setAttribute(Qt::WA_DeleteOnClose);
        menu->popup(m_toolbar->mapToGlobal(pos));
    });
    m_favorites = new ButtonMenu(tr("&Favorites"), this);
    m_favorites->setIcon(QIcon::fromTheme(QStringLiteral("starred")));
    connect(m_favorites, &QMenu::aboutToShow, this, &MainWindow::fillFavoritesMenu);
    connect(m_favorites, &ButtonMenu::changed, this, &MainWindow::fillFavoritesMenu);
    connect(m_favorites, &ButtonMenu::editRequested, this, &MainWindow::editFavorite);

    m_favorites->setObjectName(QStringLiteral("menu-favorites"));
    m_allConnections = new ButtonMenu(tr("All Connections"), this);
    m_allConnections->setObjectName(QStringLiteral("menu-connections"));
    m_allConnections->setIcon(QIcon::fromTheme(QStringLiteral("network-server")));
    connect(m_allConnections, &QMenu::aboutToShow, this, [this] {
        m_allConnections->clear();
        fillMenu(m_allConnections, "connections");
        const QString style = take(shellship_group_style());
        const QList<QAction *> all = m_allConnections->actions();
        bool named = false;
        for (int i = 0; i < all.size(); ++i) {
            const auto begins = [&all](int n) { return n == 0 || n == all.size() || all[n]->property("heading").toBool(); };
            named = named || all[i]->property("heading").toBool();
            // Those without a group are only a block of their own.
            if (named || style == QLatin1String("blocks"))
                all[i]->setProperty("group", style);
            all[i]->setProperty("first", begins(i));
            all[i]->setProperty("last", begins(i + 1));
        }
    });
    connect(m_allConnections, &ButtonMenu::changed, this, &MainWindow::showTopConnections);
    m_connections = new ButtonMenu(this);
    fillMenu(m_connections, "connections-button");
    // The ☰ menu, as Dolphin's.
    m_appMenu = new QMenu(this);
    fillMenu(m_appMenu, "main");

    buildMenuBar();
    rebuildToolbar();
}

// The menu bar, as in KDE applications (Ctrl+M shows or hides it). Plasma's
// title-bar menu button and global menu show these menus too.
void MainWindow::buildMenuBar() {
    QMenuBar *bar = menuBar();
    fillMenu(bar, "bar");
    // Right-click on the bar: the toolbar menu (createPopupMenu).
    bar->setVisible(m_menuBarAction->isChecked());
}

// The toolbar from the settings: left zone, centre zone (centred), right
// zone, then ☰. Rebuilt whenever they change.
void MainWindow::rebuildToolbar() {
    const ToolLayout l = ToolLayout::load();
    m_toolbar->clear();
    if (m_menuButton) {
        m_menuButton->hide();
        m_menuButton->deleteLater();
    }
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
    auto tag = [](QWidget *w, int zone, int index) { w->setProperty("tbItem", QStringLiteral("%1:%2").arg(QLatin1String(ZONE_IDS[zone])).arg(index)); };
    auto spacer = [this](bool flexible) {
        auto *w = new QWidget(m_toolbar);
        if (flexible)
            w->setSizePolicy(QSizePolicy::Expanding, QSizePolicy::Expanding);
        else
            w->setFixedSize(14, 14);
        return w;
    };
    auto button = [this](QAction *a, const QByteArray &icon, const QString &text, const QString &tip, Qt::ToolButtonStyle style) {
        auto *b = new QToolButton(m_toolbar);
        b->setAutoRaise(true);
        b->setIcon(look::tool(icon));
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
                QToolButton *b = button(a, it->icon, it->text(), QString::fromUtf8(it->tooltip), vertical ? Qt::ToolButtonIconOnly : ::toolButtonStyle(*it, l.style));
                tag(b, z, i);
                m_toolbar->addWidget(b);
                break;
            }
            case ToolItem::BackForward:
                for (const char *name : {"back", "forward"}) {
                    QAction *a = findChild<QAction *>(QString::fromLatin1(name));
                    QToolButton *b = button(a, name, a->text(), a->text(), Qt::ToolButtonIconOnly);
                    tag(b, z, i);
                    m_toolbar->addWidget(b);
                }
                break;
            case ToolItem::Views:
                for (int v = 0; v < 3; ++v) {
                    QAction *a = m_viewActions[v];
                    static const char *const icons[] = {"view-list", "view-icons", "view-columns"};
                    QToolButton *b = button(a, icons[v], a->text(), a->text() + QStringLiteral(" (") + a->shortcut().toString(QKeySequence::NativeText) + QLatin1Char(')'),
                                            Qt::ToolButtonIconOnly);
                    tag(b, z, i);
                    m_toolbar->addWidget(b);
                }
                break;
            case ToolItem::Favorites:
            case ToolItem::Connections: {
                auto *b = new QToolButton(m_toolbar);
                b->setAutoRaise(true);
                b->setIcon(look::tool(it->icon));
                b->setText(it->text());
                b->setToolTip(QString::fromUtf8(it->tooltip));
                b->setPopupMode(QToolButton::InstantPopup);
                b->setToolButtonStyle(vertical ? Qt::ToolButtonIconOnly : ::toolButtonStyle(*it, l.style));
                b->setIconSize(m_toolbar->iconSize());
                b->setMenu(it->kind == ToolItem::Favorites ? m_favorites : m_connections);
                tag(b, z, i);
                m_toolbar->addWidget(b);
                break;
            }
            case ToolItem::Search: {
                // At the side there is only room for the icons.
                if (vertical) {
                    QToolButton *b = button(findChild<QAction *>(QStringLiteral("find")), it->icon, it->text(), QString::fromUtf8(it->tooltip), Qt::ToolButtonIconOnly);
                    tag(b, z, i);
                    m_toolbar->addWidget(b);
                    break;
                }
                auto *e = new QLineEdit(m_toolbar);
                e->setPlaceholderText(it->text());
                e->setClearButtonEnabled(false);
                e->addAction(look::tool(it->icon), QLineEdit::LeadingPosition);
                e->setToolTip(QString::fromUtf8(it->tooltip));
                e->setMinimumWidth(ui::chars(24));
                e->setMaximumWidth(ui::chars(55));
                e->setSizePolicy(QSizePolicy::Preferred, QSizePolicy::Fixed);
                // It narrows the active tab, whose text it shows. Return looks in everything below the folder.
                m_search = e;
                connect(e, &QLineEdit::textEdited, this, [this](const QString &text) {
                    if (TabView *t = activeTab())
                        t->setFilter(text);
                });
                connect(e, &QLineEdit::returnPressed, this, [this, e] {
                    const QString text = e->text().trimmed();
                    TabView *t = activeTab();
                    if (text.isEmpty() || !t)
                        return;
                    t->closeFilter();
                    find(text);
                });
                for (const Qt::Key key : {Qt::Key_Escape, Qt::Key_Down}) {
                    connect(new QShortcut(key, e, nullptr, nullptr, Qt::WidgetShortcut), &QShortcut::activated, this, [this, key] {
                        TabView *t = activeTab();
                        if (!t)
                            return;
                        if (key == Qt::Key_Escape)
                            t->closeFilter();
                        t->focusList();
                    });
                }
                showFilter();
                tag(e, z, i);
                m_toolbar->addWidget(e);
                break;
            }
            case ToolItem::Space:
            case ToolItem::FlexSpace: {
                QWidget *w = spacer(it->kind == ToolItem::FlexSpace);
                tag(w, z, i);
                m_toolbar->addWidget(w);
                break;
            }
            case ToolItem::Separator:
                tag(m_toolbar->widgetForAction(m_toolbar->addSeparator()), z, i);
                break;
            }
        }
    }
    if (!l.zones[1].isEmpty() && l.zones[2].isEmpty())
        m_toolbar->addWidget(spacer(true));
    if (shellship_menu_button_in_toolbar(true, m_menuBarAction->isChecked())) {
        m_menuButton = new QToolButton(m_toolbar);
        m_menuButton->setObjectName(QStringLiteral("menu-button"));
        m_menuButton->setIcon(look::tool("menu"));
        m_menuButton->setToolTip(tr("Menu"));
        m_menuButton->setPopupMode(QToolButton::InstantPopup);
        m_menuButton->setMenu(m_appMenu);
        m_menuButton->setAutoRaise(true);
        m_menuButton->setIconSize(m_toolbar->iconSize());
        BarEnd::of(m_toolbar)->add(m_menuButton, true);
    }
    m_toolbar->setVisible(m_toolbarAction->isChecked());
    dressTop();
}

// The bar on top has the window's buttons, and the window is moved by it.
void MainWindow::dressTop() {
    const bool blend = ToolLayout::load().blend;
    if (blend && !m_top)
        m_top = new WindowTop(this);
    else if (!blend && m_top)
        delete std::exchange(m_top, nullptr);
    if (!m_top && !m_icon) {
        m_icon = programIcon(this, false);
        menuBar()->setCornerWidget(m_icon, Qt::TopLeftCorner);
        m_icon->show();
    }
    if (!m_top)
        return;
    delete m_icon;
    m_top->place(menuBar(), m_menuBarAction->isChecked(), m_toolbar, m_toolbarAction->isChecked() && toolBarArea(m_toolbar) == Qt::TopToolBarArea);
}

// `place`: of the item under the pointer.
QMenu *MainWindow::toolbarMenu(const QString &place) {
    auto *all = new QMenu(this);
    QList<QMenu *> open{all};
    for (const QString &line : take(shellship_toolbar_menu(utf8(place).constData())).split(QChar(0x1e), Qt::SkipEmptyParts)) {
        const QStringList f = line.split(QChar(0x1f));
        QMenu *menu = open.last();
        if (f[0] == QLatin1String("line")) {
            menu->addSeparator();
        } else if (f[0] == QLatin1String("end")) {
            open.removeLast();
        } else if (f[0] == QLatin1String("sub")) {
            open << menu->addMenu(f[1]);
        } else if (f[0] == QLatin1String("action")) {
            menu->addAction(findChild<QAction *>(f[1]));
        } else {
            QAction *a = menu->addAction(plain(f[2]), this, [this, place, id = f[1]] {
                shellship_toolbar_act(utf8(place).constData(), utf8(id).constData());
                toolbarChanged();
            });
            if (f[3].isEmpty())
                continue;
            auto *choice = menu->findChild<QActionGroup *>(Qt::FindDirectChildrenOnly);
            a->setCheckable(true);
            a->setChecked(f[3] == QLatin1String("1"));
            (choice ? choice : new QActionGroup(menu))->addAction(a);
        }
    }
    return all;
}

QMenu *MainWindow::createPopupMenu() { return toolbarMenu(QString()); }

// The toolbar settings changed (its menu, the Settings).
void MainWindow::toolbarChanged() {
    // Later: this can run from a button of the toolbar being rebuilt.
    QTimer::singleShot(0, this, [this] { rebuildToolbar(); });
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
    connect(view, &TabView::moved, this, [this, view](const QString &from, const QString &to) {
        mirror(view, from, to);
        if (view == activeTab())
            showView();
    });
    connect(view, &TabView::filterChanged, this, &MainWindow::showFilter);
    connect(view, &TabView::loaded, this, [this, view] {
        if (view == m_panes[0]->current() || view == m_panes[1]->current())
            markDifferences();
    });
    connect(view, &TabView::viewChanged, this, [this, view] {
        if (view == activeTab())
            showView();
    });
}

// The search field has the text of the active tab.
void MainWindow::showFilter() {
    TabView *t = m_active ? activeTab() : nullptr;
    const QString text = t ? t->filter() : QString();
    if (m_search && m_search->text() != text)
        m_search->setText(text);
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
    showFilter();
}

void MainWindow::openHere(const QString &encoded) {
    if (!openPair(encoded, false) && m_active)
        m_active->openLocation(encoded);
}

// A favorite with a folder for each pane. False: it is something else.
bool MainWindow::openPair(const QString &id, bool newTab) {
    const QStringList both = take(shellship_pair(utf8(id).constData())).split(QChar(0x1f));
    if (both.size() != 2)
        return false;
    for (int i = 0; i < 2; ++i) {
        if (newTab)
            m_panes[i]->openTab(both[i]);
        else
            m_panes[i]->openLocation(both[i]);
    }
    return true;
}

// ---- dialogs ------------------------------------------------------------------------------

// The connections (Ctrl+K), with `label` in the form or a new one. The server
// opens in a new tab of `pane`.
void MainWindow::connectDialog(Pane *pane, const QString &label) {
    if (!pane)
        pane = m_panes[0];
    present(new ConnectionWindow(label, this), pane);
}

// Connect to Server…
void MainWindow::quickConnect(Pane *pane) {
    if (!pane)
        pane = m_panes[0];
    auto *d = new QuickConnect(this);
    connect(d, &QuickConnect::more, this, [this, pane] { connectDialog(pane, QString()); });
    present(d, pane);
}

template <typename Window> void MainWindow::present(Window *d, Pane *pane) {
    d->setAttribute(Qt::WA_DeleteOnClose);
    connect(d, &Window::connectTo, this, [this, pane](const QString &server, const QString &local) {
        // The other pane first: the server's tab is the one to work in.
        if (!local.isEmpty())
            m_panes[pane == m_panes[0] ? 1 : 0]->openLocation(local);
        activate(pane);
        pane->openTab(server);
    });
    connect(d, &Window::closed, this, [](const QString &server) {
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
    auto *edit = new QLineEdit(initial, &d);
    layout->addWidget(edit);
    QLabel *note = ui::problem(&d);
    layout->addWidget(note);
    QPushButton *ok;
    layout->addWidget(ui::answer(&d, button, &ok));
    auto check = [&] {
        const QString t = edit->text();
        const QString problem = take(shellship_name_problem(view->id(), utf8(t).constData(), utf8(initial).constData(), rename));
        ui::showProblem(note, t.isEmpty() ? QString() : problem);
        ok->setEnabled(problem.isEmpty() && !(rename && t.trimmed() == initial));
    };
    connect(edit, &QLineEdit::textChanged, &d, check);
    check();
    // The name without its extension, as Dolphin selects it.
    const qsizetype dot = initial.lastIndexOf(QLatin1Char('.'));
    edit->setSelection(0, selectStem && dot > 0 ? dot : initial.size());
    ui::size(&d, "answer");
    if (d.exec() != QDialog::Accepted)
        return QString();
    return edit->text().trimmed();
}

void MainWindow::fillFavoritesMenu() {
    m_favorites->clear();
    for (const QString &line : take(shellship_places()).split(QLatin1Char('\n'), Qt::SkipEmptyParts)) {
        const QStringList f = line.split(QLatin1Char('\t'));
        if (f.value(4) != QLatin1String("place"))
            continue;
        QAction *a = m_favorites->addFavorite(look::named(f[2]), plain(f[0]), f[3]);
        connect(a, &QAction::triggered, this, [this, enc = f[3]] { openHere(enc); });
    }
    m_favorites->addSeparator();
    m_favorites->addAction(findChild<QAction *>(QStringLiteral("add-favorite")));
}

void MainWindow::addFavorite() {
    TabView *l = m_panes[0]->current(), *r = m_panes[1]->current();
    if (!l || !r)
        return;
    shellship_tool_add_favorite(l->id(), r->id(), m_active == m_panes[1] ? 1 : 0);
    showTool();
}

void MainWindow::editFavorite(const QString &id) {
    if (shellship_tool_edit_favorite(utf8(id).constData()))
        showTool();
}

void MainWindow::quickOpen() {
    TabView *a = activeTab();
    TabView *o = otherPane()->current();
    if (!a)
        return;
    auto *q = new QuickOpen(a->id(), o ? o->id() : 0, QString(), this);
    q->setAttribute(Qt::WA_DeleteOnClose);
    connect(q, &QuickOpen::chosen, this, [this](const QString &enc, const QString &name) {
        TabView *t = activeTab();
        if (!t)
            return;
        if (name.isEmpty())
            openHere(enc);
        else
            t->navigateSelecting(enc, name);
        t->focusList();
    });
    q->open();
}

void MainWindow::showSettings(const QString &page) {
    auto *d = new SettingsDialog(this, page);
    d->setAttribute(Qt::WA_DeleteOnClose);
    d->open();
}

// Settings changed, in the Settings window, a menu or an import.
void MainWindow::settingsChanged(const QString &kind) {
    if (kind == QLatin1String("Theme")) {
        look::apply();
        for (Pane *p : m_panes)
            p->applyLook();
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
    } else if (kind == QLatin1String("Keys")) {
        for (auto a = m_fixedKeys.keyBegin(); a != m_fixedKeys.keyEnd(); ++a)
            setKeys(*a);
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
    } else if (kind == QLatin1String("Favorites")) {
        showView();
        if (m_sidebar->isVisible())
            m_sidebar->reload();
    }
}

// The settings that the texts of the rows depend on.
QString MainWindow::browsingTexts() {
    return take(shellship_setting("parent-row")) + take(shellship_setting("relative-dates")) + take(shellship_setting("binary-sizes"));
}

// ---- files ---------------------------------------------------------------------------------

void MainWindow::openFile(const QString &encoded, bool editor) { shellship_open_file(utf8(encoded).constData(), editor); }

void MainWindow::openFiles(bool editor) {
    TabView *t = activeTab();
    if (!t)
        return;
    const QVector<FileItem> all = t->selectedItems();
    if (std::all_of(all.begin(), all.end(), [](const FileItem &f) { return f.isDir; }))
        return toast(tr("Select a file to open"));
    const QVector<quint32> idx = t->selectedIndices();
    shellship_open_files(t->id(), idx.constData(), idx.size(), editor);
}

void MainWindow::openAll() {
    const QVector<FileItem> all = activeTab()->selectedItems();
    const bool files = std::any_of(all.begin(), all.end(), [](const FileItem &f) { return !f.isDir; });
    const bool folders = std::any_of(all.begin(), all.end(), [](const FileItem &f) { return f.isDir; });
    const QStringList places = chosenFolders();
    if (files || !folders)
        openFiles(shellship_double_click_edits());
    if (folders)
        for (const QString &enc : places)
            m_active->openTab(enc);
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
    auto *content = new QWidget(&d);
    auto *rows = new QVBoxLayout(content);
    for (const QString &line : take(shellship_copying_rows()).split(QChar(0x1e), Qt::SkipEmptyParts))
        rows->addWidget(new OptionRow(line.split(QChar(0x1f)), OptionRow::Copy, content));
    rows->addStretch(1);
    l->addWidget(ui::scrolled(content, &d), 1);
    l->addWidget(ui::answer(&d, tr("Copy")));
    ui::size(&d, "form");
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
    m_statusAction->setChecked(shellship_setting_bool("status-bar"));
    showStatus();
}

void MainWindow::swapPanes() {
    const QList<int> sizes = m_split->sizes();
    m_split->insertWidget(0, m_panes[1]);
    std::swap(m_panes[0], m_panes[1]);
    for (int i = 0; i < 2; ++i)
        m_panes[i]->setSide(i);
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
    findChild<QAction *>(QStringLiteral("pin-tab"))->setChecked(shellship_tab_pinned(t->id()));
    QMenu menu(this);
    fillMenu(&menu, "tab");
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

void MainWindow::find(const QString &name) {
    if (TabView *t = activeTab()) {
        shellship_tool_find(t->id(), utf8(name).constData());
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

// A name as the text of a menu entry, where & marks a key.

// A menu of actions.rs. One is a menu or the menu bar.
void MainWindow::fillMenu(QWidget *at, const char *name, int facts) {
    auto *bar = qobject_cast<QMenuBar *>(at);
    QList<QMenu *> open{qobject_cast<QMenu *>(at)};
    for (const QString &line : take(shellship_menu(name, facts)).split(QChar(0x1e), Qt::SkipEmptyParts)) {
        const QStringList f = line.split(QChar(0x1f));
        QMenu *menu = open.last();
        if (f[0] == QLatin1String("line")) {
            menu->addSeparator();
        } else if (f[0] == QLatin1String("end")) {
            open.removeLast();
        } else if (f[0] == QLatin1String("sub")) {
            auto *sub = new ButtonMenu(menu ? f[1] : QLatin1Char('&') + f[1], at);
            menu ? menu->addMenu(sub) : bar->addMenu(sub);
            open << sub;
        } else if (f[0] == QLatin1String("heading")) {
            // Drawn by the style.
            QAction *a = menu->addAction(plain(f[1]));
            a->setEnabled(false);
            a->setProperty("heading", true);
        } else if (f[0] == QLatin1String("site")) {
            if (auto *m = qobject_cast<ButtonMenu *>(menu))
                addSite(m, nullptr, f);
        } else if (f[0] == QLatin1String("own") && f[1] == QLatin1String("top-connections")) {
            // In front of the line that follows, each time the menu opens.
            if (auto *m = qobject_cast<ButtonMenu *>(menu)) {
                QAction *line = m->addSeparator();
                m_tops.append({m, line});
                connect(m, &QMenu::aboutToShow, this, &MainWindow::showTopConnections);
                connect(m, &ButtonMenu::changed, this, &MainWindow::showTopConnections);
            }
        } else if (f[0] == QLatin1String("own")) {
            if (auto *m = findChild<QMenu *>(QStringLiteral("menu-") + f[1]))
                menu->addMenu(m);
        } else if (QAction *a = findChild<QAction *>(f[1])) {
            if (a->text() == f[2]) {
                menu->addAction(a);
                continue;
            }
            // Called something else here, e.g. Path in the menu Copy as Text.
            QAction *other = menu->addAction(a->icon(), f[2], a, &QAction::trigger);
            other->setShortcuts(a->shortcuts());
            other->setShortcutContext(Qt::WidgetShortcut);
            other->setEnabled(a->isEnabled());
        }
    }
}

// A connection as an entry: the row of shellship_menu.
QAction *MainWindow::addSite(ButtonMenu *menu, QAction *before, const QStringList &f) {
    QAction *a = menu->addSite(before, look::named(f.value(4)), plain(f.value(2)), f.value(1), f.value(3) == QLatin1String("1"));
    connect(a, &QAction::triggered, this, [this, label = f.value(1)] { openHere(take(shellship_site_location(utf8(label).constData()))); });
    return a;
}

// Of the "+" beside the tabs of the active pane.
void MainWindow::fillNewTabMenu(QMenu *menu) {
    menu->clear();
    TabView *view = activeTab();
    fillMenu(menu, "new-tab", view && view->remote() ? SHELLSHIP_MENU_REMOTE : 0);
    for (const QString &row : take(shellship_menu("new-tab-connections", 0)).split(QChar(0x1e), Qt::SkipEmptyParts)) {
        const QStringList f = row.split(QChar(0x1f));
        QAction *a = menu->addAction(look::named(f.value(4)), plain(f.value(2)));
        connect(a, &QAction::triggered, this, [this, label = f.value(1)] { m_active->openTab(take(shellship_site_location(utf8(label).constData()))); });
    }
}

// The pinned and the most used connections, in the menus that have them.
void MainWindow::showTopConnections() {
    m_tops.removeIf([](const Top &t) { return !t.menu; });
    const QStringList rows = take(shellship_menu("top-connections", 0)).split(QChar(0x1e), Qt::SkipEmptyParts);
    for (Top &t : m_tops) {
        if (rows == t.rows)
            continue;
        t.rows = rows;
        qDeleteAll(t.entries);
        t.entries.clear();
        for (const QString &row : rows)
            t.entries << addSite(t.menu, t.line, row.split(QChar(0x1f)));
        t.line->setVisible(!rows.isEmpty());
    }
}

// Colour tags (local files: servers have no extended attributes over SFTP).
void MainWindow::fillTags() {
    m_tags->clear();
    TabView *view = activeTab();
    if (!view)
        return;
    const QVector<FileItem> sel = view->selectedItems();
    for (const QString &line : take(shellship_tag_colours()).split(QLatin1Char('\n'), Qt::SkipEmptyParts)) {
        const QString id = line.section(QLatin1Char('\t'), 0, 0);
        QAction *a = m_tags->addAction(FileModel::tagDots({id}), line.section(QLatin1Char('\t'), 1));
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

void MainWindow::contextMenu(TabView *view, const QPoint &pos, bool onItem) {
    QMenu menu(this);
    int facts = view->remote() ? SHELLSHIP_MENU_REMOTE : 0;
    if (onItem) {
        const QVector<FileItem> all = view->selectedItems();
        for (const FileItem &f : all)
            facts |= f.isDir ? SHELLSHIP_MENU_FOLDERS : SHELLSHIP_MENU_FILES;
        if (all.size() == 1 && all.first().isLink)
            facts |= SHELLSHIP_MENU_LINK;
        const QVector<quint32> chosen = view->selectedIndices();
        if (shellship_archives(view->id(), chosen.constData(), chosen.size(), false))
            facts |= SHELLSHIP_MENU_ARCHIVE;
        fillMenu(&menu, "selection", facts);
    } else {
        fillMenu(&menu, "folder", facts);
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
    QTimer::singleShot(0, this, [this] { quickConnect(m_active); });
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
    connect(w, &ToolWindow::started, this, [this] { m_transfersAction->setChecked(true); });
    connect(w, &ToolWindow::replaced, this, &MainWindow::showTool);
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
    const QVector<quint32> idx = activeTab()->selectedIndices();
    shellship_tool_sync(l->id(), r->id(), activeTab()->id(), idx.constData(), idx.size());
    showTool();
}

void MainWindow::sshKeys(const QString &what) {
    TabView *t = activeTab();
    auto *d = new KeysWindow(t ? take(shellship_location_server(utf8(t->encoded()).constData())) : QString(), what, this);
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
    m_sortBy->setObjectName(QStringLiteral("menu-sort-by"));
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
    m_groupBy->setObjectName(QStringLiteral("menu-group-by"));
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
