// The toolbar's items (toolbar.rs of shellship-model) and their place in the Settings: drag items into
// the left, center and right zones, around in them, or back out; spacers (fixed and
// flexible) and separators can be added any number of times.
#pragma once

#include <QListWidget>
#include <QToolBar>
#include <QVector>

#include <optional>

class QBoxLayout;

struct ToolItem {
    enum Kind { Action, BackForward, Views, Favorites, Connections, Search, Space, FlexSpace, Separator };
    QByteArray id;
    QByteArray label;
    // A name for look::tool().
    QByteArray icon;
    QByteArray tooltip;
    Kind kind;
    // The window's QAction (object name) for Action items.
    QByteArray action;
    // Labelled under "Icons, Text on Main Buttons".
    bool actionLabel;

    QString text() const;
    bool hasLabel() const { return kind == Action || kind == Favorites || kind == Connections; }
};

// ShellShip's items, then the user's commands ("command:ID").
QVector<ToolItem> toolItems();
std::optional<ToolItem> findToolItem(const QString &id);

// The layout from the settings.
struct ToolLayout {
    QStringList zones[3]; // start, center, end
    QString style;
    QString position;
    bool visible = true;
    bool menuBar = true;
    // The bars are the title bar.
    bool blend = true;
    static ToolLayout load();
};
extern const char *const ZONE_IDS[3];
// Qt::ToolButtonStyle for an item under the current settings.
Qt::ToolButtonStyle toolButtonStyle(const ToolItem &item, const QString &style);

// What is always there at the end of a toolbar, after Qt's button for the items without room.
class BarEnd : public QWidget {
    Q_OBJECT
public:
    // The one of this toolbar.
    static BarEnd *of(QToolBar *bar);
    void add(QWidget *w, bool first = false);

protected:
    bool event(QEvent *e) override;
    bool eventFilter(QObject *watched, QEvent *e) override;

private:
    explicit BarEnd(QToolBar *bar);
    void place();
    QToolBar *m_bar;
    QBoxLayout *m_row;
};

// A zone of the toolbar, or the palette (zone empty), in the Settings.
class ToolDropList : public QListWidget {
    Q_OBJECT
public:
    ToolDropList(const QString &zone, QWidget *parent);
    QString zone() const { return m_zone; }
    void fit();

signals:
    // A payload ("tb:<zone>:<index>" or "add:<id>") dropped at `index`.
    void dropped(const QString &payload, int index);

protected:
    QStringList mimeTypes() const override;
    QMimeData *mimeData(const QList<QListWidgetItem *> &items) const override;
    void startDrag(Qt::DropActions supported) override;
    void dragEnterEvent(QDragEnterEvent *e) override;
    void dragMoveEvent(QDragMoveEvent *e) override;
    void dragLeaveEvent(QDragLeaveEvent *e) override;
    void dropEvent(QDropEvent *e) override;
    void paintEvent(QPaintEvent *e) override;
    void resizeEvent(QResizeEvent *e) override;

private:
    // Before the first item whose center is right of the pointer.
    int indexAtPointer(const QPoint &pos) const;
    // Where a drop would insert; -1: nothing is dragged here.
    void mark(int index);
    QString m_zone;
    int m_mark = -1;
};

class ToolbarItems : public QWidget {
    Q_OBJECT
public:
    explicit ToolbarItems(QWidget *parent);

private:
    void refill();
    void drop(const QString &payload, const QString &zone, int index);
    void itemMenu(ToolDropList *list, const QPoint &pos);

    ToolDropList *m_zones[3];
    ToolDropList *m_palette;
};
