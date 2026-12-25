// One tab: a path bar and the folder's listing in the list, icon or column
// view, for a shellship-model Browser.
#pragma once

#include <QHash>
#include <QStringList>
#include <QWidget>
#include <optional>

#include "filemodel.h"

class QLabel;
class QLineEdit;
class QListView;
class QListWidget;
class QPushButton;
class QStackedWidget;
class QTreeView;
class QHBoxLayout;
class QAbstractItemView;

class TabView : public QWidget {
    Q_OBJECT
public:
    enum ViewMode { List, Icons, Columns };

    // `encoded`: the location (empty: home), or a stored tab.
    explicit TabView(const QString &encoded, QWidget *parent = nullptr);
    ~TabView() override;

    quint64 id() const { return m_id; }
    // As the settings say for the folder and the pane.
    void applyColumns();
    QString encoded() const;
    QString device() const;
    QString display() const;
    bool remote() const;
    // Items shown and selected, for the status line.
    QString status() const;
    // Listing indices (for shellship_* calls), names and items of the selection.
    QVector<quint32> selectedIndices() const;
    QStringList selectedNames() const;
    QVector<FileItem> selectedItems() const;
    // The selected item when exactly one is: its name and whether it is a folder.
    bool singleSelection(QString *name, bool *isDir) const;
    void openSelected();
    QStringList allNames() const;
    QVector<FileItem> shownItems() const;
    // Change the selection: 0 = select only these, 1 = add, 2 = remove.
    void selectNames(const QStringList &names, int mode);

    void navigate(const QString &encoded);
    void navigateSelecting(const QString &encoded, const QString &name);
    void back();
    void forward();
    void up();
    void reload();
    // Reload keeping the selection (after a transfer changed the folder).
    void refresh();
    void setActive(bool active);
    void setTag(const QString &tag);
    // The options of the folder (views.rs), after a change anywhere.
    void applyView();
    // As a click on a header does.
    void sortBy(const QString &column, bool descending);
    // Fields of shellship_view().
    enum ViewField { Mode, Sort, Descending, FoldersFirst, GroupBy, ShowHidden, RowHeight, FolderSizes };
    QString viewOption(ViewField field) const { return m_shown.value(field); }
    // Row height, and alternating colours from the settings.
    void applyLook();
    void focusList();
    void selectAll();
    void invertSelection();
    // The line with the text that names must have.
    void toggleFilter();
    // The text that the list is narrowed to
    QString filter() const;
    void setFilter(const QString &text);
    void closeFilter();
    // Its folder was read.
    bool listed() const { return m_listed; }
    // Mark what differs from the list of `other`; null: nothing.
    void setMarks(const TabView *other);

    // Events from Rust, by browser id.
    static void dispatch(quint64 id, int kind, const char *text);
    static QList<TabView *> all();

signals:
    void filterChanged();
    // The location or the listing changed (tab title, status line).
    void changed();
    // The location changed from `from` to `to` (Sync Browsing).
    void moved(const QString &from, const QString &to);
    // A file was opened (double-click, Return): its encoded location.
    void fileOpened(const QString &encoded);
    // The selection, which is not one item.
    void allOpened();
    void activated();
    // Right-click: on an item (selected first) or on empty space.
    void contextMenuRequested(const QPoint &globalPos, bool onItem);
    // Something was dropped here: ShellShip's payload or local paths (one per line).
    void dropped(const QString &payload, bool move);
    // The folder is shown in another way (menus, buttons).
    void viewChanged();
    // The folder was read, or could not be.
    void loaded();

protected:
    void keyboardMenu(QAbstractItemView *view);
    bool eventFilter(QObject *watched, QEvent *event) override;
    void mousePressEvent(QMouseEvent *event) override;
    // New colours (Settings, or the desktop's) for the path bar.
    void changeEvent(QEvent *event) override;

private:
    bool mouseButton(QMouseEvent *event);
    void focusFirst();
    void askFree();
    void showListing(bool again);
    void onEvent(int kind, const QString &text);
    void rebuildPathBar();
    void setViewMode(ViewMode mode);
    void fitColumns();
    // Sort and filter again, with the titles of groups.
    void regroup();
    void showEmpty();
    void toggleGroup(quint32 place);
    void openIndex(const QModelIndex &index);
    void setupItemView(QAbstractItemView *v);
    void headerMenu(const QPoint &pos);
    void saveOrder();
    void fillColumns();
    void listInto(QListWidget *list, const QString &encoded, const QString &select);

    quint64 m_id = 0;
    QString m_location;
    QWidget *m_pathBar = nullptr;
    QHBoxLayout *m_crumbs = nullptr;
    QStackedWidget *m_pages = nullptr;
    QLabel *m_empty = nullptr;
    QStackedWidget *m_views = nullptr;
    QTreeView *m_view = nullptr;
    QListView *m_icons = nullptr;
    QWidget *m_columns = nullptr;
    QListWidget *m_parentList = nullptr;
    QListView *m_currentList = nullptr;
    QListWidget *m_childList = nullptr;
    FileModel *m_model = nullptr;
    FileSortProxy *m_proxy = nullptr;
    QLabel *m_message = nullptr;
    QWidget *m_filterBar = nullptr;
    QLineEdit *m_filter = nullptr;
    bool m_listed = false;
    // Free space in the folder, empty if it is not known.
    QString m_free;
    QPushButton *m_retry = nullptr;
    QStringList m_keep;
    // The line between two columns that is dragged: the columns, their widths at first, and where it was pressed.
    struct ColumnEdge {
        int left = -1, right = -1, leftWidth = 0, rightWidth = 0, from = 0;
    };
    std::optional<ColumnEdge> edgeAt(int x) const;
    bool headerEvent(QEvent *event);
    int side() const;
    std::optional<ColumnEdge> m_edge;
    ViewMode m_mode = List;
    bool m_active = false;
    bool m_applying = false;
    QHash<int, int> m_wanted; // the ones to show, with their widths
    // As shellship_view() gave them.
    QStringList m_shown;

    static QHash<quint64, TabView *> s_tabs;
};
