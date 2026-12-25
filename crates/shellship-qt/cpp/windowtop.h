// The menu bar or the toolbar as the title bar of the window: it has the
// window's buttons, on the sides and in the order of the desktop, and the
// window is moved by it. The desktop draws no frame, so the edges and the
// corners are here too.
#pragma once

#include <QObject>
#include <QPoint>
#include <QPointer>

class QEvent;
class QMainWindow;
class QMenuBar;
class QToolBar;
class QToolButton;
class QWidget;

// ShellShip's icon, at the left end of the bar on top.
QWidget *programIcon(QWidget *parent, bool besideTools);

class WindowTop : public QObject {
    Q_OBJECT
public:
    explicit WindowTop(QMainWindow *window);
    // The desktop draws the title bar again.
    ~WindowTop() override;
    // The first bar that shows gets the buttons; without one there is a bar with the title.
    void place(QMenuBar *menu, bool menuShown, QToolBar *tools, bool toolsShown);

protected:
    bool eventFilter(QObject *watched, QEvent *event) override;

private:
    // The left side has the icon too. Null: nothing is on this side.
    QWidget *buttons(bool left, QWidget *parent);
    void clear();
    void frame(bool on);
    void stateChanged();

    QMainWindow *m_window;
    QPointer<QMenuBar> m_menu;
    QPointer<QToolBar> m_tools;
    QPointer<QToolBar> m_own;
    QList<QPointer<QWidget>> m_made;
    QList<QPointer<QToolButton>> m_zoom;
    QList<QWidget *> m_edges;
    QPointer<QWidget> m_bar;
    QPoint m_pressed;
    bool m_down = false;
};
