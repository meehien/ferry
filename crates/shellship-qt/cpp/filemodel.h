// A tab's listing as a Qt table with the GTK version's 13 columns (chosen and
// ordered in Settings > Columns or the header's menu). Icons and kinds come
// from the desktop's MIME database and icon theme, so they match Dolphin.
#pragma once

#include <QAbstractTableModel>
#include <QCollator>
#include <QIcon>
#include <QSortFilterProxyModel>
#include <QSet>
#include <QStringList>
#include <QVector>

#include <functional>

class QMimeData;

struct FileItem {
    QString name;
    QString owner;
    QString group;
    QString kind;
    QString extension;
    QString sizeText;
    QString timeText;
    QString createdText;
    QString accessedText;
    QString modeText;
    QString octalText;
    QStringList tags;
    QIcon icon;
    quint64 size = 0;
    qint64 mtime = 0;
    qint64 created = 0;
    qint64 accessed = 0;
    quint32 mode = 0;
    bool hasMode = false;
    bool hasMtime = false;
    bool isDir = false;
    bool isLink = false;
    bool hidden = false;
    // The ".." row: the enclosing folder (not a file; never selected for operations).
    bool parent = false;
    // The title of a group (closed or open), above its files.
    bool header = false;
    bool open = true;
    // The group's place in the list.
    quint32 place = 0;
    // How it differs from the other pane, see shellship_mark.
    quint8 mark = 0;
    bool isFile() const { return !parent && !header; }
    // Index in the model's listing (shellship_browser_open takes it).
    quint32 index = 0;
};

class FileModel : public QAbstractTableModel {
    Q_OBJECT
public:
    // In shellship_model::settings::ColumnLayout::ALL order.
    enum Column { Name, Size, Modified, Created, Accessed, Kind, Extension, Tags, Permissions, Octal, Owner, Group, OwnerGroup, ColumnCount };
    static const char *columnId(int column);
    static int columnFor(const QString &id);
    static int defaultWidth(int column, int charWidth);

    explicit FileModel(QObject *parent = nullptr);

    // Read the listing of browser `id`. `dir`: the local folder (empty for
    // servers), so local files can be typed by content.
    // `withParent`: a ".." row first.
    void load(quint64 id, bool remote, const QString &dir, bool withParent);
    void clear();
    // Folders whose sizes are known now.
    void updateSizes();
    // Mark what differs from the list of browser `other`; 0: nothing.
    void setMarks(quint64 other);
    // The groups, for the files that `shown` takes.
    void group(const std::function<bool(const FileItem &)> &shown);
    // Its group is closed.
    bool closed(const FileItem &it) const { return it.isFile() && m_closed.contains(it.place); }
    const FileItem &item(int row) const { return m_items[row]; }
    bool remote() const { return m_remote; }
    void setBrowser(quint64 id) { m_browser = id; }

    int rowCount(const QModelIndex &parent = {}) const override;
    int columnCount(const QModelIndex &parent = {}) const override;
    QVariant data(const QModelIndex &index, int role) const override;
    QVariant headerData(int section, Qt::Orientation orientation, int role) const override;

    // Dragging: ShellShip's payload, plus file URLs for local items (for other apps).
    Qt::ItemFlags flags(const QModelIndex &index) const override;
    QStringList mimeTypes() const override;
    QMimeData *mimeData(const QModelIndexList &indexes) const override;
    Qt::DropActions supportedDragActions() const override { return Qt::CopyAction | Qt::MoveAction; }

    // Coloured dots for tags (the colours of the GTK version).
    static QIcon tagDots(const QStringList &tags);
    static QColor tagColour(const QString &tag);

private:
    QVector<FileItem> m_items;
    QSet<quint32> m_closed;
    bool m_remote = false;
    quint64 m_browser = 0;
    QString m_dir;
};

// Hidden files as the settings say; a tag filter (sidebar Tags); folders
// first; names in natural order.
class FileSortProxy : public QSortFilterProxyModel {
    Q_OBJECT
public:
    explicit FileSortProxy(QObject *parent = nullptr);
    void setShowHidden(bool show);
    void setFoldersFirst(bool first);
    void setTag(const QString &tag);
    void setShowParent(bool show);
    // Only names with this text; empty: all.
    void setText(const QString &text);
    // Not hidden, and with the tag and text; its group can still be closed.
    bool shows(const FileItem &it) const;

protected:
    bool filterAcceptsRow(int row, const QModelIndex &parent) const override;
    bool lessThan(const QModelIndex &a, const QModelIndex &b) const override;

private:
    QCollator m_collator;
    QString m_tag;
    QByteArray m_text;
    bool m_showHidden = true;
    bool m_foldersFirst = true;
    bool m_showParent = true;
};

#include <QStyledItemDelegate>

// The Name column: the name, and the item's tag dots at the right, as the
// GTK version shows them.
class NameDelegate : public QStyledItemDelegate {
    Q_OBJECT
public:
    using QStyledItemDelegate::QStyledItemDelegate;
    void paint(QPainter *painter, const QStyleOptionViewItem &option, const QModelIndex &index) const override;
};
