// A tab's listing as a Qt table: name, size, modified, kind, and for server
// tabs permissions and owner. Icons and kinds come from the desktop's MIME
// database and icon theme, so they match Dolphin.
#pragma once

#include <QAbstractTableModel>
#include <QCollator>
#include <QIcon>
#include <QSortFilterProxyModel>
#include <QVector>

class QMimeData;

struct FileItem {
    QString name;
    QString owner;
    QString kind;
    QString sizeText;
    QString timeText;
    QString modeText;
    QIcon icon;
    quint64 size = 0;
    qint64 mtime = 0;
    bool isDir = false;
    bool hidden = false;
    // Index in the model's listing (shellship_browser_open takes it).
    quint32 index = 0;
};

class FileModel : public QAbstractTableModel {
    Q_OBJECT
public:
    enum Column { Name, Size, Modified, Kind, Permissions, Owner, ColumnCount };

    explicit FileModel(QObject *parent = nullptr);

    // Read the listing of browser `id`.
    // `dir`: the local folder (empty for servers), so local files can be
    // typed by content.
    void load(quint64 id, bool remote, const QString &dir);
    const FileItem &item(int row) const { return m_items[row]; }
    bool remote() const { return m_remote; }
    void setBrowser(quint64 id) { m_browser = id; }

    // Dragging: ShellShip's payload, plus file URLs for local items (for other apps).
    Qt::ItemFlags flags(const QModelIndex &index) const override;
    QStringList mimeTypes() const override;
    QMimeData *mimeData(const QModelIndexList &indexes) const override;
    Qt::DropActions supportedDragActions() const override { return Qt::CopyAction | Qt::MoveAction; }

    int rowCount(const QModelIndex &parent = {}) const override;
    int columnCount(const QModelIndex &parent = {}) const override;
    QVariant data(const QModelIndex &index, int role) const override;
    QVariant headerData(int section, Qt::Orientation orientation, int role) const override;

private:
    QVector<FileItem> m_items;
    bool m_remote = false;
    quint64 m_browser = 0;
    QString m_dir;
};

// Hidden files as the settings say; folders first; names in natural order.
class FileSortProxy : public QSortFilterProxyModel {
    Q_OBJECT
public:
    explicit FileSortProxy(QObject *parent = nullptr);
    void setShowHidden(bool show);
    void setFoldersFirst(bool first);

protected:
    bool filterAcceptsRow(int row, const QModelIndex &parent) const override;
    bool lessThan(const QModelIndex &a, const QModelIndex &b) const override;

private:
    QCollator m_collator;
    bool m_showHidden = true;
    bool m_foldersFirst = true;
};
