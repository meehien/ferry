#include "tabview.h"

#include <QApplication>
#include <QDragMoveEvent>
#include <QDropEvent>
#include <QEvent>
#include <QHBoxLayout>
#include <QHeaderView>
#include <QContextMenuEvent>
#include <QKeyEvent>
#include <QLabel>
#include <QLineEdit>
#include <QListView>
#include <QListWidget>
#include <QMenu>
#include <QMimeData>
#include <QMouseEvent>
#include <QPushButton>
#include <QScrollBar>
#include <QSplitter>
#include <QStackedWidget>
#include <QTimer>
#include <QToolButton>
#include <QTreeView>
#include <QUrl>
#include <QVBoxLayout>

#include <memory>
#include <utility>

#include "bridge.h"
#include "hub.h"
#include "layout.h"
#include "look.h"
#include "pane.h"
#include "style.h"

QHash<quint64, TabView *> TabView::s_tabs;

namespace {
enum Page { ListPage, LoadingPage, MessagePage };
constexpr int NameRole = Qt::UserRole + 1;
constexpr int DirRole = Qt::UserRole + 2;
QByteArray u8(const QString &s) { return s.toUtf8(); }
} // namespace

TabView::TabView(const QString &encoded, QWidget *parent) : QWidget(parent) {
    m_id = shellship_browser_new(encoded.isEmpty() ? nullptr : u8(encoded).constData());
    s_tabs.insert(m_id, this);

    auto *layout = new QVBoxLayout(this);
    layout->setContentsMargins(0, 0, 0, 0);
    layout->setSpacing(0);

    // The path bar: one button per folder, as Dolphin's breadcrumbs.
    m_pathBar = new QWidget(this);
    m_pathBar->setObjectName(QStringLiteral("pathbar"));
    m_pathBar->setAttribute(Qt::WA_StyledBackground);
    auto *barLayout = new QHBoxLayout(m_pathBar);
    barLayout->setContentsMargins(ui::unit(), ui::unit() / 3, ui::unit(), ui::unit() / 3);
    barLayout->setSpacing(0);
    auto *crumbHolder = new QWidget(m_pathBar);
    m_crumbs = new QHBoxLayout(crumbHolder);
    m_crumbs->setContentsMargins(0, 0, 0, 0);
    m_crumbs->setSpacing(0);
    barLayout->addWidget(crumbHolder);
    barLayout->addStretch(1);
    layout->addWidget(m_pathBar);

    m_filterBar = new QWidget(this);
    auto *filterLayout = new QHBoxLayout(m_filterBar);
    filterLayout->setContentsMargins(ui::unit(), ui::unit() / 3, ui::unit(), ui::unit() / 3);
    m_filter = new QLineEdit(m_filterBar);
    m_filter->setPlaceholderText(tr("Text in the name, or a pattern like *.log"));
    m_filter->addAction(QIcon::fromTheme(QStringLiteral("view-filter")), QLineEdit::LeadingPosition);
    m_filter->installEventFilter(this);
    filterLayout->addWidget(m_filter);
    auto *filterClose = new QToolButton(m_filterBar);
    filterClose->setIcon(QIcon::fromTheme(QStringLiteral("dialog-close")));
    filterClose->setToolTip(tr("Show everything again (Escape)"));
    filterClose->setAutoRaise(true);
    filterLayout->addWidget(filterClose);
    m_filterBar->hide();
    layout->addWidget(m_filterBar);
    connect(filterClose, &QToolButton::clicked, this, [this] {
        closeFilter();
        focusList();
    });
    connect(m_filter, &QLineEdit::textChanged, this, [this](const QString &text) {
        m_proxy->setText(text);
        regroup();
        emit changed();
        emit filterChanged();
    });
    connect(m_filter, &QLineEdit::returnPressed, this, &TabView::focusFirst);

    m_pages = new QStackedWidget(this);
    m_model = new FileModel(this);
    m_model->setBrowser(m_id);
    m_proxy = new FileSortProxy(this);
    m_proxy->setSourceModel(m_model);

    m_views = new QStackedWidget(m_pages);

    // List view.
    m_view = new QTreeView(m_views);
    m_view->setModel(m_proxy);
    m_view->setRootIsDecorated(false);
    m_view->setItemsExpandable(false);
    m_view->setUniformRowHeights(true);
    m_view->setAllColumnsShowFocus(true);
    m_view->setSortingEnabled(true);
    m_view->setSelectionBehavior(QAbstractItemView::SelectRows);
    m_view->sortByColumn(FileModel::Name, Qt::AscendingOrder);
    m_view->setItemDelegateForColumn(FileModel::Name, new NameDelegate(m_view));
    setupItemView(m_view);
    QHeaderView *h = m_view->header();
    h->setStretchLastSection(false);
    h->setSectionsMovable(true);
    h->setContextMenuPolicy(Qt::CustomContextMenu);
    connect(h, &QWidget::customContextMenuRequested, this, &TabView::headerMenu);
    connect(h, &QHeaderView::sectionMoved, this, [this] {
        if (!m_applying)
            saveOrder();
    });
    h->viewport()->setMouseTracking(true);
    h->viewport()->installEventFilter(this);
    connect(h, &QHeaderView::sortIndicatorChanged, this, [this](int column, Qt::SortOrder order) {
        if (!m_applying)
            sortBy(QString::fromLatin1(FileModel::columnId(column)), order == Qt::DescendingOrder);
    });
    m_views->addWidget(m_view);

    // Icon view: the same model and selection.
    m_icons = new QListView(m_views);
    m_icons->setModel(m_proxy);
    m_icons->setSelectionModel(m_view->selectionModel());
    m_icons->setViewMode(QListView::IconMode);
    m_icons->setResizeMode(QListView::Adjust);
    m_icons->setMovement(QListView::Static);
    m_icons->setIconSize(QSize(48, 48));
    m_icons->setGridSize(QSize(ui::chars(15), 48 + 2 * fontMetrics().lineSpacing() + ui::unit()));
    m_icons->setWordWrap(true);
    setupItemView(m_icons);
    m_views->addWidget(m_icons);

    // Column view: the parent folder, this folder, the selected subfolder.
    auto *columns = new QSplitter(Qt::Horizontal, m_views);
    m_columns = columns;
    m_parentList = new QListWidget(columns);
    m_parentList->setFrameShape(QFrame::NoFrame);
    connect(m_parentList, &QListWidget::itemClicked, this, [this](QListWidgetItem *i) {
        const QString parent = take(shellship_location_parent(u8(m_location).constData())).section(QLatin1Char('\t'), 0, 0);
        const QString target = take(shellship_location_join(u8(parent).constData(), u8(i->data(NameRole).toString()).constData()));
        if (i->data(DirRole).toBool())
            navigate(target);
        else
            navigateSelecting(parent, i->data(NameRole).toString());
    });
    m_currentList = new QListView(columns);
    m_currentList->setModel(m_proxy);
    m_currentList->setSelectionModel(m_view->selectionModel());
    setupItemView(m_currentList);
    m_childList = new QListWidget(columns);
    m_childList->setFrameShape(QFrame::NoFrame);
    connect(m_childList, &QListWidget::itemClicked, this, [this](QListWidgetItem *i) {
        QString name;
        bool isDir = false;
        if (!singleSelection(&name, &isDir) || !isDir)
            return;
        const QString folder = take(shellship_location_join(u8(m_location).constData(), u8(name).constData()));
        if (i->data(DirRole).toBool())
            navigate(take(shellship_location_join(u8(folder).constData(), u8(i->data(NameRole).toString()).constData())));
        else
            navigateSelecting(folder, i->data(NameRole).toString());
    });
    columns->setSizes({1, 1, 1});
    m_views->addWidget(columns);
    connect(m_view->selectionModel(), &QItemSelectionModel::currentChanged, this, [this] {
        if (m_mode != Columns)
            return;
        QString name;
        bool isDir = false;
        m_childList->clear();
        if (singleSelection(&name, &isDir) && isDir)
            listInto(m_childList, take(shellship_location_join(u8(m_location).constData(), u8(name).constData())), QString());
    });

    connect(m_view->selectionModel(), &QItemSelectionModel::selectionChanged, this, &TabView::changed);
    m_pages->addWidget(m_views);

    // Over the list, which still takes drops and its menu.
    m_empty = ui::empty(QString(), m_views);
    m_empty->setAttribute(Qt::WA_TransparentForMouseEvents);
    m_views->installEventFilter(this);
    connect(this, &TabView::changed, this, &TabView::showEmpty);

    m_pages->addWidget(ui::empty(tr("Loading…"), m_pages));

    auto *messagePage = new QWidget(m_pages);
    auto *ml = new QVBoxLayout(messagePage);
    ml->addStretch(1);
    m_message = new QLabel(messagePage);
    m_message->setWordWrap(true);
    m_message->setAlignment(Qt::AlignCenter);
    m_message->setTextInteractionFlags(Qt::TextSelectableByMouse);
    ml->addWidget(m_message);
    m_retry = new QPushButton(QIcon::fromTheme(QStringLiteral("view-refresh")), tr("Try Again"), messagePage);
    connect(m_retry, &QPushButton::clicked, this, &TabView::reload);
    auto *rl = new QHBoxLayout();
    rl->addStretch(1);
    rl->addWidget(m_retry);
    rl->addStretch(1);
    ml->addLayout(rl);
    ml->addStretch(1);
    m_pages->addWidget(messagePage);
    layout->addWidget(m_pages, 1);

    setActive(false);
    m_location = this->encoded();
    applyView();
    shellship_browser_reload(m_id);
}

TabView::~TabView() {
    s_tabs.remove(m_id);
    shellship_browser_free(m_id);
}

// What every view of the listing shares: selection, opening, drag and drop,
// the context menu.
void TabView::setupItemView(QAbstractItemView *v) {
    v->setSelectionMode(QAbstractItemView::ExtendedSelection);
    v->setEditTriggers(QAbstractItemView::NoEditTriggers);
    v->setFrameShape(QFrame::NoFrame);
    // Drag items to the other pane or to other applications; drops land in
    // this tab's folder (copy, or move with Shift).
    v->setDragEnabled(true);
    v->setDragDropMode(QAbstractItemView::DragOnly);
    v->viewport()->setAcceptDrops(true);
    v->setContextMenuPolicy(Qt::CustomContextMenu);
    connect(v, &QWidget::customContextMenuRequested, this, [this, v](const QPoint &pos) {
        emit activated();
        QModelIndex i = v->indexAt(pos);
        // "..": as empty space (the folder's menu).
        if (i.isValid() && !m_model->item(m_proxy->mapToSource(i).row()).isFile())
            i = QModelIndex();
        if (i.isValid() && !v->selectionModel()->isRowSelected(i.row(), QModelIndex()))
            v->selectionModel()->setCurrentIndex(i, QItemSelectionModel::ClearAndSelect | QItemSelectionModel::Rows);
        if (!i.isValid())
            v->clearSelection();
        emit contextMenuRequested(v->viewport()->mapToGlobal(pos), i.isValid());
    });
    v->installEventFilter(this);
    v->viewport()->installEventFilter(this);
    connect(v, &QAbstractItemView::activated, this, &TabView::openIndex);
    connect(v, &QAbstractItemView::clicked, this, [this](const QModelIndex &i) {
        if (const FileItem &it = m_model->item(m_proxy->mapToSource(i).row()); it.header)
            toggleGroup(it.place);
    });
}

void TabView::dispatch(quint64 id, int kind, const char *text) {
    if (TabView *t = s_tabs.value(id))
        t->onEvent(kind, text ? QString::fromUtf8(text) : QString());
}

QList<TabView *> TabView::all() { return s_tabs.values(); }

QVector<quint32> TabView::selectedIndices() const {
    QVector<quint32> out;
    for (const QModelIndex &i : m_view->selectionModel()->selectedRows())
        if (const FileItem &it = m_model->item(m_proxy->mapToSource(i).row()); it.isFile())
            out << it.index;
    return out;
}

QStringList TabView::selectedNames() const {
    QStringList out;
    for (const QModelIndex &i : m_view->selectionModel()->selectedRows())
        if (const FileItem &it = m_model->item(m_proxy->mapToSource(i).row()); it.isFile())
            out << it.name;
    return out;
}

QVector<FileItem> TabView::selectedItems() const {
    QVector<FileItem> out;
    for (const QModelIndex &i : m_view->selectionModel()->selectedRows())
        if (const FileItem &it = m_model->item(m_proxy->mapToSource(i).row()); it.isFile())
            out << it;
    return out;
}

bool TabView::singleSelection(QString *name, bool *isDir) const {
    const QModelIndexList rows = m_view->selectionModel()->selectedRows();
    if (rows.size() != 1)
        return false;
    const FileItem &it = m_model->item(m_proxy->mapToSource(rows.first()).row());
    if (!it.isFile())
        return false;
    *name = it.name;
    *isDir = it.isDir;
    return true;
}

QStringList TabView::allNames() const {
    QStringList out;
    for (int r = 0; r < m_model->rowCount(); ++r)
        if (m_model->item(r).isFile())
            out << m_model->item(r).name;
    return out;
}

QVector<FileItem> TabView::shownItems() const {
    QVector<FileItem> out;
    for (int r = 0; r < m_proxy->rowCount(); ++r)
        if (const FileItem &it = m_model->item(m_proxy->mapToSource(m_proxy->index(r, 0)).row()); it.isFile())
            out << it;
    return out;
}

void TabView::selectNames(const QStringList &names, int mode) {
    QItemSelection sel;
    for (int r = 0; r < m_proxy->rowCount(); ++r) {
        const QModelIndex i = m_proxy->index(r, 0);
        if (names.contains(m_model->item(m_proxy->mapToSource(i).row()).name))
            sel.select(i, i);
    }
    const auto flags = mode == 0 ? QItemSelectionModel::ClearAndSelect : mode == 1 ? QItemSelectionModel::Select : QItemSelectionModel::Deselect;
    m_view->selectionModel()->select(sel, flags | QItemSelectionModel::Rows);
}

void TabView::navigateSelecting(const QString &encoded, const QString &name) {
    shellship_browser_navigate_selecting(m_id, u8(encoded).constData(), u8(name).constData());
}

void TabView::refresh() {
    m_keep = selectedNames();
    reload();
}

void TabView::setTag(const QString &tag) {
    m_proxy->setTag(tag);
    regroup();
    emit changed();
}

void TabView::selectAll() { m_view->selectAll(); }

void TabView::invertSelection() {
    QItemSelection all;
    for (int r = 0; r < m_proxy->rowCount(); ++r)
        if (const QModelIndex i = m_proxy->index(r, 0); m_model->item(m_proxy->mapToSource(i).row()).isFile())
            all.select(i, i);
    m_view->selectionModel()->select(all, QItemSelectionModel::Toggle | QItemSelectionModel::Rows);
}

void TabView::toggleFilter() {
    if (m_filterBar->isVisible()) {
        closeFilter();
        focusList();
    } else {
        m_filterBar->show();
        m_filter->setFocus();
    }
}

QString TabView::filter() const {
    return m_filter->text();
}

void TabView::setFilter(const QString &text) {
    m_filter->setText(text);
}

void TabView::closeFilter() {
    m_filterBar->hide();
    m_filter->clear();
}

// The first file gets the focus and is selected.
void TabView::focusFirst() {
    focusList();
    for (int r = 0; r < m_proxy->rowCount(); ++r) {
        const QModelIndex i = m_proxy->index(r, 0);
        if (!m_model->item(m_proxy->mapToSource(i).row()).isFile())
            continue;
        m_view->selectionModel()->setCurrentIndex(i, QItemSelectionModel::ClearAndSelect | QItemSelectionModel::Rows);
        break;
    }
}

void TabView::setMarks(const TabView *other) { m_model->setMarks(other ? other->id() : 0); }

void TabView::askFree() {
    const QString asked = m_location;
    shellship_free_space(Hub::instance()->request(this, [this, asked](const QString &free) {
        if (asked == m_location && m_free != free) {
            m_free = free;
            emit changed();
        }
    }), m_id);
}

QString TabView::encoded() const { return take(shellship_browser_encoded(m_id)); }
QString TabView::device() const { return take(shellship_browser_device(m_id)); }
QString TabView::display() const { return take(shellship_browser_display(m_id)); }
bool TabView::remote() const { return shellship_browser_remote(m_id); }

QString TabView::status() const {
    if (m_pages->currentIndex() == MessagePage)
        return {};
    int shown = 0, hidden = 0;
    for (int r = 0; r < m_model->rowCount(); ++r)
        if (m_model->item(r).isFile())
            ++(m_proxy->shows(m_model->item(r)) ? shown : hidden);
    int selected = 0;
    quint64 bytes = 0;
    for (const QModelIndex &i : m_view->selectionModel()->selectedRows())
        if (const FileItem &it = m_model->item(m_proxy->mapToSource(i).row()); it.isFile()) {
            ++selected;
            bytes += it.size;
        }
    QString s = shown == 1 ? tr("1 item") : tr("%1 items").arg(shown);
    if (hidden > 0)
        s += tr(" (%1 hidden)").arg(hidden);
    if (selected > 0)
        s += tr(", %1 selected").arg(selected);
    if (bytes > 0)
        s += QStringLiteral(" (%1)").arg(take(shellship_format_size(bytes)));
    if (!m_free.isEmpty())
        s += tr(" — %1 available").arg(m_free);
    return s;
}

void TabView::navigate(const QString &encoded) { shellship_browser_navigate(m_id, u8(encoded).constData()); }
void TabView::back() { shellship_browser_back(m_id); }
void TabView::forward() { shellship_browser_forward(m_id); }
void TabView::up() { shellship_browser_up(m_id); }
void TabView::reload() { shellship_browser_reload(m_id); }

void TabView::focusList() {
    switch (m_mode) {
    case List: m_view->setFocus(); break;
    case Icons: m_icons->setFocus(); break;
    case Columns: m_currentList->setFocus(); break;
    }
}

void TabView::sortBy(const QString &column, bool descending) {
    shellship_view_sort(m_id, u8(column).constData(), descending);
    applyView();
}

// Show the folder as its options say.
void TabView::applyView() {
    const QStringList now = take(shellship_view(m_id)).split(QChar(0x1f));
    const QStringList before = std::exchange(m_shown, now);
    applyLook();
    applyColumns();
    const int column = FileModel::columnFor(now.value(Sort));
    if (column >= 0) {
        m_applying = true;
        m_view->sortByColumn(column, now.value(Descending) == QLatin1String("1") ? Qt::DescendingOrder : Qt::AscendingOrder);
        m_applying = false;
    }
    const auto different = [&](std::initializer_list<ViewField> fields) {
        return std::any_of(fields.begin(), fields.end(), [&](ViewField f) { return before.value(f) != now.value(f); });
    };
    if (different({Mode}))
        setViewMode(now.value(Mode) == QLatin1String("icons") ? Icons : now.value(Mode) == QLatin1String("columns") ? Columns : List);
    if (different({Sort, Descending, FoldersFirst, GroupBy, ShowHidden})) {
        m_proxy->setShowHidden(now.value(ShowHidden) == QLatin1String("1"));
        m_proxy->setFoldersFirst(now.value(FoldersFirst) == QLatin1String("1"));
        regroup();
        emit changed();
    }
    if (different({FolderSizes})) {
        shellship_view_count_sizes(m_id, false);
        m_model->updateSizes();
    }
    emit viewChanged();
}

// What an empty list means.
void TabView::showEmpty() {
    int shown = 0, hidden = 0;
    for (int r = 0; r < m_model->rowCount(); ++r)
        if (m_model->item(r).isFile())
            ++(m_proxy->shows(m_model->item(r)) ? shown : hidden);
    const bool none = m_listed && m_pages->currentIndex() == ListPage && shown == 0;
    if (none) {
        QString text = tr("Empty folder");
        if (!m_filter->text().isEmpty())
            text = tr("Nothing found") + QLatin1Char('\n') + tr("Escape shows everything again.");
        else if (hidden > 0)
            text += QLatin1Char('\n') + take(shellship_hidden_items(hidden));
        m_empty->setText(text);
        m_empty->setGeometry(m_views->rect());
        m_empty->raise();
    }
    m_empty->setVisible(none);
}

void TabView::regroup() {
    m_model->group([this](const FileItem &it) { return m_proxy->shows(it); });
    m_proxy->invalidate();
}

void TabView::toggleGroup(quint32 place) {
    shellship_view_group_toggle(m_id, place);
    regroup();
    // The keyboard goes on from the title.
    for (int r = 0; r < m_proxy->rowCount(); ++r) {
        const QModelIndex i = m_proxy->index(r, 0);
        const FileItem &it = m_model->item(m_proxy->mapToSource(i).row());
        if (it.header && it.place == place)
            m_view->selectionModel()->setCurrentIndex(i, QItemSelectionModel::NoUpdate);
    }
    emit changed();
}

void TabView::setViewMode(ViewMode mode) {
    m_mode = mode;
    m_views->setCurrentIndex(mode);
    // Column view: the columns to the left are the enclosing folders.
    m_proxy->setShowParent(mode != Columns);
    if (mode == Columns)
        fillColumns();
}

// The lists of the other pane have the grey selection. Which pane is used is shown by its tab.
void TabView::setActive(bool active) {
    m_active = active;
    const QColor window = look::colour("bars", palette().color(QPalette::Window));
    m_pathBar->setStyleSheet(QStringLiteral("#pathbar { background: %1; border-bottom: 1px solid %2; }").arg(window.name(), palette().color(QPalette::Mid).name()));
    rebuildPathBar();
}

void TabView::rebuildPathBar() {
    while (QLayoutItem *item = m_crumbs->takeAt(0)) {
        delete item->widget();
        delete item;
    }
    const quint32 n = shellship_browser_crumb_count(m_id);
    const QColor dim = palette().color(QPalette::Disabled, QPalette::WindowText);
    for (quint32 i = 0; i < n; ++i) {
        char *label = nullptr;
        char *target = nullptr;
        if (!shellship_browser_crumb(m_id, i, &label, &target))
            continue;
        const QString text = take(label);
        const QString enc = take(target);
        if (i > 1) {
            auto *sep = new QLabel(QStringLiteral("›"));
            sep->setEnabled(false);
            m_crumbs->addWidget(sep);
        }
        auto *b = new QToolButton();
        b->setText(text);
        b->setAutoRaise(true);
        b->setToolTip(enc);
        const bool last = i + 1 == n;
        if (last) {
            QFont f = b->font();
            f.setBold(true);
            b->setFont(f);
        }
        QPalette bp = b->palette();
        if (!last)
            bp.setColor(QPalette::ButtonText, dim);
        b->setPalette(bp);
        connect(b, &QToolButton::clicked, this, [this, enc, last] {
            emit activated();
            if (!last)
                navigate(enc);
        });
        // “/” alone would be a narrow one.
        b->setMinimumWidth(b->sizeHint().height());
        m_crumbs->addWidget(b);
    }
}

// Columns as the settings say for local folders or servers: which, in what
// order, how wide.
void TabView::applyColumns() {
    m_applying = true;
    QHeaderView *h = m_view->header();
    const int cw = m_view->fontMetrics().averageCharWidth();
    int visual = 0;
    m_wanted.clear();
    for (const QString &line : take(shellship_columns(m_id, remote(), side())).split(QLatin1Char('\n'), Qt::SkipEmptyParts)) {
        const QStringList f = line.split(QLatin1Char('\t'));
        const int c = FileModel::columnFor(f.value(0));
        if (c < 0)
            continue;
        const bool shown = f.value(2) == QLatin1String("1");
        const int own = f.value(3).toInt();
        const int width = own > 0 ? own : FileModel::defaultWidth(c, cw);
        if (shown)
            m_wanted.insert(c, width);
        else
            m_view->setColumnHidden(c, true);
        h->moveSection(h->visualIndex(c), visual++);
        if (c == FileModel::Name) {
            h->setSectionResizeMode(c, QHeaderView::Stretch);
        } else {
            // Its edges are dragged as arrange.rs says: Qt would move the other edge, because the names take the rest.
            h->setSectionResizeMode(c, QHeaderView::Fixed);
            h->resizeSection(c, width);
        }
    }
    m_applying = false;
    fitColumns();
}

// 0: the left or upper pane.
int TabView::side() const {
    for (QWidget *p = parentWidget(); p; p = p->parentWidget())
        if (auto *pane = qobject_cast<Pane *>(p))
            return pane->side();
    return 0;
}

std::optional<TabView::ColumnEdge> TabView::edgeAt(int x) const {
    const QHeaderView *h = m_view->header();
    const int reach = qMax(4, h->style()->pixelMetric(QStyle::PM_HeaderGripMargin, nullptr, h));
    int left = -1;
    for (int v = 0; v < h->count(); ++v) {
        const int c = h->logicalIndex(v);
        if (h->isSectionHidden(c))
            continue;
        if (left >= 0 && qAbs(x - h->sectionViewportPosition(c)) <= reach)
            return ColumnEdge{left, c, h->sectionSize(left), h->sectionSize(c), x};
        left = c;
    }
    return {};
}

// The lines between the titles of the columns.
bool TabView::headerEvent(QEvent *event) {
    QHeaderView *h = m_view->header();
    const auto type = event->type();
    if (type == QEvent::Leave && !m_edge)
        h->viewport()->unsetCursor();
    if (type != QEvent::MouseButtonPress && type != QEvent::MouseMove && type != QEvent::MouseButtonRelease && type != QEvent::MouseButtonDblClick)
        return false;
    auto *e = static_cast<QMouseEvent *>(event);
    const int x = e->position().toPoint().x();
    if (type == QEvent::MouseMove && m_edge) {
        const auto least = [this](int c) { return c == FileModel::Name ? m_view->fontMetrics().averageCharWidth() * 16 : shellship_column_least(); };
        const int left = shellship_column_edge(m_edge->leftWidth, least(m_edge->left), m_edge->rightWidth, least(m_edge->right), x - m_edge->from);
        for (const auto &[c, width] : {std::pair(m_edge->left, left), std::pair(m_edge->right, m_edge->leftWidth + m_edge->rightWidth - left)}) {
            if (c == FileModel::Name)
                continue;
            h->resizeSection(c, width);
            m_wanted.insert(c, width);
        }
        return true;
    }
    if (type == QEvent::MouseButtonRelease && m_edge) {
        QStringList widths;
        for (const int c : {m_edge->left, m_edge->right})
            if (c != FileModel::Name)
                widths << QString::fromLatin1(FileModel::columnId(c)) + QLatin1Char('\t') + QString::number(h->sectionSize(c));
        m_edge.reset();
        shellship_column_widths(side(), u8(widths.join(QLatin1Char('\n'))).constData());
        return true;
    }
    const auto edge = e->buttons() == Qt::NoButton || e->button() == Qt::LeftButton ? edgeAt(x) : std::nullopt;
    if (!edge) {
        if (type == QEvent::MouseMove && h->viewport()->cursor().shape() == Qt::SplitHCursor)
            h->viewport()->unsetCursor();
        return false;
    }
    if (type == QEvent::MouseMove)
        h->viewport()->setCursor(Qt::SplitHCursor);
    else if (type == QEvent::MouseButtonPress)
        m_edge = edge;
    return true;
}

// The names keep some room: without it the columns at the end give way.
void TabView::fitColumns() {
    const bool before = std::exchange(m_applying, true);
    QHeaderView *h = m_view->header();
    int left = m_view->viewport()->width() - m_view->fontMetrics().averageCharWidth() * 16;
    for (int v = 0; v < h->count(); ++v) {
        const int c = h->logicalIndex(v);
        if (!m_wanted.contains(c))
            continue;
        if (c != FileModel::Name)
            left -= m_wanted.value(c);
        const bool hidden = c != FileModel::Name && left < 0;
        if (m_view->isColumnHidden(c) != hidden)
            m_view->setColumnHidden(c, hidden);
    }
    m_applying = before;
}

void TabView::saveOrder() {
    QHeaderView *h = m_view->header();
    QStringList shown;
    for (int v = 0; v < h->count(); ++v) {
        const int c = h->logicalIndex(v);
        if (m_wanted.contains(c))
            shown << QString::fromLatin1(FileModel::columnId(c));
    }
    shellship_column_order(m_id, u8(shown.join(QLatin1Char('\n'))).constData(), remote());
}

// The header's menu, as GTK's: columns to show, move the one clicked, reset.
void TabView::headerMenu(const QPoint &pos) {
    QHeaderView *h = m_view->header();
    const int clicked = h->logicalIndexAt(pos);
    const bool remote = m_model->remote();
    QMenu menu(this);
    menu.addSection(remote ? tr("Columns on Servers") : tr("Columns in Local Folders"));
    for (int c = 1; c < FileModel::ColumnCount; ++c) {
        QAction *a = menu.addAction(m_model->headerData(c, Qt::Horizontal, Qt::DisplayRole).toString());
        a->setCheckable(true);
        a->setChecked(m_wanted.contains(c));
        connect(a, &QAction::toggled, this, [this, c, remote](bool on) {
            shellship_column_show(m_id, FileModel::columnId(c), remote, on);
        });
    }
    if (clicked > 0) {
        menu.addSeparator();
        const QByteArray id = FileModel::columnId(clicked);
        connect(menu.addAction(QIcon::fromTheme(QStringLiteral("go-previous")), tr("Move Left")), &QAction::triggered, this, [this, id, remote] {
            shellship_column_move(m_id, id.constData(), remote, -1);
        });
        connect(menu.addAction(QIcon::fromTheme(QStringLiteral("go-next")), tr("Move Right")), &QAction::triggered, this, [this, id, remote] {
            shellship_column_move(m_id, id.constData(), remote, 1);
        });
    }
    menu.addSeparator();
    connect(menu.addAction(tr("Reset Columns")), &QAction::triggered, this, [this] {
        shellship_columns_reset(m_id, side());
    });
    menu.exec(h->mapToGlobal(pos));
}

// The column view's side lists: the parent folder, the selected subfolder.
void TabView::fillColumns() {
    m_parentList->clear();
    m_childList->clear();
    const QString pair = take(shellship_location_parent(u8(m_location).constData()));
    if (!pair.isEmpty())
        listInto(m_parentList, pair.section(QLatin1Char('\t'), 0, 0), pair.section(QLatin1Char('\t'), 1));
    QString name;
    bool isDir = false;
    if (singleSelection(&name, &isDir) && isDir)
        listInto(m_childList, take(shellship_location_join(u8(m_location).constData(), u8(name).constData())), QString());
}

void TabView::applyLook() {
    // The icon sets the height of a row (Breeze draws small ones monochrome).
    const int icon = rowIconSize(viewOption(RowHeight));
    const bool zebra = shellship_setting_bool("zebra");
    for (QAbstractItemView *v : {static_cast<QAbstractItemView *>(m_view), static_cast<QAbstractItemView *>(m_parentList), static_cast<QAbstractItemView *>(m_currentList),
                                 static_cast<QAbstractItemView *>(m_childList)})
        v->setIconSize(QSize(icon, icon));
    m_view->setAlternatingRowColors(zebra);
    QFont f = QApplication::font("QAbstractItemView");
    const int percent = take(shellship_setting("list-text")).toInt();
    if (f.pointSizeF() > 0)
        f.setPointSizeF(f.pointSizeF() * percent / 100);
    else
        f.setPixelSize(qMax(1, f.pixelSize() * percent / 100));
    if (f != m_view->font()) {
        for (QAbstractItemView *v : {static_cast<QAbstractItemView *>(m_view), static_cast<QAbstractItemView *>(m_parentList), static_cast<QAbstractItemView *>(m_currentList),
                                     static_cast<QAbstractItemView *>(m_childList)})
            v->setFont(f);
        applyColumns();
    }
    setActive(m_active);
}

void TabView::listInto(QListWidget *list, const QString &encoded, const QString &select) {
    const bool hidden = viewOption(ShowHidden) == QLatin1String("1");
    auto id = std::make_shared<quint64>(0);
    const quint64 req = Hub::instance()->request(list, [id, list, select, hidden](const QString &error) {
        Q_UNUSED(error);
        list->clear();
        for (const QString &line : take(shellship_listed(*id)).split(QLatin1Char('\n'), Qt::SkipEmptyParts)) {
            const QStringList f = line.split(QLatin1Char('\t'));
            if (f.size() < 3 || (!hidden && f[2] == QLatin1String("1")))
                continue;
            const bool dir = f[1] == QLatin1String("1");
            auto *i = new QListWidgetItem(dir ? look::folder() : QIcon::fromTheme(QStringLiteral("text-x-generic")), f[0], list);
            i->setData(NameRole, f[0]);
            i->setData(DirRole, dir);
            if (f[0] == select)
                list->setCurrentItem(i);
        }
        list->sortItems();
    });
    *id = req;
    shellship_list(req, u8(encoded).constData());
}

// What the browser has listed. `again`: count the sizes of folders once more.
void TabView::showListing(bool again) {
    m_model->clear();
    applyView();
    shellship_view_count_sizes(m_id, again);
    m_model->load(m_id, remote(), remote() ? QString() : display(), shellship_setting_bool("parent-row") && !take(shellship_location_parent(u8(encoded()).constData())).isEmpty());
    regroup();
    m_pages->setCurrentIndex(ListPage);
}

void TabView::onEvent(int kind, const QString &text) {
    switch (kind) {
    case SHELLSHIP_EVENT_MOVED: {
        const QString now = encoded();
        if (now != m_location) {
            const QString from = std::exchange(m_location, now);
            m_free.clear();
            closeFilter();
            emit moved(from, now);
        }
        rebuildPathBar();
        emit changed();
        break;
    }
    case SHELLSHIP_EVENT_LOADING:
        m_pages->setCurrentIndex(LoadingPage);
        break;
    case SHELLSHIP_EVENT_LOADED: {
        m_listed = true;
        askFree();
        showListing(true);
        QModelIndex current;
        // After a refresh: the same items selected again, where still there.
        const QStringList keep = std::exchange(m_keep, {});
        if (text.isEmpty() && !keep.isEmpty()) {
            QItemSelection sel;
            for (int r = 0; r < m_proxy->rowCount(); ++r) {
                const QModelIndex i = m_proxy->index(r, 0);
                if (keep.contains(m_model->item(m_proxy->mapToSource(i).row()).name)) {
                    sel.select(i, i);
                    if (!current.isValid())
                        current = i;
                }
            }
            m_view->selectionModel()->select(sel, QItemSelectionModel::ClearAndSelect | QItemSelectionModel::Rows);
            if (current.isValid())
                m_view->selectionModel()->setCurrentIndex(current, QItemSelectionModel::NoUpdate);
            emit changed();
            emit loaded();
            break;
        }
        if (!text.isEmpty()) {
            for (int r = 0; r < m_proxy->rowCount(); ++r) {
                const QModelIndex i = m_proxy->index(r, 0);
                if (m_model->item(m_proxy->mapToSource(i).row()).name == text) {
                    current = i;
                    break;
                }
            }
        }
        if (!current.isValid() && m_proxy->rowCount() > 0)
            current = m_proxy->index(0, 0);
        if (current.isValid()) {
            m_view->selectionModel()->setCurrentIndex(current, text.isEmpty() ? QItemSelectionModel::NoUpdate : QItemSelectionModel::ClearAndSelect | QItemSelectionModel::Rows);
            m_view->scrollTo(current);
            m_icons->scrollTo(current);
        }
        if (m_mode == Columns)
            fillColumns();
        emit changed();
        emit loaded();
        break;
    }
    case SHELLSHIP_EVENT_CHANGED: {
        // The list stays where it is, with the same items selected.
        const QStringList names = selectedNames();
        const QModelIndex at = m_view->currentIndex();
        const QString currentName = at.isValid() ? m_model->item(m_proxy->mapToSource(at).row()).name : QString();
        QHash<QAbstractItemView *, int> places;
        for (QAbstractItemView *v : {static_cast<QAbstractItemView *>(m_view), static_cast<QAbstractItemView *>(m_icons), static_cast<QAbstractItemView *>(m_currentList)})
            places.insert(v, v->verticalScrollBar()->value());
        showListing(false);
        selectNames(names, 0);
        for (int r = 0; r < m_proxy->rowCount(); ++r) {
            const QModelIndex i = m_proxy->index(r, 0);
            if (m_model->item(m_proxy->mapToSource(i).row()).name == currentName) {
                m_view->selectionModel()->setCurrentIndex(i, QItemSelectionModel::NoUpdate);
                break;
            }
        }
        for (auto p = places.cbegin(); p != places.cend(); ++p)
            p.key()->verticalScrollBar()->setValue(p.value());
        emit changed();
        break;
    }
    case SHELLSHIP_EVENT_SIZES:
        m_model->updateSizes();
        break;
    case SHELLSHIP_EVENT_FAILED:
        m_listed = false;
        m_free.clear();
        // Nothing of the old list can be selected or counted.
        m_model->clear();
        m_message->setText(text);
        m_retry->setVisible(true);
        m_pages->setCurrentIndex(MessagePage);
        emit changed();
        emit loaded();
        break;
    case SHELLSHIP_EVENT_LOOK:
        emit changed();
        emit viewChanged();
        break;
    }
}

void TabView::openIndex(const QModelIndex &index) {
    if (!index.isValid())
        return;
    const FileItem &it = m_model->item(m_proxy->mapToSource(index).row());
    // The click has closed or opened the group.
    if (it.header)
        return;
    if (it.parent) {
        up();
        return;
    }
    if (selectedIndices().size() > 1 && m_view->selectionModel()->isSelected(index)) {
        emit allOpened();
        return;
    }
    const QString file = take(shellship_browser_open(m_id, it.index));
    if (!file.isEmpty())
        emit fileOpened(file);
}

void TabView::openSelected() {
    const QModelIndexList rows = m_view->selectionModel()->selectedRows();
    if (rows.size() == 1)
        openIndex(rows.first());
    else
        emit allOpened();
}

// Drops: ShellShip's own items (from either pane) or files from other applications.
static QString dropPayload(const QMimeData *data) {
    if (data->hasFormat(QStringLiteral("application/x-shellship-items")))
        return QString::fromUtf8(data->data(QStringLiteral("application/x-shellship-items")));
    QStringList paths;
    for (const QUrl &u : data->urls())
        if (u.isLocalFile())
            paths << u.toLocalFile();
    return paths.join(QLatin1Char('\n'));
}

void TabView::keyboardMenu(QAbstractItemView *view) {
    emit activated();
    const QRect all = view->viewport()->rect();
    const QRect row = view->visualRect(view->currentIndex());
    const QPoint at(qBound(all.left(), row.left() + 40, all.right()), qBound(all.top(), row.bottom(), all.bottom()));
    emit contextMenuRequested(view->viewport()->mapToGlobal(at), !selectedIndices().isEmpty());
}

// The buttons for back and forward.
bool TabView::mouseButton(QMouseEvent *event) {
    if (event->button() == Qt::BackButton)
        back();
    else if (event->button() == Qt::ForwardButton)
        forward();
    else
        return false;
    return true;
}

void TabView::mousePressEvent(QMouseEvent *event) {
    emit activated();
    if (!mouseButton(event))
        QWidget::mousePressEvent(event);
}

bool TabView::eventFilter(QObject *watched, QEvent *event) {
    if (watched == m_view->header()->viewport())
        return headerEvent(event);
    if (watched == m_views) {
        if (event->type() == QEvent::Resize)
            m_empty->setGeometry(m_views->rect());
        return false;
    }
    if (watched == m_view->viewport() && event->type() == QEvent::Resize)
        fitColumns();
    if (event->type() == QEvent::FocusIn || event->type() == QEvent::MouseButtonPress)
        emit activated();
    if (event->type() == QEvent::MouseButtonPress && mouseButton(static_cast<QMouseEvent *>(event)))
        return true;
    if (watched == m_filter && event->type() == QEvent::KeyPress) {
        const int key = static_cast<QKeyEvent *>(event)->key();
        if (key == Qt::Key_Escape) {
            closeFilter();
            focusList();
            return true;
        }
        if (key == Qt::Key_Down) {
            focusFirst();
            return true;
        }
    }
    auto *view = qobject_cast<QAbstractItemView *>(watched);
    // Space is also the key of the preview: on the title of a group it is ours.
    if (view && event->type() == QEvent::ShortcutOverride && static_cast<QKeyEvent *>(event)->key() == Qt::Key_Space) {
        const QModelIndex i = view->currentIndex();
        if (i.isValid() && m_model->item(m_proxy->mapToSource(i).row()).header) {
            event->accept();
            return true;
        }
    }
    // From the keyboard the menu is for the selection, wherever the pointer or the middle of the list is.
    if (event->type() == QEvent::ContextMenu && static_cast<QContextMenuEvent *>(event)->reason() == QContextMenuEvent::Keyboard) {
        auto *v = view ? view : qobject_cast<QAbstractItemView *>(watched->parent());
        if (v) {
            keyboardMenu(v);
            return true;
        }
    }
    if (view && event->type() == QEvent::KeyPress) {
        auto *k = static_cast<QKeyEvent *>(event);
        if (k->key() == Qt::Key_F10 && k->modifiers() == Qt::ShiftModifier) {
            keyboardMenu(view);
            return true;
        }
        if (k->key() == Qt::Key_Backspace) {
            up();
            return true;
        }
        if (k->key() == Qt::Key_Escape && (m_filterBar->isVisible() || !m_filter->text().isEmpty())) {
            closeFilter();
            return true;
        }
        const QModelIndex i = view->currentIndex();
        if (i.isValid() && (k->key() == Qt::Key_Return || k->key() == Qt::Key_Enter || k->key() == Qt::Key_Space)) {
            if (const FileItem &it = m_model->item(m_proxy->mapToSource(i).row()); it.header) {
                toggleGroup(it.place);
                return true;
            }
        }
        // Otherwise the list goes to the name that is typed.
        const QString typed = k->text();
        if (!typed.isEmpty() && typed.at(0).isPrint() && !typed.at(0).isSpace() && !(k->modifiers() & (Qt::ControlModifier | Qt::AltModifier | Qt::MetaModifier))
            && take(shellship_setting("typing")) == QLatin1String("filter")) {
            m_filterBar->show();
            m_filter->setFocus();
            m_filter->insert(typed);
            return true;
        }
    }
    QWidget *viewport = nullptr;
    for (QAbstractItemView *v : std::initializer_list<QAbstractItemView *>{m_view, m_icons, m_currentList})
        if (v && watched == v->viewport())
            viewport = v->viewport();
    if (viewport) {
        auto *source = [&]() -> QObject * {
            if (event->type() == QEvent::DragEnter || event->type() == QEvent::DragMove || event->type() == QEvent::Drop)
                return static_cast<QDropEvent *>(event)->source();
            return nullptr;
        }();
        const bool ours = source && (source == m_view || source == m_icons || source == m_currentList);
        if (event->type() == QEvent::DragEnter || event->type() == QEvent::DragMove) {
            auto *d = static_cast<QDragMoveEvent *>(event);
            // Not onto the pane it came from.
            if (!ours && !dropPayload(d->mimeData()).isEmpty()) {
                d->setDropAction(d->modifiers() & Qt::ShiftModifier ? Qt::MoveAction : Qt::CopyAction);
                d->accept();
            } else {
                d->ignore();
            }
            return true;
        }
        if (event->type() == QEvent::Drop) {
            auto *d = static_cast<QDropEvent *>(event);
            const QString payload = dropPayload(d->mimeData());
            if (ours || payload.isEmpty())
                return true;
            d->acceptProposedAction();
            emit activated();
            emit dropped(payload, d->modifiers() & Qt::ShiftModifier);
            return true;
        }
    }
    return QWidget::eventFilter(watched, event);
}

void TabView::changeEvent(QEvent *event) {
    QWidget::changeEvent(event);
    if (event->type() == QEvent::PaletteChange && m_pathBar)
        setActive(m_active);
}
