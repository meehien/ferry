#include "filemodel.h"

#include <QFileInfo>
#include <QGuiApplication>
#include <QHash>
#include <QMap>
#include <QMimeData>
#include <QMimeDatabase>
#include <QPainter>
#include <QPalette>
#include <QPixmap>
#include <QUrl>

#include "bridge.h"

namespace {
const char *const IDS[] = {"name", "size", "modified", "created", "accessed", "kind", "extension", "tags", "permissions", "octal", "owner", "group", "owner-group"};

QIcon iconFor(const QMimeType &mime, bool isDir) {
    if (isDir)
        return QIcon::fromTheme(QStringLiteral("folder"));
    QIcon icon = QIcon::fromTheme(mime.iconName());
    if (icon.isNull())
        icon = QIcon::fromTheme(mime.genericIconName(), QIcon::fromTheme(QStringLiteral("text-x-generic")));
    return icon;
}

struct Mark {
    QString sign;
    QString text;
    QColor colour;
};

const Mark &markOf(quint8 n) {
    static const QVector<Mark> all = [] {
        QVector<Mark> v(1);
        for (const QColor &c : {QColor(0x57ab5a), QColor(0x539bf5), QColor(0xe0823d), QColor(0xd4a72c)}) {
            const QStringList f = take(shellship_mark(v.size())).split(QChar(0x1f));
            v << Mark{f.value(0), f.value(1), c};
        }
        return v;
    }();
    return all[n < all.size() ? n : 0];
}
} // namespace

const char *FileModel::columnId(int column) { return column >= 0 && column < ColumnCount ? IDS[column] : ""; }

int FileModel::columnFor(const QString &id) {
    for (int c = 0; c < ColumnCount; ++c)
        if (id == QLatin1String(IDS[c]))
            return c;
    return -1;
}

// As the GTK version's built-in widths (Name stretches).
int FileModel::defaultWidth(int column, int cw) {
    switch (column) {
    case Size: case Owner: case Group: return cw * 11;
    case Modified: case Created: case Accessed: return cw * 20;
    case Kind: return cw * 20;
    case Extension: return cw * 9;
    case Tags: return cw * 10;
    case Permissions: return cw * 13;
    case Octal: return cw * 7;
    case OwnerGroup: return cw * 16;
    }
    return cw * 30;
}

QColor FileModel::tagColour(const QString &tag) {
    static const QHash<QString, QColor> colours{{QStringLiteral("red"), QColor(0xf0565b)},    {QStringLiteral("orange"), QColor(0xf28c28)},
                                                {QStringLiteral("yellow"), QColor(0xe8c33a)}, {QStringLiteral("green"), QColor(0x3cc76b)},
                                                {QStringLiteral("blue"), QColor(0x4d8ff7)},   {QStringLiteral("purple"), QColor(0xa66ee0)},
                                                {QStringLiteral("grey"), QColor(0x8e8e93)}};
    return colours.value(tag, QColor(0x8e8e93));
}

QIcon FileModel::tagDots(const QStringList &tags) {
    if (tags.isEmpty())
        return {};
    const int d = 10, gap = 3;
    QPixmap pm((d + gap) * tags.size(), d);
    pm.fill(Qt::transparent);
    QPainter p(&pm);
    p.setRenderHint(QPainter::Antialiasing);
    for (int i = 0; i < tags.size(); ++i) {
        p.setBrush(tagColour(tags[i]));
        p.setPen(Qt::NoPen);
        p.drawEllipse(i * (d + gap), 0, d, d);
    }
    return QIcon(pm);
}

FileModel::FileModel(QObject *parent) : QAbstractTableModel(parent) {}

static void readSize(quint64 browser, FileItem &it) {
    uint64_t bytes = 0;
    it.sizeText = take(shellship_browser_size(browser, it.index, &bytes));
    it.size = bytes;
}

void FileModel::load(quint64 id, bool remote, const QString &dir, bool withParent) {
    static QMimeDatabase mimes;
    beginResetModel();
    m_remote = remote;
    m_dir = dir;
    m_items.clear();
    const quint32 n = shellship_browser_entry_count(id);
    m_items.reserve(n + 1);
    if (withParent) {
        FileItem up;
        up.name = QStringLiteral("..");
        up.isDir = true;
        up.parent = true;
        up.index = UINT32_MAX;
        up.icon = QIcon::fromTheme(QStringLiteral("go-up"), QIcon::fromTheme(QStringLiteral("folder")));
        up.kind = tr("Enclosing Folder");
        m_items.push_back(std::move(up));
    }
    for (quint32 i = 0; i < n; ++i) {
        ShellShipEntry e{};
        if (!shellship_browser_entry(id, i, &e))
            continue;
        FileItem it;
        it.index = i;
        it.name = QString::fromUtf8(e.name);
        it.owner = QString::fromUtf8(e.owner);
        it.group = QString::fromUtf8(e.group);
        it.tags = QString::fromUtf8(e.tags).split(QLatin1Char(','), Qt::SkipEmptyParts);
        it.isDir = e.is_dir;
        it.isLink = e.is_link;
        it.hidden = e.hidden;
        it.size = e.size;
        it.hasMtime = e.has_mtime;
        it.mtime = e.has_mtime ? e.mtime : 0;
        it.created = e.has_created ? e.created : 0;
        it.accessed = e.has_accessed ? e.accessed : 0;
        it.mode = e.mode;
        it.hasMode = e.has_mode;
        // Server files by name only (they are not read); local ones as Dolphin types them.
        const QMimeType mime = remote || e.is_dir ? mimes.mimeTypeForFile(it.name, QMimeDatabase::MatchExtension) : mimes.mimeTypeForFile(dir + QLatin1Char('/') + it.name);
        it.icon = iconFor(mime, e.is_dir);
        it.kind = e.is_dir ? tr("Folder") : mime.comment();
        // Not known by name (a server's .bashrc): a plain document, as the GTK version says.
        if (!e.is_dir && mime.isDefault()) {
            it.icon = QIcon::fromTheme(QStringLiteral("text-x-generic"));
            it.kind = tr("Document");
        }
        it.extension = e.is_dir ? QString() : QFileInfo(it.name).suffix().toLower();
        readSize(id, it);
        it.timeText = e.has_mtime ? take(shellship_format_time(e.mtime)) : QString();
        it.createdText = e.has_created ? take(shellship_format_time(e.created)) : QString();
        it.accessedText = e.has_accessed ? take(shellship_format_time(e.accessed)) : QString();
        it.modeText = e.has_mode ? take(shellship_format_mode(e.mode, e.is_dir, e.is_link)) : QString();
        it.octalText = e.has_mode ? QString::number(e.mode & 07777, 8).rightJustified(3, QLatin1Char('0')) : QString();
        shellship_entry_clear(&e);
        m_items.push_back(std::move(it));
    }
    endResetModel();
}

void FileModel::updateSizes() {
    for (FileItem &it : m_items)
        if (it.isDir && it.isFile())
            readSize(m_browser, it);
    if (!m_items.isEmpty())
        emit dataChanged(index(0, Size), index(m_items.size() - 1, Size), {Qt::DisplayRole});
}

void FileModel::setMarks(quint64 other) {
    QVector<quint8> marks(shellship_browser_entry_count(m_browser), 0);
    if (other)
        shellship_marks(m_browser, other, marks.data(), marks.size());
    for (FileItem &it : m_items)
        it.mark = it.isFile() ? marks.value(int(it.index)) : 0;
    if (!m_items.isEmpty())
        emit dataChanged(index(0, Name), index(m_items.size() - 1, Name), {Qt::DisplayRole, Qt::ForegroundRole, Qt::ToolTipRole});
}

void FileModel::clear() {
    beginResetModel();
    m_items.clear();
    m_closed.clear();
    endResetModel();
}

void FileModel::group(const std::function<bool(const FileItem &)> &shown) {
    const int first = !m_items.isEmpty() && m_items.first().parent ? 1 : 0;
    int files = first;
    while (files < m_items.size() && m_items[files].header)
        ++files;
    if (files > first) {
        beginRemoveRows({}, first, files - 1);
        m_items.remove(first, files - first);
        endRemoveRows();
    }
    QVector<quint32> places(m_items.size() - first, 0);
    const bool grouped = shellship_view_groups(m_browser, places.data(), places.size());
    QMap<quint32, quint32> counts;
    for (int i = first; i < m_items.size(); ++i) {
        FileItem &it = m_items[i];
        it.place = places.value(int(it.index));
        if (grouped && shown(it))
            ++counts[it.place];
    }
    m_closed.clear();
    QVector<FileItem> headers;
    for (auto c = counts.cbegin(); c != counts.cend(); ++c) {
        const QString text = take(shellship_view_group(m_browser, c.key(), c.value()));
        FileItem h;
        h.header = true;
        h.name = text.section(QChar(0x1f), 0, 0);
        h.open = text.section(QChar(0x1f), 1) == QLatin1String("1");
        h.place = c.key();
        h.index = UINT32_MAX;
        h.icon = h.open ? QIcon::fromTheme(QStringLiteral("arrow-down"), QIcon::fromTheme(QStringLiteral("go-down")))
                        : QIcon::fromTheme(QStringLiteral("arrow-right"), QIcon::fromTheme(QStringLiteral("go-next")));
        if (!h.open)
            m_closed.insert(h.place);
        headers << h;
    }
    if (!headers.isEmpty()) {
        beginInsertRows({}, first, first + headers.size() - 1);
        m_items = m_items.mid(0, first) + headers + m_items.mid(first);
        endInsertRows();
    }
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
        case Name: return it.mark ? it.name + QStringLiteral("  ") + markOf(it.mark).sign : it.name;
        case Size: return it.sizeText;
        case Modified: return it.timeText;
        case Created: return it.createdText;
        case Accessed: return it.accessedText;
        case Kind: return it.kind;
        case Extension: return it.extension;
        case Tags: return QVariant();
        case Permissions: return it.modeText;
        case Octal: return it.octalText;
        case Owner: return it.owner;
        case Group: return it.group;
        case OwnerGroup: return it.owner.isEmpty() && it.group.isEmpty() ? QString() : it.owner + QLatin1Char(':') + it.group;
        }
        break;
    case Qt::DecorationRole:
        if (index.column() == Name)
            return it.icon;
        if (index.column() == Tags)
            return tagDots(it.tags);
        break;
    case Qt::TextAlignmentRole:
        if (index.column() == Size)
            return QVariant(Qt::AlignRight | Qt::AlignVCenter);
        break;
    case Qt::ToolTipRole:
        if (index.column() == Name)
            return it.mark ? it.name + QLatin1Char('\n') + markOf(it.mark).text : it.name;
        if (index.column() == Tags)
            return it.tags.join(QStringLiteral(", "));
        break;
    case Qt::ForegroundRole:
        if (it.mark && index.column() == Name)
            return markOf(it.mark).colour;
        break;
    case Qt::UserRole + 10: // tags, for NameDelegate
        return it.tags;
    case Qt::BackgroundRole:
        if (it.header)
            return QGuiApplication::palette().color(QPalette::Window);
        break;
    case Qt::FontRole:
        if (it.header) {
            QFont f = QGuiApplication::font();
            f.setBold(true);
            return f;
        }
        if (index.column() == Permissions || index.column() == Octal) {
            QFont f(QStringLiteral("monospace"));
            f.setStyleHint(QFont::Monospace);
            return f;
        }
        break;
    }
    return {};
}

QVariant FileModel::headerData(int section, Qt::Orientation orientation, int role) const {
    if (orientation != Qt::Horizontal || role != Qt::DisplayRole)
        return {};
    static const char *const titles[] = {"Name", "Size", "Modified", "Created", "Accessed", "Type", "Extension", "Tags", "Permissions", "Octal", "Owner", "Group", "Owner:Group"};
    return section >= 0 && section < ColumnCount ? tr(titles[section]) : QVariant();
}

Qt::ItemFlags FileModel::flags(const QModelIndex &index) const {
    if (index.isValid() && m_items[index.row()].header)
        return Qt::ItemIsEnabled;
    Qt::ItemFlags f = QAbstractTableModel::flags(index);
    if (index.isValid() && !m_items[index.row()].parent)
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
        if (!it.isFile())
            continue;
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

FileSortProxy::FileSortProxy(QObject *parent) : QSortFilterProxyModel(parent) {
    m_collator.setNumericMode(true);
    m_collator.setCaseSensitivity(Qt::CaseInsensitive);
}

void FileSortProxy::setShowHidden(bool show) {
    beginFilterChange();
    m_showHidden = show;
    endFilterChange(Direction::Rows);
}

void FileSortProxy::setTag(const QString &tag) {
    beginFilterChange();
    m_tag = tag;
    endFilterChange(Direction::Rows);
}

void FileSortProxy::setText(const QString &text) {
    beginFilterChange();
    m_text = text.toUtf8();
    endFilterChange(Direction::Rows);
}

void FileSortProxy::setShowParent(bool show) {
    beginFilterChange();
    m_showParent = show;
    endFilterChange(Direction::Rows);
}

void FileSortProxy::setFoldersFirst(bool first) {
    m_foldersFirst = first;
    invalidate();
}

bool FileSortProxy::filterAcceptsRow(int row, const QModelIndex &) const {
    const auto *m = static_cast<FileModel *>(sourceModel());
    const FileItem &it = m->item(row);
    if (it.header)
        return true;
    if (it.parent)
        return m_showParent && m_tag.isEmpty() && m_text.isEmpty();
    return shows(it) && !m->closed(it);
}

bool FileSortProxy::shows(const FileItem &it) const {
    return (m_showHidden || !it.hidden) && (m_tag.isEmpty() || it.tags.contains(m_tag)) && (m_text.isEmpty() || shellship_filter_fits(m_text.constData(), it.name.toUtf8().constData()));
}

bool FileSortProxy::lessThan(const QModelIndex &a, const QModelIndex &b) const {
    auto *m = static_cast<FileModel *>(sourceModel());
    const FileItem &x = m->item(a.row());
    const FileItem &y = m->item(b.row());
    // Above in both directions: "..", groups with their titles, folders.
    auto above = [this](bool xFirst) { return (sortOrder() == Qt::AscendingOrder) == xFirst; };
    if (x.parent != y.parent)
        return above(x.parent);
    if (x.place != y.place)
        return above(x.place < y.place);
    if (x.header != y.header)
        return above(x.header);
    if (m_foldersFirst && x.isDir != y.isDir)
        return above(x.isDir);
    auto num = [](auto p, auto q) { return p < q; };
    switch (a.column()) {
    case FileModel::Size:
        if (x.size != y.size)
            return num(x.size, y.size);
        break;
    case FileModel::Modified:
        if (x.mtime != y.mtime)
            return num(x.mtime, y.mtime);
        break;
    case FileModel::Created:
        if (x.created != y.created)
            return num(x.created, y.created);
        break;
    case FileModel::Accessed:
        if (x.accessed != y.accessed)
            return num(x.accessed, y.accessed);
        break;
    case FileModel::Octal:
    case FileModel::Permissions:
        if (x.mode != y.mode)
            return num(x.mode, y.mode);
        break;
    case FileModel::Tags:
        if (x.tags != y.tags)
            return x.tags.join(QLatin1Char(',')) < y.tags.join(QLatin1Char(','));
        break;
    case FileModel::Name:
        break;
    default: {
        const int c = m_collator.compare(a.data().toString(), b.data().toString());
        if (c != 0)
            return c < 0;
        break;
    }
    }
    return m_collator.compare(x.name, y.name) < 0;
}

void NameDelegate::paint(QPainter *painter, const QStyleOptionViewItem &option, const QModelIndex &index) const {
    QStyledItemDelegate::paint(painter, option, index);
    const QStringList tags = index.data(Qt::UserRole + 10).toStringList();
    if (tags.isEmpty())
        return;
    const int d = 8, gap = 3;
    int x = option.rect.right() - 6 - tags.size() * (d + gap);
    const int y = option.rect.center().y() - d / 2;
    painter->save();
    painter->setRenderHint(QPainter::Antialiasing);
    painter->setPen(Qt::NoPen);
    for (const QString &t : tags) {
        painter->setBrush(FileModel::tagColour(t));
        painter->drawEllipse(x, y, d, d);
        x += d + gap;
    }
    painter->restore();
}
