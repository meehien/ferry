#include "tabview.h"

#include <QEvent>
#include <QHBoxLayout>
#include <QHeaderView>
#include <QKeyEvent>
#include <QDragMoveEvent>
#include <QDropEvent>
#include <QMimeData>
#include <QUrl>

#include <utility>
#include <QLabel>
#include <QPushButton>
#include <QScrollArea>
#include <QStackedWidget>
#include <QToolButton>
#include <QTreeView>
#include <QVBoxLayout>

#include "bridge.h"
#include "filemodel.h"

QHash<quint64, TabView *> TabView::s_tabs;

enum Page { ListPage, LoadingPage, MessagePage };

TabView::TabView(const QString &encoded, QWidget *parent) : QWidget(parent) {
    m_id = shellship_browser_new(encoded.isEmpty() ? nullptr : encoded.toUtf8().constData());
    s_tabs.insert(m_id, this);

    auto *layout = new QVBoxLayout(this);
    layout->setContentsMargins(0, 0, 0, 0);
    layout->setSpacing(0);

    // The path bar: one button per folder, as Dolphin's breadcrumbs.
    m_pathBar = new QWidget(this);
    m_pathBar->setObjectName(QStringLiteral("pathbar"));
    m_pathBar->setAttribute(Qt::WA_StyledBackground);
    auto *barLayout = new QHBoxLayout(m_pathBar);
    barLayout->setContentsMargins(6, 2, 6, 2);
    barLayout->setSpacing(0);
    auto *crumbHolder = new QWidget(m_pathBar);
    m_crumbs = new QHBoxLayout(crumbHolder);
    m_crumbs->setContentsMargins(0, 0, 0, 0);
    m_crumbs->setSpacing(0);
    barLayout->addWidget(crumbHolder);
    barLayout->addStretch(1);
    layout->addWidget(m_pathBar);

    m_pages = new QStackedWidget(this);
    m_model = new FileModel(this);
    m_model->setBrowser(m_id);
    m_proxy = new FileSortProxy(this);
    m_proxy->setSourceModel(m_model);
    m_proxy->setShowHidden(shellship_setting_bool("show-hidden"));
    m_proxy->setFoldersFirst(shellship_setting_bool("folders-first"));

    m_view = new QTreeView(m_pages);
    m_view->setModel(m_proxy);
    m_view->setRootIsDecorated(false);
    m_view->setItemsExpandable(false);
    m_view->setUniformRowHeights(true);
    m_view->setAllColumnsShowFocus(true);
    m_view->setSortingEnabled(true);
    m_view->setSelectionMode(QAbstractItemView::ExtendedSelection);
    m_view->setSelectionBehavior(QAbstractItemView::SelectRows);
    m_view->setAlternatingRowColors(true);
    // Compact rows, as a dual-pane manager wants (Breeze draws small icons monochrome).
    m_view->setIconSize(QSize(22, 22));
    // Drag items to the other pane or to other applications; drops land in
    // this tab's folder (copy, or move with Shift).
    m_view->setDragEnabled(true);
    m_view->setDragDropMode(QAbstractItemView::DragOnly);
    m_view->viewport()->setAcceptDrops(true);
    m_view->setContextMenuPolicy(Qt::CustomContextMenu);
    connect(m_view, &QWidget::customContextMenuRequested, this, [this](const QPoint &pos) {
        emit activated();
        const QModelIndex i = m_view->indexAt(pos);
        if (i.isValid() && !m_view->selectionModel()->isRowSelected(i.row(), QModelIndex()))
            m_view->selectionModel()->setCurrentIndex(i, QItemSelectionModel::ClearAndSelect | QItemSelectionModel::Rows);
        if (!i.isValid())
            m_view->clearSelection();
        emit contextMenuRequested(m_view->viewport()->mapToGlobal(pos), i.isValid());
    });
    m_view->setFrameShape(QFrame::NoFrame);
    m_view->setEditTriggers(QAbstractItemView::NoEditTriggers);
    m_view->sortByColumn(FileModel::Name, Qt::AscendingOrder);
    m_view->header()->setStretchLastSection(false);
    m_view->installEventFilter(this);
    m_view->viewport()->installEventFilter(this);
    connect(m_view, &QTreeView::activated, this, &TabView::openIndex);
    connect(m_view->selectionModel(), &QItemSelectionModel::selectionChanged, this, &TabView::changed);
    m_pages->addWidget(m_view);

    auto *loading = new QLabel(tr("Loading…"), m_pages);
    loading->setAlignment(Qt::AlignCenter);
    loading->setEnabled(false);
    m_pages->addWidget(loading);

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
    shellship_browser_reload(m_id);
}

TabView::~TabView() {
    s_tabs.remove(m_id);
    shellship_browser_free(m_id);
}

void TabView::dispatch(quint64 id, int kind, const char *text) {
    if (TabView *t = s_tabs.value(id))
        t->onEvent(kind, text ? QString::fromUtf8(text) : QString());
}

QList<TabView *> TabView::all() { return s_tabs.values(); }

QVector<quint32> TabView::selectedIndices() const {
    QVector<quint32> out;
    for (const QModelIndex &i : m_view->selectionModel()->selectedRows())
        out << m_model->item(m_proxy->mapToSource(i).row()).index;
    return out;
}

QStringList TabView::selectedNames() const {
    QStringList out;
    for (const QModelIndex &i : m_view->selectionModel()->selectedRows())
        out << m_model->item(m_proxy->mapToSource(i).row()).name;
    return out;
}

bool TabView::singleSelection(QString *name, bool *isDir) const {
    const QModelIndexList rows = m_view->selectionModel()->selectedRows();
    if (rows.size() != 1)
        return false;
    const FileItem &it = m_model->item(m_proxy->mapToSource(rows.first()).row());
    *name = it.name;
    *isDir = it.isDir;
    return true;
}

QStringList TabView::allNames() const {
    QStringList out;
    for (int r = 0; r < m_model->rowCount(); ++r)
        out << m_model->item(r).name;
    return out;
}

void TabView::navigateSelecting(const QString &encoded, const QString &name) {
    shellship_browser_navigate_selecting(m_id, encoded.toUtf8().constData(), name.toUtf8().constData());
}

void TabView::refresh() {
    m_keep = selectedNames();
    reload();
}

void TabView::setFoldersFirst(bool first) { m_proxy->setFoldersFirst(first); }

void TabView::selectAll() { m_view->selectAll(); }

QString TabView::encoded() const { return take(shellship_browser_encoded(m_id)); }
QString TabView::device() const { return take(shellship_browser_device(m_id)); }
QString TabView::display() const { return take(shellship_browser_display(m_id)); }
bool TabView::remote() const { return shellship_browser_remote(m_id); }

QString TabView::status() const {
    const int shown = m_proxy->rowCount();
    const int selected = m_view->selectionModel()->selectedRows().size();
    QString s = shown == 1 ? tr("1 item") : tr("%1 items").arg(shown);
    if (selected > 0)
        s += tr(", %1 selected").arg(selected);
    return s;
}

void TabView::navigate(const QString &encoded) { shellship_browser_navigate(m_id, encoded.toUtf8().constData()); }
void TabView::back() { shellship_browser_back(m_id); }
void TabView::forward() { shellship_browser_forward(m_id); }
void TabView::up() { shellship_browser_up(m_id); }
void TabView::reload() { shellship_browser_reload(m_id); }
void TabView::focusList() { m_view->setFocus(); }

void TabView::setShowHidden(bool show) {
    m_proxy->setShowHidden(show);
    emit changed();
}

// The active pane's path bar is tinted with the selection colour and its
// current folder in it; the other pane's is plain, its crumbs dimmed.
void TabView::setActive(bool active) {
    m_active = active;
    const QColor window = palette().color(QPalette::Window);
    const QColor highlight = palette().color(QPalette::Highlight);
    const QColor line = palette().color(QPalette::Mid);
    if (active) {
        const qreal t = 0.18;
        QColor tint;
        tint.setRgbF(window.redF() + (highlight.redF() - window.redF()) * t, window.greenF() + (highlight.greenF() - window.greenF()) * t,
                     window.blueF() + (highlight.blueF() - window.blueF()) * t);
        m_pathBar->setStyleSheet(QStringLiteral("#pathbar { background: %1; border-bottom: 2px solid %2; }").arg(tint.name(), highlight.name()));
    } else {
        m_pathBar->setStyleSheet(QStringLiteral("#pathbar { background: %1; border-bottom: 2px solid %2; }").arg(window.name(), line.name()));
    }
    rebuildPathBar();
}

void TabView::rebuildPathBar() {
    while (QLayoutItem *item = m_crumbs->takeAt(0)) {
        delete item->widget();
        delete item;
    }
    const quint32 n = shellship_browser_crumb_count(m_id);
    const QColor dim = palette().color(QPalette::Disabled, QPalette::WindowText);
    const QColor accent = palette().color(QPalette::Highlight);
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
        if (!m_active)
            bp.setColor(QPalette::ButtonText, dim);
        else if (last)
            bp.setColor(QPalette::ButtonText, accent);
        b->setPalette(bp);
        connect(b, &QToolButton::clicked, this, [this, enc, last] {
            emit activated();
            if (!last)
                navigate(enc);
        });
        m_crumbs->addWidget(b);
    }
}

// Server tabs show permissions and owner; local ones type. Widths are set
// once per kind.
void TabView::applyColumns() {
    const bool r = m_model->remote();
    if (m_columnsSet && r == m_columnsRemote)
        return;
    m_columnsSet = true;
    m_columnsRemote = r;
    m_view->setColumnHidden(FileModel::Kind, r);
    m_view->setColumnHidden(FileModel::Permissions, !r);
    m_view->setColumnHidden(FileModel::Owner, !r);
    QHeaderView *h = m_view->header();
    h->setSectionResizeMode(FileModel::Name, QHeaderView::Stretch);
    const int em = fontMetrics().averageCharWidth();
    h->resizeSection(FileModel::Size, em * 11);
    h->resizeSection(FileModel::Modified, em * 22);
    h->resizeSection(FileModel::Kind, em * 20);
    h->resizeSection(FileModel::Permissions, em * 13);
    h->resizeSection(FileModel::Owner, em * 10);
}

void TabView::onEvent(int kind, const QString &text) {
    switch (kind) {
    case SHELLSHIP_EVENT_MOVED:
        rebuildPathBar();
        emit changed();
        break;
    case SHELLSHIP_EVENT_LOADING:
        m_pages->setCurrentIndex(LoadingPage);
        break;
    case SHELLSHIP_EVENT_LOADED: {
        m_model->load(m_id, remote(), remote() ? QString() : display());
        applyColumns();
        m_pages->setCurrentIndex(ListPage);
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
        }
        emit changed();
        break;
    }
    case SHELLSHIP_EVENT_FAILED:
        m_message->setText(text);
        m_retry->setVisible(true);
        m_pages->setCurrentIndex(MessagePage);
        emit changed();
        break;
    }
}

void TabView::openIndex(const QModelIndex &index) {
    if (!index.isValid())
        return;
    const FileItem &it = m_model->item(m_proxy->mapToSource(index).row());
    const QString file = take(shellship_browser_open(m_id, it.index));
    if (!file.isEmpty())
        emit fileOpened(file);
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

bool TabView::eventFilter(QObject *watched, QEvent *event) {
    if (event->type() == QEvent::FocusIn || event->type() == QEvent::MouseButtonPress)
        emit activated();
    if (watched == m_view && event->type() == QEvent::KeyPress) {
        auto *k = static_cast<QKeyEvent *>(event);
        if (k->key() == Qt::Key_Backspace) {
            up();
            return true;
        }
    }
    if (watched == m_view->viewport()) {
        if (event->type() == QEvent::DragEnter || event->type() == QEvent::DragMove) {
            auto *d = static_cast<QDragMoveEvent *>(event);
            // Not onto the pane it came from.
            if (d->source() != m_view && !dropPayload(d->mimeData()).isEmpty()) {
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
            if (d->source() == m_view || payload.isEmpty())
                return true;
            d->acceptProposedAction();
            emit activated();
            emit dropped(payload, d->modifiers() & Qt::ShiftModifier);
            return true;
        }
    }
    return QWidget::eventFilter(watched, event);
}
