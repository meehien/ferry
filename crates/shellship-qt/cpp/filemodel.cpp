#include "filemodel.h"

#include <QMimeData>
#include <QMimeDatabase>
#include <QUrl>

#include "bridge.h"

FileModel::FileModel(QObject *parent) : QAbstractTableModel(parent) {}

static QIcon iconFor(const QMimeType &mime, bool isDir) {
    if (isDir)
        return QIcon::fromTheme(QStringLiteral("folder"));
    QIcon icon = QIcon::fromTheme(mime.iconName());
    if (icon.isNull())
        icon = QIcon::fromTheme(mime.genericIconName(), QIcon::fromTheme(QStringLiteral("text-x-generic")));
    return icon;
}

void FileModel::load(quint64 id, bool remote, const QString &dir) {
    static QMimeDatabase mimes;
    beginResetModel();
    m_remote = remote;
    m_dir = dir;
    m_items.clear();
    const quint32 n = shellship_browser_entry_count(id);
    m_items.reserve(n);
    for (quint32 i = 0; i < n; ++i) {
        ShellShipEntry e{};
        if (!shellship_browser_entry(id, i, &e))
            continue;
        FileItem it;
        it.index = i;
        it.name = QString::fromUtf8(e.name);
        it.owner = QString::fromUtf8(e.owner);
        it.isDir = e.is_dir;
        it.hidden = e.hidden;
        it.size = e.size;
        it.mtime = e.has_mtime ? e.mtime : 0;
        // Server files by name only (they are not read); local ones as Dolphin types them.
        const QMimeType mime = remote || e.is_dir ? mimes.mimeTypeForFile(it.name, QMimeDatabase::MatchExtension) : mimes.mimeTypeForFile(dir + QLatin1Char('/') + it.name);
        it.icon = iconFor(mime, e.is_dir);
        it.kind = e.is_dir ? tr("Folder") : mime.comment();
        // Not known by name (a server's .bashrc): a plain document, as the GTK version says.
        if (!e.is_dir && mime.isDefault()) {
            it.icon = QIcon::fromTheme(QStringLiteral("text-x-generic"));
            it.kind = tr("Document");
        }
        it.sizeText = e.is_dir ? QStringLiteral("—") : take(shellship_format_size(e.size));
        it.timeText = e.has_mtime ? take(shellship_format_time(e.mtime)) : QString();
        it.modeText = e.has_mode ? take(shellship_format_mode(e.mode, e.is_dir, e.is_link)) : QString();
        shellship_entry_clear(&e);
        m_items.push_back(std::move(it));
    }
    endResetModel();
}

int FileModel::rowCount(const QModelIndex &parent) const { return parent.isValid() ? 0 : m_items.size(); }

int FileModel::columnCount(const QModelIndex &parent) const { return parent.isValid() ? 0 : ColumnCount; }

QVariant FileModel::data(const QModelIndex &index, int role) const {
    if (!index.isValid() || index.row() >= m_items.size())
        return {};
    const FileItem &it = m_items[index.row()];
    switch (role) {
    case Qt::DisplayRole:
        switch (index.column()) {
        case Name: return it.name;
        case Size: return it.sizeText;
        case Modified: return it.timeText;
        case Kind: return it.kind;
        case Permissions: return it.modeText;
        case Owner: return it.owner;
        }
        break;
    case Qt::DecorationRole:
        if (index.column() == Name)
            return it.icon;
        break;
    case Qt::TextAlignmentRole:
        if (index.column() == Size)
            return QVariant(Qt::AlignRight | Qt::AlignVCenter);
        break;
    case Qt::ToolTipRole:
        if (index.column() == Name)
            return it.name;
        break;
    }
    return {};
}

QVariant FileModel::headerData(int section, Qt::Orientation orientation, int role) const {
    if (orientation != Qt::Horizontal || role != Qt::DisplayRole)
        return {};
    switch (section) {
    case Name: return tr("Name");
    case Size: return tr("Size");
    case Modified: return tr("Modified");
    case Kind: return tr("Type");
    case Permissions: return tr("Permissions");
    case Owner: return tr("Owner");
    }
    return {};
}

FileSortProxy::FileSortProxy(QObject *parent) : QSortFilterProxyModel(parent) {
    m_collator.setNumericMode(true);
    m_collator.setCaseSensitivity(Qt::CaseInsensitive);
}

void FileSortProxy::setShowHidden(bool show) {
    beginFilterChange();
    m_showHidden = show;
    endFilterChange(Direction::Rows);
}

void FileSortProxy::setFoldersFirst(bool first) {
    m_foldersFirst = first;
    invalidate();
}

bool FileSortProxy::filterAcceptsRow(int row, const QModelIndex &) const {
    auto *m = static_cast<FileModel *>(sourceModel());
    return m_showHidden || !m->item(row).hidden;
}

bool FileSortProxy::lessThan(const QModelIndex &a, const QModelIndex &b) const {
    auto *m = static_cast<FileModel *>(sourceModel());
    const FileItem &x = m->item(a.row());
    const FileItem &y = m->item(b.row());
    if (m_foldersFirst && x.isDir != y.isDir) {
        // Folders stay on top in both directions.
        const bool ascending = sortOrder() == Qt::AscendingOrder;
        return ascending ? x.isDir : y.isDir;
    }
    switch (a.column()) {
    case FileModel::Size:
        if (x.size != y.size)
            return x.size < y.size;
        break;
    case FileModel::Modified:
        if (x.mtime != y.mtime)
            return x.mtime < y.mtime;
        break;
    case FileModel::Kind:
    case FileModel::Permissions:
    case FileModel::Owner: {
        const int c = m_collator.compare(a.data().toString(), b.data().toString());
        if (c != 0)
            return c < 0;
        break;
    }
    default:
        break;
    }
    return m_collator.compare(x.name, y.name) < 0;
}

Qt::ItemFlags FileModel::flags(const QModelIndex &index) const {
    Qt::ItemFlags f = QAbstractTableModel::flags(index);
    if (index.isValid())
        f |= Qt::ItemIsDragEnabled;
    return f;
}

QStringList FileModel::mimeTypes() const { return {QStringLiteral("application/x-shellship-items"), QStringLiteral("text/uri-list")}; }

QMimeData *FileModel::mimeData(const QModelIndexList &indexes) const {
    QVector<quint32> idx;
    QList<QUrl> urls;
    for (const QModelIndex &i : indexes) {
        if (i.column() != 0)
            continue;
        const FileItem &it = m_items[i.row()];
        idx << it.index;
        if (!m_remote)
            urls << QUrl::fromLocalFile(m_dir + QLatin1Char('/') + it.name);
    }
    auto *data = new QMimeData();
    data->setData(QStringLiteral("application/x-shellship-items"), take(shellship_drag_payload(m_browser, idx.constData(), idx.size())).toUtf8());
    if (!urls.isEmpty())
        data->setUrls(urls);
    return data;
}
