// One half of the window: a tab bar ("+" and double-click on empty space open
// the favorites), the tabs' views, and a status line.
#pragma once

#include <QWidget>

#include "tabview.h"

class QLabel;
class QMenu;
class QStackedWidget;
class QTabBar;
class QToolButton;


class Pane : public QWidget {
    Q_OBJECT
public:
    explicit Pane(QWidget *parent = nullptr);

    TabView *current() const;
    TabView *openTab(const QString &encoded);
    void closeTab(int index);
    void closeCurrent();
    void setActive(bool active);
    bool isActive() const { return m_active; }
    // Open `encoded` here: in the current tab when it is on the same device,
    // otherwise in a new tab (so open connections stay).
    void openLocation(const QString &encoded);
    QStringList tabLocations() const;
    int currentIndex() const;
    void setCurrentTab(int index);
    // Replace all tabs (opening a workspace).
    void replaceTabs(const QStringList &encoded, int selected);
    QList<TabView *> tabs() const;

signals:
    void activated(Pane *pane);
    void fileOpened(const QString &encoded);
    // Ask the window for the Connect dialog (opens in this pane).
    void connectRequested(Pane *pane);
    // Another tab is in front.
    void tabShown();
    // A new tab: the window connects to its signals.
    void tabCreated(TabView *view);

protected:
    bool eventFilter(QObject *watched, QEvent *event) override;

private:
    void updateTab(TabView *view);
    void updateStatus();
    void fillPlacesMenu(QMenu *menu);
    void popupPlaces(const QPoint &globalPos);

    QTabBar *m_tabs;
    QToolButton *m_add;
    QStackedWidget *m_stack;
    QLabel *m_status;
    bool m_active = false;
};
