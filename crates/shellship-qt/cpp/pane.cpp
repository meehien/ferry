#include "pane.h"

#include <QCoreApplication>
#include <QApplication>
#include <QDrag>
#include <QDragEnterEvent>
#include <QEvent>
#include <QHBoxLayout>
#include <QLabel>
#include <QMenu>
#include <QMimeData>
#include <QMouseEvent>
#include <QPainter>
#include <QPixmap>
#include <QPointer>
#include <QRubberBand>
#include <QStackedWidget>
#include <QStyle>
#include <QTabBar>
#include <QTimer>
#include <QToolButton>
#include <QVBoxLayout>

#include <functional>
#include <utility>

#include "bridge.h"
#include "layout.h"
#include "look.h"
#include "style.h"
#include "tabview.h"

namespace {
const QString TabMime = QStringLiteral("application/x-shellship-tab");
// The tab that is being dragged, and where it is from.
struct {
    QPointer<Pane> pane;
    QPointer<TabView> view;
} dragged;

// Says when its tabs have other places.
class Tabs : public QTabBar {
public:
    Tabs(QWidget *parent, std::function<void()> moved) : QTabBar(parent), m_moved(std::move(moved)) {}

protected:
    void tabLayoutChange() override { m_moved(); }

private:
    std::function<void()> m_moved;
};
} // namespace

Pane::Pane(QWidget *parent) : QWidget(parent) {
    setAcceptDrops(true);
    auto *layout = new QVBoxLayout(this);
    layout->setContentsMargins(0, 0, 0, 0);
    layout->setSpacing(0);

    auto *row = new QWidget(this);
    auto *rowLayout = new QHBoxLayout(row);
    rowLayout->setContentsMargins(ui::unit() / 3, ui::unit() / 3, ui::unit() / 3, 0);
    rowLayout->setSpacing(ui::unit() / 3);
    m_tabs = new Tabs(row, [this] { placeAdd(); });
    m_tabs->setDocumentMode(true);
    m_tabs->setTabsClosable(true);
    m_tabs->setMovable(true);
    applyLook();
    m_tabs->setElideMode(Qt::ElideMiddle);
    m_tabs->setUsesScrollButtons(true);
    m_tabs->setProperty("used", false);
    m_tabs->installEventFilter(this);
    rowLayout->addWidget(m_tabs, 1);
    m_add = new QToolButton(row);
    m_add->setObjectName(QStringLiteral("new-tab"));
    m_add->setIcon(QIcon::fromTheme(QStringLiteral("list-add")));
    m_add->setToolTip(tr("New Tab"));
    m_add->setAutoRaise(true);
    m_add->setPopupMode(QToolButton::InstantPopup);
    auto *menu = new QMenu(m_add);
    connect(menu, &QMenu::aboutToShow, this, [this, menu] {
        emit activated(this);
        emit newTabMenuOpens(menu);
    });
    m_add->setMenu(menu);
    layout->addWidget(row);
    row->installEventFilter(this);

    m_stack = new QStackedWidget(this);
    layout->addWidget(m_stack, 1);

    m_status = new QLabel(this);
    m_status->setContentsMargins(ui::unit(), ui::unit() / 3, ui::unit(), ui::unit() / 3);
    m_status->setForegroundRole(QPalette::PlaceholderText);
    m_status->setContextMenuPolicy(Qt::ActionsContextMenu);
    layout->addWidget(m_status);
    m_status->installEventFilter(this);

    connect(m_tabs, &QTabBar::currentChanged, this, [this](int i) {
        if (auto *v = qobject_cast<TabView *>(m_tabs->tabData(i).value<QObject *>())) {
            m_stack->setCurrentWidget(v);
            v->setActive(m_active);
        }
        updateStatus();
        emit tabShown();
    });
    m_tabs->setContextMenuPolicy(Qt::CustomContextMenu);
    connect(m_tabs, &QWidget::customContextMenuRequested, this, [this](const QPoint &pos) {
        const int i = m_tabs->tabAt(pos);
        if (i < 0)
            return;
        m_tabs->setCurrentIndex(i);
        emit activated(this);
        emit tabMenuRequested(m_tabs->mapToGlobal(pos));
    });
    connect(m_tabs, &QTabBar::tabCloseRequested, this, &Pane::closeTab);
    connect(m_tabs, &QTabBar::tabMoved, this, [] {});
    connect(m_tabs, &QTabBar::tabBarDoubleClicked, this, [this](int i) {
        if (i >= 0)
            return;
        emit activated(this);
        auto *menu = new QMenu(this);
        menu->setAttribute(Qt::WA_DeleteOnClose);
        emit newTabMenuOpens(menu);
        menu->popup(QCursor::pos());
    });
}

void Pane::setSide(int side) {
    if (std::exchange(m_side, side) == side)
        return;
    for (TabView *t : tabs())
        t->applyColumns();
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
    m_add->setGeometry(shellship_new_tab_place(tabs, gap, row->width() - gap, size.width(), gap), m_tabs->y() + (m_tabs->height() - size.height()) / 2, size.width(), size.height());
    m_add->raise();
}

void Pane::applyLook() {
    m_tabs->setExpanding(shellship_wide_tabs());
    ShellShipStyle::setTabColours(shellship_tab_colour_style());
    // The line below the tabs belongs to those of the desktop.
    m_tabs->setDrawBase(!look::colour("window", QColor()).isValid());
    // The size of the close buttons goes with the theme.
    for (int i = 0; i < m_tabs->count(); ++i)
        if (QWidget *close = closeButton(i))
            close->resize(close->sizeHint());
    // And so does their place, which the bar only calculates when it lays out its tabs.
    QEvent changed(QEvent::StyleChange);
    QCoreApplication::sendEvent(m_tabs, &changed);
    placeAdd();
}

QWidget *Pane::closeButton(int tab) const {
    return m_tabs->tabButton(tab, QTabBar::ButtonPosition(m_tabs->style()->styleHint(QStyle::SH_TabBar_CloseButtonPosition, nullptr, m_tabs)));
}

QRect Pane::tabShape(int tab) const { return ShellShipStyle::tabShape(m_tabs, tab); }

// A pane keeps one tab: the only one can't be closed, nor one that is pinned.
void Pane::updateCloseButtons() {
    for (int i = 0; i < m_tabs->count(); ++i) {
        auto *v = qobject_cast<TabView *>(m_tabs->tabData(i).value<QObject *>());
        if (QWidget *close = closeButton(i))
            close->setVisible(m_tabs->count() > 1 && v && !shellship_tab_pinned(v->id()));
    }
}

TabView *Pane::current() const { return qobject_cast<TabView *>(m_stack->currentWidget()); }

TabView *Pane::openTab(const QString &encoded) {
    auto *v = new TabView(encoded, m_stack);
    adopt(v, m_tabs->count());
    emit tabCreated(v);
    return v;
}

void Pane::adopt(TabView *v, int index) {
    m_stack->addWidget(v);
    v->applyColumns();
    const int i = m_tabs->insertTab(index, QString());
    m_tabs->setTabData(i, QVariant::fromValue<QObject *>(v));
    connect(v, &TabView::changed, this, [this, v] {
        updateTab(v);
        if (v == current())
            updateStatus();
    });
    connect(v, &TabView::activated, this, [this] { emit activated(this); });
    connect(v, &TabView::fileOpened, this, &Pane::fileOpened);
    connect(v, &TabView::allOpened, this, &Pane::allOpened);
    updateTab(v);
    m_tabs->setCurrentIndex(i);
    m_stack->setCurrentWidget(v);
    v->setActive(m_active);
    // The new tab takes the focus (and so its pane becomes the active one), once
    // the menu or dialog that opened it has closed.
    QTimer::singleShot(0, v, [v] { v->focusList(); });
}

// The tab under the pointer goes with it, to the other pane.
void Pane::dragTab(int index) {
    auto *v = qobject_cast<TabView *>(m_tabs->tabData(index).value<QObject *>());
    if (!v)
        return;
    dragged = {this, v};
    auto *drag = new QDrag(this);
    auto *data = new QMimeData;
    data->setData(TabMime, "tab");
    drag->setMimeData(data);
    // Drawn here: the tab in the bar may still be on its way back.
    const QString text = fontMetrics().elidedText(take(shellship_tab_title(v->id())), Qt::ElideMiddle, ui::chars(30));
    const int gap = ui::unit(), size = style()->pixelMetric(QStyle::PM_SmallIconSize);
    const QSize all(3 * gap + size + fontMetrics().horizontalAdvance(text), size + 2 * gap);
    QPixmap picture(all * devicePixelRatioF());
    picture.setDevicePixelRatio(devicePixelRatioF());
    picture.fill(palette().color(QPalette::Window));
    QPainter p(&picture);
    p.setPen(palette().color(QPalette::Mid));
    p.drawRect(QRect(QPoint(), all).adjusted(0, 0, -1, -1));
    m_tabs->tabIcon(index).paint(&p, gap, gap, size, size);
    p.setPen(palette().color(QPalette::WindowText));
    p.drawText(QRect(2 * gap + size, 0, all.width(), all.height()), Qt::AlignVCenter, text);
    p.end();
    drag->setPixmap(picture);
    drag->setHotSpot(QPoint(all.width() / 2, all.height() / 2));
    drag->exec(Qt::MoveAction);
    dragged = {};
}

void Pane::showDrop(bool on) {
    if (on && !m_drop)
        m_drop = new QRubberBand(QRubberBand::Rectangle, this);
    if (m_drop) {
        m_drop->setGeometry(rect());
        m_drop->setVisible(on);
    }
}

void Pane::dragEnterEvent(QDragEnterEvent *event) {
    if (!dragged.view || dragged.pane == this || !event->mimeData()->hasFormat(TabMime))
        return;
    event->setDropAction(Qt::MoveAction);
    event->accept();
    showDrop(true);
}

void Pane::dragLeaveEvent(QDragLeaveEvent *) { showDrop(false); }

void Pane::dropEvent(QDropEvent *event) {
    showDrop(false);
    TabView *v = dragged.view;
    Pane *from = dragged.pane;
    if (!v || !from || from == this)
        return;
    event->setDropAction(Qt::MoveAction);
    event->accept();
    const int over = m_tabs->tabAt(m_tabs->mapFrom(this, event->position().toPoint()));
    const int at = over < 0 ? m_tabs->count() : over;
    if (from->m_tabs->count() == 1) {
        // A pane keeps one: the only one is opened here as well.
        openTab(take(shellship_tab_stored(v->id())));
        m_tabs->moveTab(m_tabs->count() - 1, at);
    } else {
        disconnect(v, nullptr, from, nullptr);
        for (int i = 0; i < from->m_tabs->count(); ++i)
            if (from->m_tabs->tabData(i).value<QObject *>() == v) {
                from->m_tabs->removeTab(i);
                break;
            }
        from->updateCloseButtons();
        from->m_stack->removeWidget(v);
        adopt(v, at);
    }
}

void Pane::closeTab(int index) {
    // Keep at least one tab.
    if (m_tabs->count() <= 1)
        return;
    auto *v = qobject_cast<TabView *>(m_tabs->tabData(index).value<QObject *>());
    if (v && shellship_tab_pinned(v->id())) {
        emit message(tr("This tab is pinned"));
        return;
    }
    m_tabs->removeTab(index);
    updateCloseButtons();
    if (v) {
        m_stack->removeWidget(v);
        v->deleteLater();
    }
}

void Pane::updateTab(TabView *view) {
    for (int i = 0; i < m_tabs->count(); ++i) {
        if (m_tabs->tabData(i).value<QObject *>() != view)
            continue;
        m_tabs->setTabText(i, take(shellship_tab_title(view->id())).replace(QLatin1Char('&'), QLatin1String("&&")));
        m_tabs->setTabToolTip(i, view->display());
        view->setProperty("colour", QColor(take(shellship_tab_colour(view->id()))));
        // The pin is on the side without the button that closes the tab.
        const auto side = QTabBar::ButtonPosition(m_tabs->style()->styleHint(QStyle::SH_TabBar_CloseButtonPosition, nullptr, m_tabs));
        const int size = qRound(14 * devicePixelRatioF());
        QImage badge(size, size, QImage::Format_RGBA8888_Premultiplied);
        QLabel *sign = nullptr;
        if (shellship_tab_badge(view->id(), size, badge.bits())) {
            badge.setDevicePixelRatio(devicePixelRatioF());
            sign = new QLabel(m_tabs);
            sign->setPixmap(QPixmap::fromImage(badge));
        }
        const auto other = side == QTabBar::LeftSide ? QTabBar::RightSide : QTabBar::LeftSide;
        QWidget *before = m_tabs->tabButton(i, other);
        if (before || sign)
            m_tabs->setTabButton(i, other, sign);
        delete before;
        const QString icon = take(shellship_tab_icon(view->id()));
        m_tabs->setTabIcon(i, look::named(!icon.isEmpty() ? icon : view->remote() ? QStringLiteral("network-server") : QStringLiteral("computer")));
    }
    updateCloseButtons();
    m_tabs->update();
}

QWidget *Pane::statusLine() const { return m_status; }

void Pane::showStatus(bool on) { m_status->setVisible(on); }

void Pane::updateStatus() {
    if (TabView *v = current())
        m_status->setText(v->status());
}

void Pane::setActive(bool active) {
    m_active = active;
    m_tabs->setProperty("used", active); // ShellShipStyle draws the bar above the tab
    m_tabs->update();
    if (TabView *v = current())
        v->setActive(active);
}

void Pane::openLocation(const QString &encoded) {
    TabView *v = current();
    // The device is the part before the path: "local" or "sftp|host|port".
    auto device = [](const QString &enc) { return enc.section(QLatin1Char('|'), 0, enc.startsWith(QLatin1String("local|")) ? 0 : 2); };
    if (v && device(v->encoded()) == device(encoded))
        v->navigate(encoded);
    else
        openTab(encoded);
}

QStringList Pane::storedTabs() const {
    QStringList out;
    for (int i = 0; i < m_tabs->count(); ++i)
        if (auto *v = qobject_cast<TabView *>(m_tabs->tabData(i).value<QObject *>()))
            out << take(shellship_tab_stored(v->id()));
    return out;
}

bool Pane::eventFilter(QObject *watched, QEvent *event) {
    // The tabs, what is beside them and the status bar: a click there makes this the
    // active pane, and the files get the keys.
    if (m_add && (watched == m_tabs || watched == m_add->parentWidget())) {
        // The row and the tabs get their places one after the other: "+" comes last.
        const auto type = event->type();
        if (type == QEvent::Resize || type == QEvent::LayoutRequest || type == QEvent::Show || type == QEvent::StyleChange || type == QEvent::FontChange)
            QTimer::singleShot(0, this, &Pane::placeAdd);
    }
    if (event->type() == QEvent::MouseButtonPress)
        emit activated(this);
    else if (event->type() == QEvent::MouseButtonRelease && current())
        current()->focusList();
    if (watched == m_tabs && event->type() == QEvent::MouseButtonPress) {
        auto *e = static_cast<QMouseEvent *>(event);
        m_pressed = e->button() == Qt::LeftButton ? m_tabs->tabAt(e->position().toPoint()) : -1;
    } else if (watched == m_tabs && event->type() == QEvent::MouseButtonRelease) {
        m_pressed = -1;
    } else if (watched == m_tabs && event->type() == QEvent::MouseMove && m_pressed >= 0) {
        // Along the bar it only changes its place there.
        auto *e = static_cast<QMouseEvent *>(event);
        const int far = 2 * QApplication::startDragDistance();
        if (!m_tabs->rect().adjusted(-far, -far, far, far).contains(e->position().toPoint())) {
            m_pressed = -1;
            // The bar lets go of it first.
            QMouseEvent up(QEvent::MouseButtonRelease, e->position(), e->globalPosition(), Qt::LeftButton, Qt::NoButton, e->modifiers());
            QApplication::sendEvent(m_tabs, &up);
            dragTab(m_tabs->currentIndex());
            return true;
        }
    }
    return QWidget::eventFilter(watched, event);
}

// Tabs that were added while the pane was hidden have places for a bar without
// a width. Their texts make the bar arrange them again.
void Pane::showEvent(QShowEvent *event) {
    QWidget::showEvent(event);
    QTimer::singleShot(0, this, [this] {
        for (TabView *t : tabs())
            updateTab(t);
    });
}

void Pane::closeCurrent() { closeTab(m_tabs->currentIndex()); }

void Pane::closeOthers() {
    for (int i = m_tabs->count() - 1; i >= 0; --i) {
        auto *v = qobject_cast<TabView *>(m_tabs->tabData(i).value<QObject *>());
        if (i != m_tabs->currentIndex() && !(v && shellship_tab_pinned(v->id())))
            closeTab(i);
    }
}

int Pane::currentIndex() const { return m_tabs->currentIndex(); }

QList<TabView *> Pane::tabs() const {
    QList<TabView *> out;
    for (int i = 0; i < m_tabs->count(); ++i)
        if (auto *v = qobject_cast<TabView *>(m_tabs->tabData(i).value<QObject *>()))
            out << v;
    return out;
}

void Pane::setCurrentTab(int index) {
    if (index >= 0 && index < m_tabs->count())
        m_tabs->setCurrentIndex(index);
}

void Pane::replaceTabs(const QStringList &encoded, int selected) {
    const int old = m_tabs->count();
    for (const QString &e : encoded)
        openTab(e);
    for (int i = old - 1; i >= 0; --i) {
        auto *v = qobject_cast<TabView *>(m_tabs->tabData(i).value<QObject *>());
        m_tabs->removeTab(i);
        if (v) {
            m_stack->removeWidget(v);
            v->deleteLater();
        }
    }
    updateCloseButtons();
    setCurrentTab(selected);
}
