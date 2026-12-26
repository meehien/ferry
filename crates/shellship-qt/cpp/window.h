// The window: the bars, the sidebar, two panes and the panel below them, where and as shellship-ui says.
#pragma once

#include <functional>

#include <QMainWindow>
#include <QPointer>

#include "bridge.h"

class BottomPanel;
class ButtonMenu;
class Divided;
class Pane;
class Sheets;
class Sidebar;
class Toolbar;
class WindowTop;
class QAbstractButton;
class QKeyEvent;
class QToolButton;

class MainWindow : public QMainWindow {
public:
    MainWindow();
    static MainWindow *the() { return s_the; }
    // The functions of the host that are about windows.
    static void give(bridge::Host &host);

    // A place in the window, for shellship-ui. A menu that opens there belongs to the window of this widget.
    static bridge::At at(const QWidget *w, const QPoint &pos);
    // The button stays down for as long as the menu that it opens is there.
    void press(QAbstractButton *b, const std::function<void(bridge::At)> &tell);
    // A key was pressed; `first`: before what has the focus gets it. True: it did something.
    static bool key(const QKeyEvent *e, bool first = false);

    // From a launcher, or another program.
    void present();
    void focusList();

protected:
    bool eventFilter(QObject *watched, QEvent *event) override;
    void closeEvent(QCloseEvent *event) override;
    void keyPressEvent(QKeyEvent *event) override;
    void paintEvent(QPaintEvent *event) override;

private:
    void showLayout(const bridge::Layout &l);
    void showTools(const bridge::Bars &b);
    void showActions(const bridge::List<bridge::Action> &all);
    void showSummary(const bridge::Summary &s);
    void showStatus();
    void showTheme(const bridge::Theme &t);
    void openMenu(const bridge::MenuRequest &m);
    void openMenuBar();
    void redraw();
    bridge::Metrics metrics() const;
    bridge::Area area() const;

    static MainWindow *s_the;
    Divided *m_outer, *m_inner, *m_split;
    Sidebar *m_sidebar;
    Pane *m_panes[2];
    BottomPanel *m_bottom;
    Toolbar *m_toolbar;
    WindowTop *m_top = nullptr;
    QPointer<QWidget> m_icon;
    QToolButton *m_kept, *m_transfers;
    Sheets *m_sheets;
    QHash<QString, QAction *> m_actions;
    QStringList m_titles;
    QPointer<ButtonMenu> m_menu;
    // Where the pointer or the keys were last.
    QPointer<QWidget> m_from;
    size_t m_active = 0;
    bool m_statusShown = true, m_asked = false, m_painted = false;
};
