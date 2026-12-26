// A side of the window: its tabs, the path, the files and what they say below.
#pragma once

#include <QSet>
#include <QWidget>

#include "bridge.h"

class QAbstractItemView;
class QHBoxLayout;
class QLabel;
class QLineEdit;
class QListView;
class QPushButton;
class QRubberBand;
class QStackedWidget;
class QTabBar;
class QToolButton;
class QTreeView;
class RowDelegate;
class RowsModel;

class Pane : public QWidget {
    Q_OBJECT
public:
    Pane(int side, QWidget *parent);
    void show(const bridge::Pane &p, const bridge::Spot &s);
    // The theme is another.
    void redraw(const bridge::Theme &t);
    void focusList();
    int headHeight() const;
    float textWidth(const QString &text, bridge::ListText of) const;
    // What a cell needs for more than its text.
    int besideText(bool picture) const;
    // Files of the pane whose row is being dragged; empty when they are not on this computer.
    static void drag(bridge::List<bridge::Text> files);
    // For the check of the layout: what is drawn of a tab.
    Q_INVOKABLE QRect tabShape(int tab) const;

protected:
    bool eventFilter(QObject *watched, QEvent *event) override;
    void changeEvent(QEvent *event) override;
    void showEvent(QShowEvent *event) override;
    void mousePressEvent(QMouseEvent *event) override;
    void dragEnterEvent(QDragEnterEvent *event) override;
    void dragMoveEvent(QDragMoveEvent *event) override;
    void dragLeaveEvent(QDragLeaveEvent *event) override;
    void dropEvent(QDropEvent *event) override;

private:
    void makeTabs();
    void makePath();
    void makeViews();
    void setUp(QAbstractItemView *view, RowsModel *model);
    QListView *beside(bool after, QWidget *parent);
    void showTabs(const bridge::List<bridge::Tab> &tabs);
    QWidget *closeButton(int tab) const;
    void placeAdd();
    void showCrumbs(const bridge::List<bridge::Crumb> &crumbs);
    void drawPath();
    void fitHead();
    void showColumns(const bridge::Pane &p);
    void tellSize();
    // The left edge of a column that is under the pointer; 0: none.
    int edgeAt(int x) const;
    bool headerEvent(QEvent *event);
    bool tabsEvent(QEvent *event);
    void dragTab(int tab);
    QPixmap pictureOfSelection(QPoint *corner) const;
    bool listEvent(QAbstractItemView *view, QEvent *event);
    bool sideButton(QMouseEvent *event);
    void menuAt(QAbstractItemView *view);
    QAbstractItemView *view() const;

    const int m_side;
    QTabBar *m_tabs;
    QToolButton *m_add = nullptr;
    QWidget *m_path;
    QHBoxLayout *m_crumbs;
    QStringList m_shownCrumbs;
    QWidget *m_filterBar;
    QLineEdit *m_filter;
    QStackedWidget *m_pages, *m_views;
    QTreeView *m_list;
    QListView *m_icons, *m_middle;
    RowsModel *m_rows, *m_before, *m_after;
    RowDelegate *m_delegate;
    QLabel *m_empty, *m_message, *m_status;
    QRubberBand *m_drop;
    // The place in each list that was shown.
    QHash<quint64, int> m_places;
    int m_scrollTick = 0, m_topTick = 0, m_current = 0;
    float m_rowHeight = 0;
    // What is being done with the pointer: a row, a tab, and the edge of a column.
    struct Press {
        QPoint from;
        int row;
        // From an empty place among the icons, and the rows that were selected before.
        std::shared_ptr<QRubberBand> band;
        QSet<int> kept;
    };
    std::optional<Press> m_press;
    int m_tab = -1;
    int m_edge = 0; // the line that is dragged
    // From the pointer to the edge.
    int m_grip = 0;
    bool m_setting = false;
};
