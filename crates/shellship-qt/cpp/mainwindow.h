// The window: a toolbar, the sidebar (F9), two panes, the transfers panel,
// and the actions on files (copy, move, delete, rename, new folder, edit).
#pragma once

#include <QHash>
#include <QKeySequence>
#include <QMainWindow>
#include <QLineEdit>
#include <QPointer>

#include "tabview.h"

class QAction;
class QActionGroup;
class QLabel;
class QSplitter;
class QToolButton;
class QToolBar;
class ButtonMenu;
class QMenu;
class Pane;
class Sidebar;

class TransfersPanel;
class WindowTop;

class MainWindow : public QMainWindow {
    Q_OBJECT
public:
    explicit MainWindow(const QStringList &open, QWidget *parent = nullptr);

    Pane *activePane() const { return m_active; }
    Pane *otherPane() const;
    TabView *activeTab() const;

    // From the Rust side.
    void toast(const QString &text);
    void jobsChanged();
    void folderChanged(const QString &encoded);

    // From D-Bus (other launches): bring the window up, open locations in new
    // tabs of the active pane, show the Connect dialog.
    void present();
    void openLocations(const QStringList &encoded);
    void showConnect();

protected:
    void closeEvent(QCloseEvent *event) override;
    // Right-click on the toolbar or menu bar: the toolbar menu.
    QMenu *createPopupMenu() override;

private:
    void buildToolbar();
    void rebuildToolbar();
    void buildMenuBar();
    // The toolbar menu; `item`/`zone`/`index`: the toolbar item right-clicked, if any.
    QMenu *toolbarMenu(const QString &place);
    void toolbarChanged();
    void commandsChanged();
    void buildActions();
    void restoreSession(const QStringList &open);
    void saveSession();
    void watchTab(TabView *view);
    void activate(Pane *pane);
    void openHere(const QString &encoded);

    void connectDialog(Pane *pane, const QString &label);
    void quickConnect(Pane *pane);
    template <typename Window> void present(Window *d, Pane *pane);
    void connectionSettings();
    void serverInformation();
    void openFile(const QString &encoded, bool editor);
    // The selected files.
    void openFiles(bool editor);
    // All that is selected, and it is not one item: files as the settings say, folders in new tabs.
    void openAll();
    void copyToOther(bool move);
    void copyWithOptions();
    void transferAnswer(int result, quint64 plan, const QString &heading, const QString &body);
    void dropOn(TabView *view, const QString &payload, bool move);
    void deleteSelection(bool permanent);
    enum { NewFolder, NewFile, FolderWith };
    void create(int kind);
    void find(const QString &name = QString());
    void newLink();
    QString selectedLink();
    void changeLink();
    void showOriginal();
    void compareFiles();
    void toClipboard(bool cut);
    void paste();
    void copyText(bool urls);
    void fillMenu(QWidget *at, const char *name, int facts = 0);
    void fillTags();
    void renameSelection();
    void compressSelection();
    void extractSelection();
    // A name, checked as it is typed; empty if cancelled.
    QString askName(TabView *view, const QString &title, const QString &button, const QString &initial, bool rename, bool selectStem);
    void contextMenu(TabView *view, const QPoint &pos, bool onItem);
    void fillFavoritesMenu();
    // A menu that is filled whenever it opens; `name`: in actions.rs.
    QAction *addSite(ButtonMenu *menu, QAction *before, const QStringList &f);
    void fillNewTabMenu(QMenu *menu);
    void showTopConnections();
    void tabMenu(const QPoint &pos);
    // The selected folders, or that of the tab.
    QStringList chosenFolders() const;
    void openInOther();
    void copyTo(bool move);
    void openWith();
    // Put the panes where the settings say.
    void arrange();
    void swapPanes();
    // Mark Differences, for the two tabs in front.
    void markDifferences();
    void quickOpen();
    void showFilter();
    void showSettings(const QString &page = QString());
    void settingsChanged(const QString &kind);
    static QString browsingTexts();
    QString m_browsingTexts;
    void openTerminal();
    void openVsCode();
    void addFavorite();
    void editFavorite(const QString &id);
    bool openPair(const QString &id, bool newTab);
    void copyPath();
    void getInfo();
    void checksums();
    void showTool();
    void duplicateSelection();
    void preview();
    void compareAndSync();
    void sshKeys(const QString &what);
    void workspaces();
    void openWorkspace(const QString &name);
    void mirror(TabView *view, const QString &from, const QString &to);
    void filterTag(const QString &tag);
    // The active tab's options in the menus and buttons.
    void showView();
    void buildViewMenus();

    // The left or upper one first.
    Pane *m_panes[2];
    QSplitter *m_split;
    Pane *m_active = nullptr;
    QSplitter *m_vertical;
    Sidebar *m_sidebar;
    TransfersPanel *m_transfers;
    void showKept();
    // Hidden by the user it still shows what runs and what has to be said.
    void showStatus();
    QAction *m_statusAction = nullptr;
    QString m_summary;
    // The bars as the title bar; null while the desktop draws one.
    WindowTop *m_top = nullptr;
    void dressTop();
    // In the menu bar, while m_top does not put it there.
    QPointer<QWidget> m_icon;
    QToolButton *m_kept = nullptr;
    QToolButton *m_transfersButton;
    ButtonMenu *m_favorites;
    ButtonMenu *m_connections;
    ButtonMenu *m_allConnections;
    // The menus with the pinned and most used connections: these entries, and the line below them.
    struct Top {
        QPointer<ButtonMenu> menu;
        QAction *line;
        QStringList rows{};
        QList<QAction *> entries{};
    };
    QList<Top> m_tops;
    QPointer<QLineEdit> m_search;
    QMenu *m_commands;
    QMenu *m_tags;
    QList<QAction *> m_ownCommands;
    // Keys of actions that the user cannot change.
    QHash<QAction *, QList<QKeySequence>> m_fixedKeys;
    void setKeys(QAction *action);
    QAction *m_hidden;
    QMenu *m_sortBy = nullptr;
    QMenu *m_groupBy = nullptr;
    QAction *m_sidebarAction;
    QAction *m_transfersAction;
    QAction *m_menuBarAction = nullptr;
    QAction *m_toolbarAction = nullptr;
    QToolBar *m_toolbar = nullptr;
    QMenu *m_appMenu = nullptr;
    QPointer<QToolButton> m_menuButton;
    QList<QAction *> m_viewActions;
    bool m_quitConfirmed = false;
    QAction *m_syncBrowsing;
    QAction *m_marking = nullptr;
    QActionGroup *m_layouts = nullptr;
    QString m_tag;
};
