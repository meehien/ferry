#include "window.h"

#include <QApplication>
#include <QCloseEvent>
#include <QImageReader>
#include <QKeyEvent>
#include <QMenuBar>
#include <QMouseEvent>
#include <QScreen>
#include <QSplitter>
#include <QStatusBar>
#include <QToolButton>

#include <functional>

#include "bottom.h"
#include "buttonmenu.h"
#include "layout.h"
#include "look.h"
#include "pane.h"
#include "rows.h"
#include "sheet.h"
#include "sidebar.h"
#include "toolbar.h"
#include "windowtop.h"

MainWindow *MainWindow::s_the = nullptr;

// ---- the dividers -------------------------------------------------------------------------

// Its parts have the sizes that shellship-ui says, also when the window changes: a divider only tells how far it was
// dragged.
class Divided : public QSplitter {
public:
    using Told = void (*)(float by, bool begin);
    Divided(Qt::Orientation o, Told told, void (*twice)(), QWidget *parent) : QSplitter(o, parent), m_told(told), m_twice(twice) { setChildrenCollapsible(false); }

    // How large the first part is, when both have so much room.
    void setFirst(std::function<int(int room)> first) {
        m_first = std::move(first);
        arrange();
    }

protected:
    QSplitterHandle *createHandle() override;
    void resizeEvent(QResizeEvent *event) override {
        QSplitter::resizeEvent(event);
        arrange();
    }

private:
    void arrange() {
        if (!m_first || count() < 2 || widget(0)->isHidden() || widget(1)->isHidden())
            return;
        const int room = (orientation() == Qt::Horizontal ? width() : height()) - handleWidth(), first = m_first(room);
        setSizes({first, room - first});
    }

    const Told m_told;
    void (*const m_twice)();
    std::function<int(int)> m_first;
    friend class Divider;
};

class Divider : public QSplitterHandle {
public:
    Divider(Divided *of) : QSplitterHandle(of->orientation(), of), m_of(of) {}

protected:
    void mousePressEvent(QMouseEvent *e) override {
        m_from = e->globalPosition();
        if (e->button() == Qt::LeftButton)
            m_of->m_told(0, true);
    }
    void mouseMoveEvent(QMouseEvent *e) override {
        const QPointF by = e->globalPosition() - m_from;
        if (e->buttons() & Qt::LeftButton)
            m_of->m_told(orientation() == Qt::Horizontal ? by.x() : by.y(), false);
    }
    void mouseReleaseEvent(QMouseEvent *) override {}
    void mouseDoubleClickEvent(QMouseEvent *) override {
        if (m_of->m_twice)
            m_of->m_twice();
    }

private:
    Divided *const m_of;
    QPointF m_from;
};

QSplitterHandle *Divided::createHandle() { return new Divider(this); }

// ---- the window ---------------------------------------------------------------------------

namespace {

QToolButton *statusButton(QWidget *parent, const char *action) {
    auto *b = new QToolButton(parent);
    b->setAutoRaise(true);
    b->setToolButtonStyle(Qt::ToolButtonTextBesideIcon);
    QObject::connect(b, &QToolButton::clicked, b, [action] { bridge::user_run(QByteArray(action)); });
    return b;
}

} // namespace

MainWindow::MainWindow() {
    s_the = this;
    setWindowIcon(QIcon::fromTheme(QStringLiteral("io.github.meehien.ShellShip"), QIcon(QStringLiteral(":/io.github.meehien.ShellShip.svg"))));
    const bridge::WindowBefore before = bridge::window_before();
    // On X11 this has the place on the screen too.
    QByteArray place;
    bridge::place_before(&place, [](void *to, bridge::Text x) { *static_cast<QByteArray *>(to) = QByteArray::fromBase64(x.bytes()); });
    if (!restoreGeometry(place)) {
        resize(before.width, before.height);
        if (before.maximized)
            setWindowState(windowState() | Qt::WindowMaximized);
    }

    m_outer = new Divided(Qt::Vertical, bridge::user_panel_height, nullptr, this);
    m_inner = new Divided(Qt::Horizontal, bridge::user_sidebar_width, nullptr, m_outer);
    m_sidebar = new Sidebar(m_inner);
    m_split = new Divided(Qt::Horizontal, bridge::user_split, bridge::user_split_reset, m_inner);
    for (int i = 0; i < 2; ++i)
        m_panes[i] = new Pane(i, m_split);
    m_bottom = new BottomPanel(m_outer);
    setCentralWidget(m_outer);

    m_toolbar = new Toolbar(this);
    addToolBar(Qt::TopToolBarArea, m_toolbar);
    menuBar()->setContextMenuPolicy(Qt::CustomContextMenu);
    connect(menuBar(), &QWidget::customContextMenuRequested, this, [this](const QPoint &pos) { bridge::user_bar_menu({}, at(menuBar(), pos)); });

    m_kept = statusButton(this, "saved");
    m_transfers = statusButton(this, "show-transfers");
    m_transfers->setIcon(look::button(QStringLiteral("transfers")));
    statusBar()->addPermanentWidget(m_kept);
    statusBar()->addPermanentWidget(m_transfers);
    connect(statusBar(), &QStatusBar::messageChanged, this, &MainWindow::showStatus);
    statusBar()->setContextMenuPolicy(Qt::CustomContextMenu);
    connect(statusBar(), &QWidget::customContextMenuRequested, this, [this](const QPoint &pos) { bridge::user_status_menu(at(statusBar(), pos)); });


    m_sheets = new Sheets(this);
    // Keys come here before they go to what has the focus.
    qApp->installEventFilter(this);
}

void MainWindow::present() {
    if (isMinimized())
        showNormal();
    show();
    raise();
    activateWindow();
}

void MainWindow::focusList() { m_panes[m_active]->focusList(); }

void MainWindow::closeEvent(QCloseEvent *event) {
    event->ignore();
    bridge::user_quit();
}

void MainWindow::paintEvent(QPaintEvent *event) {
    QMainWindow::paintEvent(event);
    if (!std::exchange(m_painted, true))
        QMetaObject::invokeMethod(this, [] { bridge::ready(); }, Qt::QueuedConnection);
}

// Once for all that an event changes.
void MainWindow::redraw() {
    if (std::exchange(m_asked, true))
        return;
    QMetaObject::invokeMethod(this, [this] {
        m_asked = false;
        bridge::render();
    }, Qt::QueuedConnection);
}

bridge::At MainWindow::at(const QWidget *w, const QPoint &pos) {
    s_the->m_from = w->window();
    // Also from another window: a menu takes it back to the screen.
    const QPoint p = s_the->mapFromGlobal(w->mapToGlobal(pos));
    return {float(p.x()), float(p.y())};
}

bridge::Metrics MainWindow::metrics() const {
    const QFontMetrics f = fontMetrics();
    // One letter for the picture beside the tags of a name.
    return {float(ui::chars(1)), float(ui::line()), float(f.averageCharWidth()), float(ui::unit()), float(style()->pixelMetric(QStyle::PM_ScrollBarExtent)), float(m_panes[0]->headHeight()),
            float(m_panes[0]->besideText(false)), float(m_panes[0]->besideText(true) + ui::chars(1)), 13, float(ui::chars(15)), 0};
}

bridge::Area MainWindow::area() const {
    const QPoint p = m_split->mapTo(this, QPoint());
    return {float(p.x()), float(p.y()), float(m_split->width()), float(m_split->height())};
}

void MainWindow::showLayout(const bridge::Layout &l) {
    m_sidebar->setVisible(l.sidebar);
    m_inner->setFirst([this, width = qRound(l.sidebar_width)](int) { return qMax(width, m_sidebar->minimumWidth()); });
    m_active = l.active;
    switch (l.panes) {
    case bridge::Panes::Side:
        m_split->setOrientation(Qt::Horizontal);
        break;
    case bridge::Panes::Stacked:
        m_split->setOrientation(Qt::Vertical);
        break;
    case bridge::Panes::One:
        // Not both hidden, not even for a moment: the focus would go away.
        m_panes[l.active]->QWidget::show();
        m_panes[1 - l.active]->hide();
        break;
    }
    if (l.panes != bridge::Panes::One)
        for (Pane *p : m_panes)
            p->QWidget::show();
    m_split->setFirst([share = l.share](int room) { return qRound(room * share); });
    m_bottom->setVisible(l.bottom);
    m_outer->setFirst([height = qRound(l.bottom_height)](int room) { return room - height; });
}

void MainWindow::showTools(const bridge::Bars &b) {
    QStringList titles;
    for (const bridge::Text &t : b.menu_titles)
        titles << t;
    if (titles != m_titles) {
        m_titles = titles;
        menuBar()->clear();
        for (int i = 0; i < titles.size(); ++i) {
            auto *m = new ButtonMenu(bridge::menu_of_bar(i), menuBar());
            m->setTitle(QLatin1Char('&') + titles[i]);
            // A panel that shows the menus asks for what is in them before they open.
            m->fill();
            menuBar()->addMenu(m);
        }
    }
    menuBar()->setVisible(b.menu_bar);

    Qt::ToolBarArea area = Qt::TopToolBarArea;
    switch (b.tools_at) {
    case bridge::ToolsAt::Top:
        break;
    case bridge::ToolsAt::Bottom:
        area = Qt::BottomToolBarArea;
        break;
    case bridge::ToolsAt::Left:
        area = Qt::LeftToolBarArea;
        break;
    case bridge::ToolsAt::Right:
        area = Qt::RightToolBarArea;
        break;
    }
    if (toolBarArea(m_toolbar) != area) {
        removeToolBar(m_toolbar);
        addToolBar(area, m_toolbar);
    }
    m_toolbar->show(b);
    m_toolbar->setVisible(b.tools);

    if (b.blend) {
        delete m_icon;
        if (!m_top)
            m_top = new WindowTop(this);
        m_top->place(menuBar(), b.menu_bar, m_toolbar, b.tools && area == Qt::TopToolBarArea);
    } else {
        delete std::exchange(m_top, nullptr);
        if (!m_icon) {
            m_icon = programIcon(this, false);
            menuBar()->setCornerWidget(m_icon, Qt::TopLeftCorner);
            m_icon->show();
        }
    }
}

// What the program can do, for other programs that ask a window for its actions.
void MainWindow::showActions(const bridge::List<bridge::Action> &all) {
    for (const bridge::Action &a : all) {
        QAction *&mine = m_actions[a.id];
        if (!mine) {
            mine = new QAction(this);
            mine->setObjectName(QString(a.id));
            mine->setCheckable(a.on != bridge::Check::None);
            connect(mine, &QAction::triggered, this, [this, mine] {
                // Whether it is on is said by shellship-ui.
                if (mine->isCheckable())
                    mine->setChecked(!mine->isChecked());
                bridge::user_run(mine->objectName().toUtf8());
            });
        }
        mine->setText(a.label);
        mine->setEnabled(a.enabled);
        mine->setChecked(a.on == bridge::Check::On);
    }
}

// ---- the status bar -----------------------------------------------------------------------

void MainWindow::showSummary(const bridge::Summary &s) {
    m_transfers->setText(s.summary);
    m_kept->setIcon(look::button(s.keeping_bad ? QStringLiteral("warning") : QStringLiteral("sync")));
    m_kept->setText(s.keeping);
    m_kept->setVisible(!s.keeping.empty());
    m_statusShown = s.shown;
    showStatus();
}

void MainWindow::showStatus() { statusBar()->setVisible(m_statusShown || !statusBar()->currentMessage().isEmpty()); }

void MainWindow::showTheme(const bridge::Theme &t) {
    look::apply(t);
    for (Pane *p : m_panes)
        p->redraw(t);
    m_toolbar->redraw();
}

// ---- menus --------------------------------------------------------------------------------

void MainWindow::openMenu(const bridge::MenuRequest &m) {
    if (m_menu)
        m_menu->close();
    QWidget *from = m_from ? m_from.data() : this;
    m_menu = new ButtonMenu(m.items, from);
    m_menu->setAttribute(Qt::WA_DeleteOnClose);
    if (m.width > 0)
        m_menu->setMinimumWidth(qRound(m.width));
    QPoint at = mapToGlobal(QPoint(qRound(m.at.x), qRound(m.at.y)));
    if (m.above > 0) {
        // Below there is no room: above what it belongs to.
        m_menu->fill();
        const int height = m_menu->sizeHint().height();
        const QRect room = from->screen()->availableGeometry();
        if (at.y() + height > room.bottom() && at.y() - m.above - height > room.top())
            at.ry() -= qRound(m.above) + height;
    }
    m_menu->popup(at);
}

void MainWindow::press(QAbstractButton *b, const std::function<void(bridge::At)> &tell) {
    const QPointer<ButtonMenu> before = m_menu;
    b->setDown(false);
    tell(at(b, QPoint(0, b->height())));
    if (!m_menu || m_menu == before)
        return;
    b->setDown(true);
    connect(m_menu, &QMenu::aboutToHide, b, [b] { b->setDown(false); });
}

void MainWindow::openMenuBar() {
    const QList<QAction *> all = menuBar()->actions();
    if (!all.isEmpty())
        menuBar()->setActiveAction(all.first());
}

// ---- keys ---------------------------------------------------------------------------------

bool MainWindow::key(const QKeyEvent *e, bool first) {
    QByteArray name;
    switch (e->key()) {
    case Qt::Key_Control:
    case Qt::Key_Shift:
    case Qt::Key_Alt:
    case Qt::Key_Meta:
    case Qt::Key_AltGr:
    case Qt::Key_Super_L:
    case Qt::Key_Super_R:
        break;
    case Qt::Key_Enter:
        name = QByteArrayLiteral("Return");
        break;
    case Qt::Key_Escape:
        name = QByteArrayLiteral("Escape");
        break;
    case Qt::Key_Insert:
        name = QByteArrayLiteral("Insert");
        break;
    default:
        // A sign as it was typed: where it is on the keyboard differs.
        if (const QString text = e->text(); !text.isEmpty() && text.at(0).isPrint() && !text.at(0).isSpace())
            name = text.toUtf8();
        else
            name = QKeySequence(e->key()).toString(QKeySequence::PortableText).toUtf8();
        if (name.isEmpty())
            return false;
    }
    const auto on = e->modifiers();
    const bridge::Held held{on.testFlag(Qt::ControlModifier), on.testFlag(Qt::AltModifier), on.testFlag(Qt::ShiftModifier), on.testFlag(Qt::MetaModifier)};
    const bridge::Text key = name.isEmpty() ? bridge::Text() : bridge::Text(name);
    return first ? bridge::user_key_first(key, held) : bridge::user_key(key, held);
}

bool MainWindow::eventFilter(QObject *watched, QEvent *event) {
    if (event->type() == QEvent::KeyPress && watched == QApplication::focusWidget() && !QApplication::activePopupWidget()) {
        m_from = QApplication::activeWindow();
        return key(static_cast<QKeyEvent *>(event), true);
    }
    return QMainWindow::eventFilter(watched, event);
}

// What has the focus had no use for it: only the shortcuts are left. The rest is for the list, when it has the focus.
void MainWindow::keyPressEvent(QKeyEvent *event) {
    const bool shortcut = (event->modifiers() & ~(Qt::ShiftModifier | Qt::KeypadModifier)) || (event->key() >= Qt::Key_F1 && event->key() <= Qt::Key_F35);
    if (!shortcut || !key(event))
        QMainWindow::keyPressEvent(event);
}

// ---- for shellship-ui ---------------------------------------------------------------------

void MainWindow::give(bridge::Host &h) {
    h.redraw = [] { the()->redraw(); };
    h.rows_changed = [](uint64_t list, bridge::RowsChange how, uintptr_t at, uintptr_t removed, uintptr_t added) { RowsModel::changed(list, how, int(at), int(removed), int(added)); };
    h.layout = [](const bridge::Layout *l) { the()->showLayout(*l); };
    h.pane = [](uintptr_t n, const bridge::Pane *p, const bridge::Spot *s) { the()->m_panes[n]->show(*p, *s); };
    h.tools = [](const bridge::Bars *b) { the()->showTools(*b); };
    h.actions = [](bridge::List<bridge::Action> all) { the()->showActions(all); };
    h.places = [](bridge::List<bridge::Place> all) { the()->m_sidebar->show(all); };
    h.bottom = [](const bridge::Bottom *b) { the()->m_bottom->show(*b); };
    h.summary = [](const bridge::Summary *s) { the()->showSummary(*s); };
    h.sheets = [](bridge::List<bridge::Sheet> all) { the()->m_sheets->show(all); };
    h.theme = [](const bridge::Theme *t) { the()->showTheme(*t); };
    h.caption = [](bridge::Text text) { the()->setWindowTitle(text); };
    h.toast = [](bridge::Text text) { the()->statusBar()->showMessage(text); };
    h.focus = [] { the()->focusList(); };
    h.drag_files = Pane::drag;
    h.menu = [](bridge::MenuRequest m) { the()->openMenu(m); };
    h.close_menus = [] {
        while (QWidget *open = QApplication::activePopupWidget())
            open->close();
    };
    h.open_menu_bar = [] { the()->openMenuBar(); };
    h.quit = [] {
        bridge::keep_place(the()->saveGeometry().toBase64());
        // quit() would first ask the window, which leaves the answer to shellship-ui.
        QApplication::exit();
    };
    h.metrics = [] { return the()->metrics(); };
    h.text_width = [](bridge::Text text, bridge::ListText of) { return the()->m_panes[0]->textWidth(text, of); };
    h.room = [] { return bridge::At{float(the()->width()), float(the()->height())}; };
    // A window of its own can be larger than this one.
    h.sheet_room = [] {
        const QSize room = the()->screen()->availableSize();
        return bridge::At{float(room.width()), float(bridge::layout_highest(room.height()))};
    };
    h.area = [] { return the()->area(); };
    h.is_maximized = [] { return the()->isMaximized(); };
    h.can_draw = [](bridge::Text file) { return QImageReader(QString(file)).canRead(); };
}
