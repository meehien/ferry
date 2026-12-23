// The toolbar's items (toolbar.rs of shellship-model) and Customize Toolbar: drag items into the left,
// centre and right zones, around in them, or back out; spacers (fixed and
// flexible) and separators can be added any number of times.
#pragma once

#include <QDialog>
#include <QListWidget>
#include <QVector>

#include <optional>

class QComboBox;

struct ToolItem {
    enum Kind { Action, BackForward, Views, Favorites, Search, Space, FlexSpace, Separator };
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
    bool hasLabel() const { return kind == Action || kind == Favorites; }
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

// A zone of the toolbar, or the palette (zone empty), in Customize Toolbar.
class ToolDropList : public QListWidget {
    Q_OBJECT
public:
    ToolDropList(const QString &zone, QWidget *parent);
    QString zone() const { return m_zone; }

signals:
    // A payload ("tb:<zone>:<index>" or "add:<id>") dropped at `index`.
    void dropped(const QString &payload, int index);

protected:
    QStringList mimeTypes() const override;
    QMimeData *mimeData(const QList<QListWidgetItem *> &items) const override;
    void startDrag(Qt::DropActions supported) override;
    void dragEnterEvent(QDragEnterEvent *e) override;
    void dragMoveEvent(QDragMoveEvent *e) override;
    void dropEvent(QDropEvent *e) override;

private:
    QString m_zone;
};

class ToolbarEditor : public QDialog {
    Q_OBJECT
public:
    explicit ToolbarEditor(QWidget *parent = nullptr);
    // The settings changed (here or elsewhere): show them again.
    void refill();

signals:
    void changed();

private:
    void drop(const QString &payload, const QString &zone, int index);
    void itemMenu(ToolDropList *list, const QPoint &pos);

    ToolDropList *m_zones[3];
    ToolDropList *m_palette;
    QComboBox *m_style;
    QComboBox *m_position;
};
