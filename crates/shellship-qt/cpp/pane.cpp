#include "pane.h"

#include <QApplication>
#include <QBoxLayout>
#include <QDrag>
#include <QFile>
#include <QHeaderView>
#include <QLabel>
#include <QLineEdit>
#include <QListView>
#include <QMimeData>
#include <QMouseEvent>
#include <QPainter>
#include <QPushButton>
#include <QRubberBand>
#include <QScrollBar>
#include <QSplitter>
#include <QStackedWidget>
#include <QTabBar>
#include <QToolButton>
#include <QTreeView>
#include <QUrl>

#include "layout.h"
#include "look.h"
#include "rows.h"
#include "style.h"
#include "texts.h"
#include "window.h"

namespace {

enum Page { ListPage, LoadingPage, MessagePage };

// Says when its tabs have other places.
class Tabs : public QTabBar {
public:
    Tabs(QWidget *parent, std::function<void()> moved) : QTabBar(parent), m_moved(std::move(moved)) {}

protected:
    void tabLayoutChange() override { m_moved(); }

private:
    std::function<void()> m_moved;
};

// The filter: the keys that leave it are the list's.
class Filter : public QLineEdit {
public:
    Filter(int side, QWidget *parent) : QLineEdit(parent), m_side(side) {}

protected:
    void keyPressEvent(QKeyEvent *e) override {
        const bool keep = e->key() == Qt::Key_Down || e->key() == Qt::Key_Return || e->key() == Qt::Key_Enter;
        if (!keep && e->key() != Qt::Key_Escape)
            return QLineEdit::keyPressEvent(e);
        bridge::user_filter_close(m_side, keep);
        MainWindow::the()->focusList();
    }

private:
    const int m_side;
};

// The sign of a tab that is pinned.
QPixmap pin(const QColor &colour, qreal ratio) {
    QPixmap pm(QSize(14, 14) * ratio);
    pm.setDevicePixelRatio(ratio);
    pm.fill(Qt::transparent);
    QPainter p(&pm);
    p.setRenderHint(QPainter::Antialiasing);
    p.scale(14 / 16.0, 14 / 16.0);
    const QColor c = colour.isValid() ? colour : QColor(0x8a, 0x8a, 0x8a);
    for (const QRectF &r : {QRectF(4, 1.5, 8, 2), QRectF(5.5, 3.5, 5, 4.5), QRectF(3, 8, 10, 2), QRectF(7.4, 10, 1.2, 5)})
        p.fillRect(r, c);
    return pm;
}

QStringList files(const QMimeData *data) {
    QStringList all;
    for (const QUrl &u : data->urls())
        if (u.isLocalFile())
            all << u.toLocalFile();
    return all;
}

const QString TabMime = QStringLiteral("application/x-shellship-tab"), ItemsMime = QStringLiteral("application/x-shellship-items");

// What is on its way: a tab of a pane, or its files, taken at a place of their list.
struct {
    const Pane *from;
    int tab;
    QPoint at;
} dragged{nullptr, -1, {}};

} // namespace

Pane::Pane(int side, QWidget *parent) : QWidget(parent), m_side(side) {
    setAcceptDrops(true);
    auto *layout = new QVBoxLayout(this);
    layout->setContentsMargins(0, 0, 0, 0);
    layout->setSpacing(0);
    makeTabs();
    makePath();
    makeViews();
    m_status = new QLabel(this);
    m_status->setContentsMargins(ui::unit(), ui::unit() / 3, ui::unit(), ui::unit() / 3);
    m_status->setForegroundRole(QPalette::PlaceholderText);
    m_status->installEventFilter(this);
    layout->addWidget(m_status);
    m_drop = new QRubberBand(QRubberBand::Rectangle, this);
}

// ---- the tabs -----------------------------------------------------------------------------

void Pane::makeTabs() {
    auto *row = new QWidget(this);
    auto *in = new QHBoxLayout(row);
    in->setSpacing(ui::unit() / 3);
    m_tabs = new Tabs(row, [this] { placeAdd(); });
    m_tabs->setDocumentMode(true);
    m_tabs->setTabsClosable(true);
    m_tabs->setMovable(true);
    m_tabs->setElideMode(Qt::ElideMiddle);
    m_tabs->setUsesScrollButtons(true);
    m_tabs->setProperty("used", false);
    m_tabs->installEventFilter(this);
    in->addWidget(m_tabs, 1);
    m_add = new QToolButton(row);
    m_add->setObjectName(QStringLiteral("new-tab"));
    m_add->setIcon(QIcon::fromTheme(QStringLiteral("list-add")));
    m_add->setToolTip(word::NEW_TAB);
    m_add->setAutoRaise(true);
    connect(m_add, &QToolButton::pressed, this, [this] {
        MainWindow::the()->press(m_add, [this](bridge::At at) { bridge::user_tab_add(m_side, at); });
    });
    layout()->addWidget(row);
    row->installEventFilter(this);

    connect(m_tabs, &QTabBar::currentChanged, this, [this](int i) {
        if (!m_setting && i >= 0)
            bridge::user_tab(m_side, i);
    });
    connect(m_tabs, &QTabBar::tabCloseRequested, this, [this](int i) { bridge::user_tab_close(m_side, i); });
    connect(m_tabs, &QTabBar::tabMoved, this, [this](int from, int to) {
        if (!m_setting)
            bridge::user_tab_moved(m_side, from, to);
    });
    connect(m_tabs, &QTabBar::tabBarDoubleClicked, this, [this](int i) {
        if (i < 0)
            bridge::user_tab_add(m_side, MainWindow::at(m_tabs, m_tabs->mapFromGlobal(QCursor::pos())));
    });
    m_tabs->setContextMenuPolicy(Qt::CustomContextMenu);
    connect(m_tabs, &QWidget::customContextMenuRequested, this, [this](const QPoint &pos) {
        if (const int i = m_tabs->tabAt(pos); i >= 0)
            bridge::user_tab_menu(m_side, i, MainWindow::at(m_tabs, pos));
    });
}

QWidget *Pane::closeButton(int tab) const {
    return m_tabs->tabButton(tab, QTabBar::ButtonPosition(m_tabs->style()->styleHint(QStyle::SH_TabBar_CloseButtonPosition, nullptr, m_tabs)));
}

QRect Pane::tabShape(int tab) const { return ShellShipStyle::tabShape(m_tabs, tab); }

void Pane::showTabs(const bridge::List<bridge::Tab> &tabs) {
    const bool before = std::exchange(m_setting, true);
    const int count = int(tabs.size);
    while (m_tabs->count() > count) {
        const int last = m_tabs->count() - 1;
        delete m_tabs->tabData(last).value<QObject *>();
        m_tabs->removeTab(last);
    }
    while (m_tabs->count() < count)
        // The style reads the colour of a tab from it.
        m_tabs->setTabData(m_tabs->addTab(QString()), QVariant::fromValue(new QObject(m_tabs)));
    const auto close = QTabBar::ButtonPosition(m_tabs->style()->styleHint(QStyle::SH_TabBar_CloseButtonPosition, nullptr, m_tabs));
    // The pin is on the side without the button that closes the tab.
    const auto other = close == QTabBar::LeftSide ? QTabBar::RightSide : QTabBar::LeftSide;
    for (int i = 0; i < count; ++i) {
        const bridge::Tab &t = tabs[i];
        const QString title = QString(t.title).replace(QLatin1Char('&'), QLatin1String("&&"));
        if (m_tabs->tabText(i) != title)
            m_tabs->setTabText(i, title);
        m_tabs->setTabToolTip(i, t.tip);
        QObject *data = m_tabs->tabData(i).value<QObject *>();
        const QColor colour = look::colour(t.colour);
        const QString drawn = t.icon + (t.pinned ? QStringLiteral("|") : QString()) + colour.name();
        if (data->property("drawn").toString() != drawn) {
            data->setProperty("drawn", drawn);
            data->setProperty("colour", colour);
            m_tabs->setTabIcon(i, look::named(t.icon, colour));
            QWidget *old = m_tabs->tabButton(i, other);
            QLabel *sign = nullptr;
            if (t.pinned) {
                sign = new QLabel(m_tabs);
                sign->setPixmap(pin(colour, devicePixelRatioF()));
            }
            if (old || sign)
                m_tabs->setTabButton(i, other, sign);
            delete old;
        }
        // The only one can't be closed, nor one that is pinned.
        if (QWidget *button = closeButton(i))
            button->setVisible(count > 1 && !t.pinned);
        if (t.on)
            m_tabs->setCurrentIndex(i);
    }
    m_setting = before;
}

void Pane::placeAdd() {
    if (!m_add)
        return;
    QWidget *row = m_add->parentWidget();
    const int gap = ui::unit() / 3, last = m_tabs->count() - 1;
    const QSize size = m_add->sizeHint();
    // Its place at the end of the row is kept free of tabs.
    const QMargins room(gap, gap, 2 * gap + size.width(), 0);
    if (row->layout()->contentsMargins() != room)
        row->layout()->setContentsMargins(room);
    row->setMinimumHeight(size.height() + gap);
    const int tabs = last < 0 ? -1 : m_tabs->x() + m_tabs->tabRect(last).right() + 1;
    m_add->setGeometry(bridge::new_tab_place(tabs, gap, row->width() - gap, size.width(), gap), m_tabs->y() + (m_tabs->height() - size.height()) / 2, size.width(), size.height());
    m_add->raise();
}

bool Pane::tabsEvent(QEvent *event) {
    const auto type = event->type();
    if (type != QEvent::MouseButtonPress && type != QEvent::MouseMove && type != QEvent::MouseButtonRelease)
        return false;
    auto *e = static_cast<QMouseEvent *>(event);
    const QPoint pos = e->position().toPoint();
    if (type == QEvent::MouseButtonPress) {
        m_tab = e->button() == Qt::LeftButton ? m_tabs->tabAt(pos) : -1;
    } else if (type == QEvent::MouseMove && m_tab >= 0) {
        // Along the bar it only changes its place there.
        const int far = 2 * QApplication::startDragDistance();
        if (m_tabs->rect().adjusted(-far, -far, far, far).contains(pos))
            return false;
        // The bar lets go of it first.
        QMouseEvent up(QEvent::MouseButtonRelease, e->position(), e->globalPosition(), Qt::LeftButton, Qt::NoButton, e->modifiers());
        QApplication::sendEvent(m_tabs, &up);
        dragTab(m_tabs->currentIndex());
        return true;
    } else if (type == QEvent::MouseButtonRelease) {
        m_tab = -1;
    }
    return false;
}

void Pane::dragTab(int tab) {
    auto *data = new QMimeData;
    data->setData(TabMime, "tab");
    // Drawn here: the tab in the bar may still be on its way back.
    const QString text = fontMetrics().elidedText(m_tabs->tabText(tab), Qt::ElideMiddle, ui::chars(30));
    const int gap = ui::unit(), size = style()->pixelMetric(QStyle::PM_SmallIconSize);
    const QSize all(3 * gap + size + fontMetrics().horizontalAdvance(text), size + 2 * gap);
    QPixmap picture(all * devicePixelRatioF());
    picture.setDevicePixelRatio(devicePixelRatioF());
    picture.fill(palette().color(QPalette::Window));
    QPainter p(&picture);
    p.setPen(palette().color(QPalette::Mid));
    p.drawRect(QRect(QPoint(), all).adjusted(0, 0, -1, -1));
    m_tabs->tabIcon(tab).paint(&p, gap, gap, size, size);
    p.setPen(palette().color(QPalette::WindowText));
    p.drawText(QRect(2 * gap + size, 0, all.width(), all.height()), Qt::AlignVCenter, text);
    p.end();
    auto *drag = new QDrag(this);
    drag->setMimeData(data);
    drag->setPixmap(picture);
    drag->setHotSpot(QPoint(all.width() / 2, all.height() / 2));
    dragged = {this, tab, {}};
    drag->exec(Qt::MoveAction);
    dragged = {nullptr, -1, {}};
}

// Tabs that were added while the pane was hidden have places for a bar without a width. A change of the style makes the
// bar arrange them again.
void Pane::showEvent(QShowEvent *event) {
    QWidget::showEvent(event);
    QMetaObject::invokeMethod(this, [this] {
        QEvent changed(QEvent::StyleChange);
        QCoreApplication::sendEvent(m_tabs, &changed);
        placeAdd();
    }, Qt::QueuedConnection);
}

// ---- the path and the filter --------------------------------------------------------------

void Pane::makePath() {
    // One button for each folder, as Dolphin has them.
    m_path = new QWidget(this);
    m_path->setObjectName(QStringLiteral("pathbar"));
    m_path->setAttribute(Qt::WA_StyledBackground);
    auto *in = new QHBoxLayout(m_path);
    in->setContentsMargins(ui::unit(), ui::unit() / 3, ui::unit(), ui::unit() / 3);
    in->setSpacing(0);
    auto *holder = new QWidget(m_path);
    m_crumbs = new QHBoxLayout(holder);
    m_crumbs->setContentsMargins(0, 0, 0, 0);
    m_crumbs->setSpacing(0);
    in->addWidget(holder);
    in->addStretch(1);
    layout()->addWidget(m_path);

    m_filterBar = new QWidget(this);
    auto *row = new QHBoxLayout(m_filterBar);
    row->setContentsMargins(ui::unit(), ui::unit() / 3, ui::unit(), ui::unit() / 3);
    m_filter = new Filter(m_side, m_filterBar);
    m_filter->setPlaceholderText(word::FILTER_HINT);
    m_filter->addAction(look::button(QStringLiteral("filter")), QLineEdit::LeadingPosition);
    m_filter->installEventFilter(this);
    connect(m_filter, &QLineEdit::textEdited, this, [this](const QString &text) { bridge::user_filter(m_side, text.toUtf8()); });
    row->addWidget(m_filter);
    auto *close = new QToolButton(m_filterBar);
    close->setIcon(QIcon::fromTheme(QStringLiteral("dialog-close")));
    close->setToolTip(word::SHOW_EVERYTHING);
    close->setAutoRaise(true);
    connect(close, &QToolButton::clicked, this, [this] {
        bridge::user_filter_close(m_side, false);
        focusList();
    });
    row->addWidget(close);
    m_filterBar->hide();
    layout()->addWidget(m_filterBar);
    drawPath();
}

void Pane::drawPath() {
    const QColor window = look::colour(&look::Colours::bar, palette().color(QPalette::Window));
    m_path->setStyleSheet(QStringLiteral("#pathbar { background: %1; border-bottom: 1px solid %2; }").arg(window.name(), palette().color(QPalette::Mid).name()));
}

void Pane::showCrumbs(const bridge::List<bridge::Crumb> &crumbs) {
    QStringList now;
    for (const bridge::Crumb &c : crumbs)
        now << c.text << c.tip;
    if (now == m_shownCrumbs)
        return;
    m_shownCrumbs = now;
    while (QLayoutItem *item = m_crumbs->takeAt(0)) {
        // One of them may have been clicked.
        item->widget()->hide();
        item->widget()->deleteLater();
        delete item;
    }
    int n = 0;
    for (const bridge::Crumb &c : crumbs) {
        if (n > 1) {
            auto *sign = new QLabel(QStringLiteral("›"));
            sign->setEnabled(false);
            m_crumbs->addWidget(sign);
        }
        auto *b = new QToolButton();
        b->setText(c.text);
        b->setAutoRaise(true);
        b->setToolTip(c.tip);
        if (c.last) {
            QFont f = b->font();
            f.setBold(true);
            b->setFont(f);
        } else {
            QPalette pale = b->palette();
            pale.setColor(QPalette::ButtonText, palette().color(QPalette::Disabled, QPalette::WindowText));
            b->setPalette(pale);
        }
        connect(b, &QToolButton::clicked, this, [this, n] { bridge::user_crumb(m_side, n); });
        // “/” alone would be a narrow one.
        b->setMinimumWidth(b->sizeHint().height());
        m_crumbs->addWidget(b);
        ++n;
    }
}

// ---- the files ----------------------------------------------------------------------------

void Pane::setUp(QAbstractItemView *view, RowsModel *model) {
    view->setModel(model);
    view->setItemDelegate(m_delegate);
    RowDelegate::selects(view);
    view->setEditTriggers(QAbstractItemView::NoEditTriggers);
    view->setFrameShape(QFrame::NoFrame);
    view->installEventFilter(this);
    view->viewport()->installEventFilter(this);
}

QListView *Pane::beside(bool after, QWidget *parent) {
    auto *view = new QListView(parent);
    auto *model = new RowsModel(RowsModel::Of::Files, view);
    (after ? m_after : m_before) = model;
    view->setModel(model);
    view->setItemDelegate(m_delegate);
    RowDelegate::selects(view);
    view->setEditTriggers(QAbstractItemView::NoEditTriggers);
    view->setFrameShape(QFrame::NoFrame);
    connect(view, &QAbstractItemView::clicked, this, [this, after](const QModelIndex &i) { bridge::user_side_row(m_side, after, i.row(), false); });
    connect(view, &QAbstractItemView::doubleClicked, this, [this, after](const QModelIndex &i) { bridge::user_side_row(m_side, after, i.row(), true); });
    return view;
}

void Pane::makeViews() {
    m_pages = new QStackedWidget(this);
    m_views = new QStackedWidget(m_pages);
    m_delegate = new RowDelegate(this);
    m_rows = new RowsModel(RowsModel::Of::Files, this);

    m_list = new QTreeView(m_views);
    m_list->setRootIsDecorated(false);
    m_list->setItemsExpandable(false);
    m_list->setUniformRowHeights(true);
    m_list->setAllColumnsShowFocus(true);
    setUp(m_list, m_rows);
    QHeaderView *h = m_list->header();
    h->setStretchLastSection(false);
    h->setSectionsMovable(true);
    h->setSectionsClickable(true);
    h->setSortIndicatorShown(true);
    h->setContextMenuPolicy(Qt::CustomContextMenu);
    connect(h, &QWidget::customContextMenuRequested, this, [this, h](const QPoint &pos) {
        bridge::user_head_menu(m_side, m_rows->columnId(h->logicalIndexAt(pos)).toUtf8(), MainWindow::at(h, pos));
    });
    connect(h, &QHeaderView::sectionClicked, this, [this](int column) { bridge::user_head(m_side, m_rows->columnId(column).toUtf8()); });
    connect(h, &QHeaderView::sectionMoved, this, [this, h](int column, int from, int to) {
        if (m_setting)
            return;
        // The order comes back as that of the model.
        const float x = h->sectionPosition(column) + (to > from ? h->sectionSize(column) - 1 : 0);
        m_setting = true;
        h->moveSection(to, from);
        m_setting = false;
        bridge::user_head_moved(m_side, m_rows->columnId(column).toUtf8(), x);
    });
    h->viewport()->setMouseTracking(true);
    h->viewport()->installEventFilter(this);
    m_views->addWidget(m_list);

    m_icons = new QListView(m_views);
    setUp(m_icons, m_rows);
    m_icons->setItemDelegate(new RowDelegate(m_icons));
    m_icons->setViewMode(QListView::IconMode);
    m_icons->setResizeMode(QListView::Adjust);
    m_icons->setMovement(QListView::Static);
    m_icons->setIconSize(QSize(48, 48));
    m_icons->setGridSize(QSize(ui::chars(15), 48 + 2 * fontMetrics().lineSpacing() + ui::unit()));
    m_icons->setWordWrap(true);
    m_views->addWidget(m_icons);

    // The folder above this one, this one, and the one that is selected.
    auto *columns = new QSplitter(Qt::Horizontal, m_views);
    beside(false, columns);
    m_middle = new QListView(columns);
    setUp(m_middle, m_rows);
    beside(true, columns);
    columns->setSizes({1, 1, 1});
    m_views->addWidget(columns);
    m_pages->addWidget(m_views);

    // Over the list, which still takes drops and its menu.
    m_empty = ui::empty(QString(), m_views);
    m_empty->setAttribute(Qt::WA_TransparentForMouseEvents);
    m_views->installEventFilter(this);

    m_pages->addWidget(ui::empty(word::LOADING, m_pages));

    auto *page = new QWidget(m_pages);
    auto *in = new QVBoxLayout(page);
    in->addStretch(1);
    m_message = new QLabel(page);
    m_message->setWordWrap(true);
    m_message->setAlignment(Qt::AlignCenter);
    m_message->setTextInteractionFlags(Qt::TextSelectableByMouse);
    in->addWidget(m_message);
    auto *again = new QPushButton(look::button(QStringLiteral("reload")), word::TRY_AGAIN, page);
    connect(again, &QPushButton::clicked, this, [this] { bridge::user_retry(m_side); });
    in->addWidget(again, 0, Qt::AlignHCenter);
    in->addStretch(1);
    m_pages->addWidget(page);
    static_cast<QVBoxLayout *>(layout())->addWidget(m_pages, 1);
}

QAbstractItemView *Pane::view() const {
    if (m_views->currentWidget() == m_list)
        return m_list;
    return m_views->currentWidget() == m_icons ? m_icons : m_middle;
}

void Pane::focusList() { view()->setFocus(); }

int Pane::headHeight() const { return m_list->header()->height(); }

// Its titles and their font make its height; it keeps the one it had when they change.
void Pane::fitHead() {
    QHeaderView *h = m_list->header();
    h->headerDataChanged(Qt::Horizontal, 0, 0);
    emit h->geometriesChanged();
}

void Pane::showColumns(const bridge::Pane &p) {
    m_setting = true;
    QHeaderView *h = m_list->header();
    if (m_rows->setColumns(p.columns))
        fitHead();
    for (int i = 0; i < int(p.columns.size); ++i) {
        const bridge::Column &c = p.columns[i];
        const int width = qRound(c.width);
        h->setSectionResizeMode(i, width ? QHeaderView::Fixed : QHeaderView::Stretch);
        if (width && h->sectionSize(i) != width)
            h->resizeSection(i, width);
        if (c.sort != bridge::Sort::None)
            h->setSortIndicator(i, c.sort == bridge::Sort::Down ? Qt::DescendingOrder : Qt::AscendingOrder);
    }
    m_setting = false;
}

void Pane::show(const bridge::Pane &p, const bridge::Spot &s) {
    showTabs(p.tabs);
    if (m_tabs->property("used").toBool() != p.active) {
        m_tabs->setProperty("used", p.active);
        m_tabs->update();
    }
    showCrumbs(p.crumbs);

    if (m_filter->text() != QString(p.filter))
        m_filter->setText(p.filter);
    if (m_filterBar->isHidden() == p.filtering) {
        m_filterBar->setVisible(p.filtering);
        if (p.filtering)
            m_filter->setFocus();
    }

    QWidget *before = m_views->currentWidget();
    const bool keys = before->isAncestorOf(QApplication::focusWidget());
    switch (p.mode) {
    case bridge::ViewMode::List:
        m_views->setCurrentWidget(m_list);
        break;
    case bridge::ViewMode::Icons:
        m_views->setCurrentWidget(m_icons);
        break;
    case bridge::ViewMode::Columns:
        m_views->setCurrentWidget(m_middle->parentWidget());
        m_before->setFiles(p.before.size ? p.before[p.before.size - 1] : bridge::List<bridge::Entry>{});
        m_after->setFiles(p.after);
        break;
    }
    if (keys && before != m_views->currentWidget())
        focusList();

    m_rowHeight = p.row_height;
    const QSize icon(qRound(p.icon_size), qRound(p.icon_size));
    m_list->setAlternatingRowColors(p.zebra);
    for (QAbstractItemView *v : findChildren<QAbstractItemView *>())
        if (v != m_icons && v->iconSize() != icon)
            v->setIconSize(icon);
    showColumns(p);
    QScrollBar *bar = view()->verticalScrollBar();
    if (p.rows != m_rows->list()) {
        m_places.insert(m_rows->list(), bar->value());
        m_rows->setList(p.rows);
        m_list->doItemsLayout();
        bar->setValue(m_places.value(p.rows));
    }

    switch (p.state) {
    case bridge::PaneState::List:
        m_pages->setCurrentIndex(ListPage);
        break;
    case bridge::PaneState::Loading:
        m_pages->setCurrentIndex(LoadingPage);
        break;
    case bridge::PaneState::Message:
        m_pages->setCurrentIndex(MessagePage);
        break;
    }
    m_message->setText(p.message);
    m_empty->setText(p.empty);
    m_empty->setVisible(!p.empty.empty());
    m_empty->raise();

    m_status->setVisible(p.status_bar);
    m_status->setText(s.status);
    m_current = s.scroll_row;
    if (std::exchange(m_topTick, s.top_tick) != s.top_tick)
        bar->setValue(0);
    if (std::exchange(m_scrollTick, s.scroll_tick) != s.scroll_tick)
        view()->scrollTo(m_rows->index(m_current, 0));
    tellSize();
}

void Pane::redraw(const bridge::Theme &t) {
    m_tabs->setExpanding(t.wide_tabs);
    // The line below the tabs belongs to those of the desktop.
    m_tabs->setDrawBase(!t.window);
    // The size of the close buttons goes with the theme.
    for (int i = 0; i < m_tabs->count(); ++i)
        if (QWidget *close = closeButton(i))
            close->resize(close->sizeHint());
    // And so does their place, which the bar only calculates when it lays out its tabs.
    QEvent changed(QEvent::StyleChange);
    QCoreApplication::sendEvent(m_tabs, &changed);
    placeAdd();
    QFont f = QApplication::font("QAbstractItemView");
    if (f.pointSizeF() > 0)
        f.setPointSizeF(f.pointSizeF() * t.list_text);
    else
        f.setPixelSize(qMax(1, int(f.pixelSize() * t.list_text)));
    for (QAbstractItemView *v : findChildren<QAbstractItemView *>())
        if (v != m_icons && v->font() != f)
            v->setFont(f);
    fitHead();
    m_shownCrumbs.clear();
    drawPath();
}

// The keys that go by pages count with the height of a row that shellship-ui has; those of the desktop's style differ.
void Pane::tellSize() {
    const int row = m_list->sizeHintForRow(0), head = headHeight();
    const float scale = row > 0 && m_rowHeight > 0 ? m_rowHeight / row : 1;
    bridge::user_pane_size(m_side, m_list->width(), head + (view()->height() - head) * scale);
}

// ---- the header ---------------------------------------------------------------------------

float Pane::textWidth(const QString &text, bridge::ListText of) const {
    const QStyle *s = m_list->style();
    if (of == bridge::ListText::Title)
        return m_list->header()->fontMetrics().horizontalAdvance(text) + 2 * s->pixelMetric(QStyle::PM_HeaderMargin, nullptr, m_list->header()) + s->pixelMetric(QStyle::PM_HeaderMarkSize, nullptr, m_list->header());
    QFont f = m_list->font();
    if (of == bridge::ListText::Mono) {
        // As RowsModel has it.
        f = QFont(QStringLiteral("monospace"));
        f.setStyleHint(QFont::Monospace);
        f.resolve(m_list->font());
    }
    return QFontMetrics(f).horizontalAdvance(text);
}

int Pane::besideText(bool picture) const {
    QStyleOptionViewItem o;
    o.initFrom(m_list);
    o.font = m_list->font();
    o.fontMetrics = QFontMetrics(o.font);
    o.features = QStyleOptionViewItem::HasDisplay;
    if (picture) {
        o.features |= QStyleOptionViewItem::HasDecoration;
        o.decorationSize = m_list->iconSize();
    }
    o.text = QStringLiteral("x");
    return m_list->style()->sizeFromContents(QStyle::CT_ItemViewItem, &o, QSize(), m_list).width() - o.fontMetrics.horizontalAdvance(o.text) + 2;
}

int Pane::edgeAt(int x) const {
    const QHeaderView *h = m_list->header();
    const int reach = qMax(4, h->style()->pixelMetric(QStyle::PM_HeaderGripMargin, nullptr, h));
    for (int i = 1; i < h->count(); ++i)
        if (qAbs(h->sectionViewportPosition(i) - x) <= reach)
            return i;
    return 0;
}

// Qt would move the other edge of a column, because the names take the rest.
bool Pane::headerEvent(QEvent *event) {
    QHeaderView *h = m_list->header();
    const auto type = event->type();
    if (type == QEvent::Leave && !m_edge)
        h->viewport()->unsetCursor();
    if (type != QEvent::MouseButtonPress && type != QEvent::MouseMove && type != QEvent::MouseButtonRelease && type != QEvent::MouseButtonDblClick)
        return false;
    auto *e = static_cast<QMouseEvent *>(event);
    const int x = e->position().toPoint().x();
    if (m_edge && (type == QEvent::MouseMove || type == QEvent::MouseButtonRelease)) {
        const bool end = type == QEvent::MouseButtonRelease;
        bridge::user_head_width(m_side, m_edge, end ? 0 : x + m_grip - h->sectionViewportPosition(m_edge), end);
        if (end)
            m_edge = 0;
        return true;
    }
    const int edge = e->buttons() == Qt::NoButton || e->button() == Qt::LeftButton ? edgeAt(x) : 0;
    if (!edge) {
        if (type == QEvent::MouseMove && h->viewport()->cursor().shape() == Qt::SplitHCursor)
            h->viewport()->unsetCursor();
        return false;
    }
    if (type == QEvent::MouseMove) {
        h->viewport()->setCursor(Qt::SplitHCursor);
    } else if (type == QEvent::MouseButtonDblClick) {
        bridge::user_head_fit(m_side, edge);
    } else if (type == QEvent::MouseButtonPress) {
        m_edge = edge;
        m_grip = h->sectionViewportPosition(edge) - x;
    }
    return true;
}

// ---- the pointer --------------------------------------------------------------------------

bool Pane::sideButton(QMouseEvent *event) {
    if (event->button() == Qt::BackButton)
        bridge::user_back(m_side);
    else if (event->button() == Qt::ForwardButton)
        bridge::user_forward(m_side);
    else
        return false;
    return true;
}

// From the keyboard the menu is for the selection, wherever the pointer or the middle of the list is.
void Pane::menuAt(QAbstractItemView *view) {
    const QRect all = view->viewport()->rect(), row = view->visualRect(m_rows->index(m_current, 0));
    const QPoint at(qBound(all.left(), row.left() + 40, all.right()), qBound(all.top(), row.bottom(), all.bottom()));
    bridge::user_menu(m_side, m_current < m_rows->rowCount() ? m_current : -1, MainWindow::at(view->viewport(), at));
}

bool Pane::listEvent(QAbstractItemView *view, QEvent *event) {
    QWidget *port = view->viewport();
    const auto held = QApplication::keyboardModifiers();
    const bool ctrl = held & Qt::ControlModifier, shift = held & Qt::ShiftModifier;
    switch (event->type()) {
    case QEvent::MouseButtonDblClick: {
        auto *e = static_cast<QMouseEvent *>(event);
        const int row = view->indexAt(e->position().toPoint()).row();
        if (e->button() == Qt::LeftButton && row >= 0 && !view->style()->styleHint(QStyle::SH_ItemView_ActivateItemOnSingleClick, nullptr, view))
            bridge::user_open(m_side, row);
        if (row >= 0)
            return true;
        [[fallthrough]];
    }
    case QEvent::MouseButtonPress: {
        auto *e = static_cast<QMouseEvent *>(event);
        view->setFocus(Qt::MouseFocusReason);
        const QPoint pos = e->position().toPoint();
        if (!sideButton(e) && e->button() == Qt::LeftButton) {
            m_press = Press{pos, view->indexAt(pos).row(), nullptr, {}};
            if (view == m_icons && m_press->row < 0) {
                m_press->band.reset(new QRubberBand(QRubberBand::Rectangle, port));
                for (int n = 0; ctrl && n < m_rows->rowCount(); ++n)
                    if (m_rows->row(n).selected)
                        m_press->kept << n;
            }
            bridge::user_press(m_side, m_press->row, ctrl, shift);
        }
        return true;
    }
    case QEvent::MouseMove: {
        if (!m_press)
            return false;
        const QPoint pos = static_cast<QMouseEvent *>(event)->position().toPoint();
        if (m_press->band) {
            const QRect band = QRect(m_press->from, pos).normalized();
            m_press->band->setGeometry(band);
            m_press->band->show();
            QList<uintptr_t> rows;
            for (int n = 0; n < m_rows->rowCount(); ++n)
                if (view->visualRect(m_rows->index(n, 0)).intersects(band) != m_press->kept.contains(n))
                    rows << n;
            bridge::user_choose(m_side, {rows.constData(), uintptr_t(rows.size())});
        } else if (m_press->row < 0) {
            // From below the files up: all from the last one to the one here.
            if (const int row = view->indexAt(pos).row(); row >= 0) {
                bridge::user_press(m_side, m_rows->rowCount() - 1, false, false);
                bridge::user_press(m_side, row, false, true);
            }
        } else if ((pos - m_press->from).manhattanLength() >= QApplication::startDragDistance()) {
            const Press p = *std::exchange(m_press, std::nullopt);
            dragged = {this, -1, p.from};
            bridge::user_lift(m_side, p.row);
            dragged = {nullptr, -1, {}};
        }
        return true;
    }
    case QEvent::MouseButtonRelease: {
        auto *e = static_cast<QMouseEvent *>(event);
        if (e->button() != Qt::LeftButton || !m_press)
            return true;
        const Press p = *std::exchange(m_press, std::nullopt);
        const QPoint pos = e->position().toPoint();
        if (p.row >= 0 && view->indexAt(pos).row() == p.row) {
            bridge::user_release(m_side, p.row, ctrl, shift);
            // As the desktop has it: a click opens.
            if (!ctrl && !shift && !m_rows->row(p.row).header && view->style()->styleHint(QStyle::SH_ItemView_ActivateItemOnSingleClick, nullptr, view))
                bridge::user_open(m_side, p.row);
        }
        return true;
    }
    case QEvent::ContextMenu: {
        auto *e = static_cast<QContextMenuEvent *>(event);
        if (e->reason() == QContextMenuEvent::Keyboard)
            menuAt(view);
        else
            bridge::user_menu(m_side, view->indexAt(e->pos()).row(), MainWindow::at(port, e->pos()));
        return true;
    }
    default:
        return false;
    }
}

bool Pane::eventFilter(QObject *watched, QEvent *event) {
    const auto type = event->type();
    if (watched == m_list->header()->viewport())
        return headerEvent(event);
    if (watched == m_views) {
        if (type == QEvent::Resize) {
            m_empty->setGeometry(m_views->rect());
            QMetaObject::invokeMethod(this, &Pane::tellSize, Qt::QueuedConnection);
        }
        return false;
    }
    if (type == QEvent::FocusIn)
        bridge::user_focused(m_side);
    if (auto *v = qobject_cast<QAbstractItemView *>(watched)) {
        if (type == QEvent::KeyPress) {
            auto *k = static_cast<QKeyEvent *>(event);
            if (k->key() == Qt::Key_F10 && k->modifiers() == Qt::ShiftModifier)
                menuAt(v);
            // The key for the menu gives an event of its own.
            else if (k->key() != Qt::Key_Menu)
                MainWindow::key(k);
            return true;
        }
        return type == QEvent::ContextMenu && listEvent(v, event);
    }
    if (auto *v = qobject_cast<QAbstractItemView *>(watched->parent()))
        return listEvent(v, event);

    // The tabs, what is beside them and the text below: a click there makes this the pane that is used, and the files get
    // the keys.
    if (watched == m_tabs || watched == m_tabs->parent()) {
        // The row and the tabs get their places one after the other: "+" comes last.
        if (type == QEvent::Resize || type == QEvent::LayoutRequest || type == QEvent::Show || type == QEvent::StyleChange || type == QEvent::FontChange)
            QMetaObject::invokeMethod(this, &Pane::placeAdd, Qt::QueuedConnection);
    }
    if (watched == m_filter)
        return false;
    if (type == QEvent::MouseButtonPress)
        bridge::user_touch(m_side);
    else if (type == QEvent::MouseButtonRelease)
        focusList();
    return watched == m_tabs && tabsEvent(event);
}

void Pane::changeEvent(QEvent *event) {
    QWidget::changeEvent(event);
    if (event->type() == QEvent::PaletteChange)
        drawPath();
}

void Pane::mousePressEvent(QMouseEvent *event) {
    bridge::user_touch(m_side);
    if (!sideButton(event))
        QWidget::mousePressEvent(event);
}

// ---- dragged to the other pane, and from and to other programs ----------------------------

QPixmap Pane::pictureOfSelection(QPoint *corner) const {
    QAbstractItemView *v = view();
    QWidget *port = v->viewport();
    QList<QRect> parts;
    QRect all;
    for (int n = qMax(0, v->indexAt(QPoint(1, 1)).row()); n < m_rows->rowCount(); ++n) {
        const QModelIndex i = m_rows->index(n, 0);
        QRect r = v->visualRect(i);
        if (r.top() > port->height())
            break;
        if (v == m_list)
            r = QRect(0, r.y(), port->width(), r.height());
        r &= port->rect();
        if (!r.isEmpty() && m_rows->row(n).selected) {
            parts << r;
            all |= r;
        }
    }
    QPixmap picture(all.size() * devicePixelRatioF());
    picture.setDevicePixelRatio(devicePixelRatioF());
    picture.fill(Qt::transparent);
    QPainter p(&picture);
    for (const QRect &r : std::as_const(parts))
        p.drawPixmap(r.topLeft() - all.topLeft(), port->grab(r));
    *corner = all.topLeft();
    return picture;
}

void Pane::drag(bridge::List<bridge::Text> files) {
    auto *data = new QMimeData;
    data->setData(ItemsMime, "items");
    QList<QUrl> urls;
    for (const bridge::Text &f : files)
        urls << QUrl::fromLocalFile(QFile::decodeName(f.bytes()));
    if (!urls.isEmpty())
        data->setUrls(urls);
    QPoint corner;
    auto *drag = new QDrag(const_cast<Pane *>(dragged.from));
    drag->setMimeData(data);
    drag->setPixmap(dragged.from->pictureOfSelection(&corner));
    drag->setHotSpot(dragged.at - corner);
    drag->exec(Qt::CopyAction);
}

void Pane::dragEnterEvent(QDragEnterEvent *event) { dragMoveEvent(event); }

void Pane::dragLeaveEvent(QDragLeaveEvent *) { m_drop->hide(); }

void Pane::dragMoveEvent(QDragMoveEvent *event) {
    // Not onto the pane that it came from.
    if (event->source() ? !dragged.from || dragged.from == this : files(event->mimeData()).isEmpty())
        return event->ignore();
    if (dragged.tab >= 0) {
        m_drop->setGeometry(rect());
        m_drop->show();
    }
    event->setDropAction(event->modifiers() & Qt::ShiftModifier ? Qt::MoveAction : Qt::CopyAction);
    event->accept();
}

void Pane::dropEvent(QDropEvent *event) {
    m_drop->hide();
    event->acceptProposedAction();
    const QPoint pos = event->position().toPoint();
    const bridge::At at = MainWindow::at(this, pos);
    const bool shift = event->modifiers() & Qt::ShiftModifier;
    if (!event->source()) {
        const Texts all(files(event->mimeData()));
        bridge::user_drop_files(all.list(), at, shift);
    } else if (dragged.tab < 0) {
        bridge::user_drop(at, shift);
    } else {
        const int before = m_tabs->tabAt(m_tabs->mapFrom(this, pos)), last = m_tabs->count();
        if (bridge::user_tab_drop(dragged.from->m_side, dragged.tab, at) && before >= 0)
            bridge::user_tab_moved(m_side, last, before);
        focusList();
    }
}
