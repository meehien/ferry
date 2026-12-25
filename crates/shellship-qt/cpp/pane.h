// One half of the window: a tab bar ("+" and double-click on empty space open
// the favorites), the tabs' views, and a status line.
#pragma once

#include <QWidget>

#include "tabview.h"

class QLabel;
class QRubberBand;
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
    // All but the one in front and those that are pinned.
    void closeOthers();
    void setActive(bool active);
    void showStatus(bool on);
    // Its menu has the actions of the widget.
    QWidget *statusLine() const;
    bool isActive() const { return m_active; }
    // Open `encoded` here: in the current tab when it is on the same device,
    // otherwise in a new tab (so open connections stay).
    void openLocation(const QString &encoded);
    // Another theme.
    void applyLook();
    QWidget *closeButton(int tab) const;
    void updateCloseButtons();
    // For the check of the layout
    Q_INVOKABLE QRect tabShape(int tab) const;
    // For the session and workspaces.
    QStringList storedTabs() const;
    int currentIndex() const;
    void setCurrentTab(int index);
    // Replace all tabs (opening a workspace).
    void replaceTabs(const QStringList &encoded, int selected);
    QList<TabView *> tabs() const;

signals:
    void activated(Pane *pane);
    void fileOpened(const QString &encoded);
    void allOpened();
    // The menu of the "+", which the window fills.
    void newTabMenuOpens(QMenu *menu);
    // Another tab is in front.
    void tabShown();
    // A new tab: the window connects to its signals.
    void tabCreated(TabView *view);
    // Right-click on a tab, which is in front now.
    void tabMenuRequested(const QPoint &globalPos);
    void message(const QString &text);

protected:
    bool eventFilter(QObject *watched, QEvent *event) override;
    // A tab of the other pane.
    void dragEnterEvent(QDragEnterEvent *event) override;
    void dragLeaveEvent(QDragLeaveEvent *event) override;
    void dropEvent(QDropEvent *event) override;
    void showEvent(QShowEvent *event) override;

public:
    // 0: the left or upper one. Its columns have widths of their own.
    void setSide(int side);
    int side() const { return m_side; }

private:
    int m_side = 0;
    void updateTab(TabView *view);
    // The tab bar has it at `index` from now on.
    void adopt(TabView *view, int index);
    void dragTab(int index);
    void showDrop(bool on);
    void updateStatus();

    // "+" goes beside the last tab.
    void placeAdd();

    QTabBar *m_tabs;
    QToolButton *m_add = nullptr;
    QStackedWidget *m_stack;
    QLabel *m_status;
    bool m_active = false;
    // The tab that is pressed.
    int m_pressed = -1;
    QRubberBand *m_drop = nullptr;
};
