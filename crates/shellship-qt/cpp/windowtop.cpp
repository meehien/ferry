#include "windowtop.h"

#include <QAction>
#include <QApplication>
#include <QEvent>
#include <QLabel>
#include <QHBoxLayout>
#include <QMainWindow>
#include <QMenuBar>
#include <QMouseEvent>
#include <QPainter>
#include <QPainterPath>
#include <QSettings>
#include <QStandardPaths>
#include <QToolBar>
#include <QToolButton>
#include <QWindow>

#include "bridge.h"
#include "layout.h"
#include "toolbar.h"

namespace {
constexpr int Reach = 5;   // How near to an edge the pointer changes the size
constexpr int Corner = 10; // The same at the corners, along both edges
constexpr int Round = 5;   // As Breeze's and Firefox's

// One of the eight parts of the edge. It draws its part of the line around the
// window, and takes away what lies outside of the round corner.
class Edge : public QWidget {
public:
    Edge(Qt::Edges edges, QWidget *window) : QWidget(window), m_edges(edges) {
        const bool h = edges & (Qt::LeftEdge | Qt::RightEdge), v = edges & (Qt::TopEdge | Qt::BottomEdge);
        const bool falling = edges == (Qt::LeftEdge | Qt::TopEdge) || edges == (Qt::RightEdge | Qt::BottomEdge);
        setCursor(h && v ? (falling ? Qt::SizeFDiagCursor : Qt::SizeBDiagCursor) : h ? Qt::SizeHorCursor : Qt::SizeVerCursor);
        setAttribute(Qt::WA_NoSystemBackground);
        setFocusPolicy(Qt::NoFocus);
    }

    void place() {
        const int w = window()->width(), h = window()->height();
        const bool l = m_edges & Qt::LeftEdge, r = m_edges & Qt::RightEdge, t = m_edges & Qt::TopEdge, b = m_edges & Qt::BottomEdge;
        if ((l || r) && (t || b))
            setGeometry(l ? 0 : w - Corner, t ? 0 : h - Corner, Corner, Corner);
        else if (l || r)
            setGeometry(l ? 0 : w - Reach, Corner, Reach, h - 2 * Corner);
        else
            setGeometry(Corner, t ? 0 : h - Reach, w - 2 * Corner, Reach);
        raise();
    }

protected:
    void paintEvent(QPaintEvent *) override {
        QPainter p(this);
        p.setRenderHint(QPainter::Antialiasing);
        p.translate(-pos());
        const QRectF all(window()->rect());
        QPainterPath inside, outside;
        inside.addRoundedRect(all, Round, Round);
        outside.addRect(all);
        p.setCompositionMode(QPainter::CompositionMode_DestinationOut);
        p.fillPath(outside.subtracted(inside), Qt::black);
        p.setCompositionMode(QPainter::CompositionMode_SourceAtop);
        // As Breeze's outline.
        QColor line = palette().color(QPalette::WindowText);
        line.setAlphaF(0.2f);
        p.setPen(line);
        p.drawRoundedRect(all.adjusted(0.5, 0.5, -0.5, -0.5), Round - 0.5, Round - 0.5);
    }

    void mousePressEvent(QMouseEvent *e) override {
        if (e->button() == Qt::LeftButton)
            window()->windowHandle()->startSystemResize(m_edges);
    }

private:
    Qt::Edges m_edges;
};

// The buttons of one side, as KWin has them: I, A and X.
QString sides(bool left) {
    const QString file = QStandardPaths::locate(QStandardPaths::GenericConfigLocation, QStringLiteral("kwinrc"));
    if (file.isEmpty())
        return left ? QString() : QStringLiteral("IAX");
    QSettings s(file, QSettings::IniFormat);
    s.beginGroup(QStringLiteral("org.kde.kdecoration2"));
    QString out;
    for (const QChar c : s.value(left ? QStringLiteral("ButtonsOnLeft") : QStringLiteral("ButtonsOnRight"), left ? QString() : QStringLiteral("IAX")).toString())
        if (QStringLiteral("IAX").contains(c))
            out += c;
    return out;
}

bool isLarge(const QWidget *w) { return w->windowState() & (Qt::WindowMaximized | Qt::WindowFullScreen); }
} // namespace

QWidget *programIcon(QWidget *parent, bool besideTools) {
    auto *l = new QLabel(parent);
    l->setObjectName(QStringLiteral("program-icon"));
    const int size = shellship_program_icon(besideTools, ui::icon(), ui::line());
    l->setPixmap(parent->window()->windowIcon().pixmap(QSize(size, size), parent->devicePixelRatio()));
    l->setContentsMargins(ui::unit(), 0, ui::unit() / 2, 0);
    // The window is moved by it, as by the rest of the bar.
    l->setAttribute(Qt::WA_TransparentForMouseEvents);
    return l;
}

WindowTop::WindowTop(QMainWindow *window) : QObject(window), m_window(window) {
    const auto l = Qt::LeftEdge, r = Qt::RightEdge, t = Qt::TopEdge, b = Qt::BottomEdge;
    for (const Qt::Edges e : {Qt::Edges(l), Qt::Edges(r), Qt::Edges(t), Qt::Edges(b), l | t, r | t, l | b, r | b})
        m_edges << new Edge(e, window);
    window->installEventFilter(this);
    frame(false);
    stateChanged();
}

WindowTop::~WindowTop() {
    // The window shows itself again below, and there are no edges any more then.
    m_window->removeEventFilter(this);
    clear();
    qDeleteAll(m_edges);
    m_edges.clear();
    delete m_own;
    frame(true);
}

// With or without the frame of the desktop. A window that shows has to be made again for it.
void WindowTop::frame(bool on) {
    const bool shown = m_window->isVisible();
    const QRect place = m_window->geometry();
    const bool large = isLarge(m_window);
    m_window->setAttribute(Qt::WA_TranslucentBackground, !on);
    m_window->setAttribute(Qt::WA_NoSystemBackground, false);
    m_window->setWindowFlag(Qt::FramelessWindowHint, !on);
    if (shown) {
        if (!large)
            m_window->setGeometry(place);
        m_window->show();
    }
}

void WindowTop::clear() {
    for (const auto &w : std::as_const(m_made)) {
        if (!w)
            continue;
        // One of these may just have been pressed.
        w->hide();
        w->deleteLater();
    }
    m_made.clear();
    m_zoom.clear();
    if (m_menu) {
        m_menu->setCornerWidget(nullptr, Qt::TopLeftCorner);
        m_menu->setCornerWidget(nullptr, Qt::TopRightCorner);
    }
    if (m_bar) {
        m_bar->removeEventFilter(this);
        m_bar->setProperty("_kde_no_window_grab", QVariant());
    }
    m_bar = nullptr;
}

QWidget *WindowTop::buttons(bool left, QWidget *parent) {
    const QString which = sides(left);
    if (which.isEmpty() && !left)
        return nullptr;
    auto *box = new QWidget(parent);
    auto *row = new QHBoxLayout(box);
    row->setContentsMargins(left ? 0 : ui::unit(), 0, 0, 0);
    row->setSpacing(0);
    for (const QChar c : which) {
        auto *b = new QToolButton(box);
        b->setAutoRaise(true);
        b->setFocusPolicy(Qt::NoFocus);
        if (c == QLatin1Char('I')) {
            b->setIcon(QIcon::fromTheme(QStringLiteral("window-minimize")));
            b->setToolTip(tr("Minimize"));
            connect(b, &QToolButton::clicked, m_window, &QWidget::showMinimized);
        } else if (c == QLatin1Char('A')) {
            m_zoom << b;
            connect(b, &QToolButton::clicked, this, [this] { isLarge(m_window) ? m_window->showNormal() : m_window->showMaximized(); });
        } else {
            b->setIcon(QIcon::fromTheme(QStringLiteral("window-close")));
            b->setToolTip(tr("Close ShellShip"));
            connect(b, &QToolButton::clicked, m_window, &QWidget::close);
        }
        b->setAccessibleName(b->toolTip());
        row->addWidget(b, 0, Qt::AlignVCenter);
    }
    if (left)
        row->addWidget(programIcon(box, parent != m_menu), 0, Qt::AlignVCenter);
    m_made << box;
    return box;
}

void WindowTop::place(QMenuBar *menu, bool menuShown, QToolBar *tools, bool toolsShown) {
    clear();
    m_menu = menu;
    m_tools = tools;
    // A menu bar can be in a panel of the desktop instead.
    const bool byMenu = menuShown && !menu->isNativeMenuBar();
    const bool own = !byMenu && !toolsShown;
    if (own && !m_own) {
        m_own = new QToolBar(m_window);
        m_own->setObjectName(QStringLiteral("title-bar"));
        m_own->setMovable(false);
        m_own->setContextMenuPolicy(Qt::PreventContextMenu);
        m_window->addToolBar(Qt::TopToolBarArea, m_own);
    }
    if (m_own)
        m_own->setVisible(own);
    if (byMenu) {
        m_bar = menu;
        QWidget *left = buttons(true, menu);
        menu->setCornerWidget(left, Qt::TopLeftCorner);
        left->show();
        if (QWidget *b = buttons(false, menu)) {
            menu->setCornerWidget(b, Qt::TopRightCorner);
            b->show();
        }
    } else {
        QToolBar *bar = own ? m_own.data() : tools;
        m_bar = bar;
        if (own) {
            bar->clear();
            auto *title = new QLabel(m_window->windowTitle(), bar);
            title->setAlignment(Qt::AlignCenter);
            title->setSizePolicy(QSizePolicy::Expanding, QSizePolicy::Preferred);
            connect(m_window, &QWidget::windowTitleChanged, title, &QLabel::setText);
            bar->addWidget(title);
            m_made << title;
        }
        const QList<QAction *> all = bar->actions();
        bar->insertWidget(all.isEmpty() ? nullptr : all.first(), buttons(true, bar));
        if (QWidget *b = buttons(false, bar))
            BarEnd::of(bar)->add(b);
    }
    m_bar->installEventFilter(this);
    // Breeze would move the window by itself.
    m_bar->setProperty("_kde_no_window_grab", true);
    stateChanged();
}

void WindowTop::stateChanged() {
    const bool large = isLarge(m_window);
    for (const auto &b : std::as_const(m_zoom)) {
        if (!b)
            continue;
        b->setIcon(QIcon::fromTheme(large ? QStringLiteral("window-restore") : QStringLiteral("window-maximize")));
        b->setToolTip(large ? tr("Restore") : tr("Maximize"));
        b->setAccessibleName(b->toolTip());
    }
    for (QWidget *e : std::as_const(m_edges)) {
        static_cast<Edge *>(e)->place();
        e->setVisible(!large);
    }
}

bool WindowTop::eventFilter(QObject *watched, QEvent *event) {
    if (watched == m_window) {
        if (event->type() == QEvent::Resize || event->type() == QEvent::WindowStateChange || event->type() == QEvent::Show)
            stateChanged();
        else if (event->type() == QEvent::ChildAdded)
            for (QWidget *e : std::as_const(m_edges))
                e->raise();
        return false;
    }
    if (watched != m_bar)
        return false;
    auto *e = static_cast<QMouseEvent *>(event);
    switch (event->type()) {
    case QEvent::MouseButtonPress:
        // What is free of menus and buttons; an open menu closes first.
        m_down = e->button() == Qt::LeftButton && !(m_menu == watched && m_menu->actionAt(e->position().toPoint())) && !QApplication::activePopupWidget();
        m_pressed = e->globalPosition().toPoint();
        return false;
    case QEvent::MouseMove:
        if (m_down && (e->globalPosition().toPoint() - m_pressed).manhattanLength() >= QApplication::startDragDistance()) {
            m_down = false;
            m_window->windowHandle()->startSystemMove();
            return true;
        }
        return false;
    case QEvent::MouseButtonRelease:
        m_down = false;
        return false;
    case QEvent::MouseButtonDblClick:
        if (e->button() == Qt::LeftButton && !(m_menu == watched && m_menu->actionAt(e->position().toPoint()))) {
            m_down = false;
            isLarge(m_window) ? m_window->showNormal() : m_window->showMaximized();
            return true;
        }
        return false;
    default:
        return false;
    }
}
