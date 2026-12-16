// The window: a toolbar, the sidebar (F9), two panes, the transfers panel,
// and the actions on files (copy, move, delete, rename, new folder, edit).
#pragma once

#include <QMainWindow>

#include "tabview.h"

class QAction;
class QLabel;
class QSplitter;
class QToolButton;
class Pane;
class Sidebar;

class TransfersPanel;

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

private:
    void buildToolbar();
    void buildActions();
    void restoreSession(const QStringList &open);
    void saveSession();
    void watchTab(TabView *view);
    void activate(Pane *pane);
    void openHere(const QString &encoded);

    void connectDialog(Pane *pane);
    void openFile(const QString &encoded, bool editor);
    void openSelection(bool editor);
    void copyToOther(bool move);
    void transferAnswer(int result, quint64 plan, const QString &heading, const QString &body);
    void dropOn(TabView *view, const QString &payload, bool move);
    void deleteSelection(bool permanent);
    void newFolder();
    void renameSelection();
    // A name, checked as it is typed; empty if cancelled.
    QString askName(TabView *view, const QString &title, const QString &button, const QString &initial, bool rename, bool selectStem);
    void contextMenu(TabView *view, const QPoint &pos, bool onItem);
    void fillFavoritesMenu();
    void quickOpen(const QString &initial = QString());
    void showSettings();
    void openTerminal();
    void openVsCode();
    void toggleFavorite();
    void copyPath();
    void getInfo();
    void preview();
    void compareAndSync();
    void sshKeys();
    void workspaces();
    void encoding();
    void openWorkspace(const QString &name);
    void mirror(TabView *view, const QString &from, const QString &to);
    void filterTag(const QString &tag);
    void columnsChanged();

    Pane *m_panes[2];
    Pane *m_active = nullptr;
    QSplitter *m_vertical;
    Sidebar *m_sidebar;
    TransfersPanel *m_transfers;
    QToolButton *m_transfersButton;
    QMenu *m_favorites;
    QAction *m_hidden;
    QAction *m_sidebarAction;
    QAction *m_transfersAction;
    bool m_quitConfirmed = false;
    QAction *m_syncBrowsing;
    TabView::ViewMode m_viewMode = TabView::List;
    QString m_tag;
};
