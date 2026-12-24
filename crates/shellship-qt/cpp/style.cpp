#include "style.h"

#include <QPainter>
#include <QAction>
#include <QMenu>
#include <QStyleOptionMenuItem>
#include <QStyleOptionTab>
#include <QTabBar>
#include <QWidget>

#include "layout.h"

namespace {
QColor chosen, frontTab, otherTab;
bool tabBar = true, tabTint = false;

// The tabs of a pane in a theme of ShellShip.
bool ours(const QWidget *tabs) { return tabs && frontTab.isValid() && tabs->property("used").isValid(); }

// What is drawn of the place of a tab.
QRect shape(const QRect &tab) { return tab.adjusted(1, 1, -1, -1); }

// The colour that the user gave the tab.
QColor ownColour(const QStyleOptionTab *tab, const QWidget *tabs) {
    const auto *bar = qobject_cast<const QTabBar *>(tabs);
    const QObject *view = bar ? bar->tabData(tab->tabIndex).value<QObject *>() : nullptr;
    return view ? view->property("colour").value<QColor>() : QColor();
}

constexpr qreal ROUND = 5, BAR = 4;

void drawColour(QPainter *painter, const QRectF &r, QColor colour, bool front) {
    painter->save();
    painter->setRenderHint(QPainter::Antialiasing);
    if (tabTint) {
        QColor fill = colour;
        fill.setAlphaF(front ? 0.24 : 0.14);
        painter->setPen(Qt::NoPen);
        painter->setBrush(fill);
        painter->drawRoundedRect(r, ROUND, ROUND);
    }
    if (tabBar) {
        // The left edge of a rounded shape as large as the tab.
        painter->setClipRect(QRectF(r.topLeft(), QSizeF(BAR, r.height())));
        painter->setPen(Qt::NoPen);
        painter->setBrush(colour);
        painter->drawRoundedRect(r, ROUND, ROUND);
    } else {
        painter->setPen(QPen(colour, 1));
        painter->setBrush(Qt::NoBrush);
        painter->drawRoundedRect(r.adjusted(0.5, 0.5, -0.5, -0.5), ROUND, ROUND);
    }
    painter->restore();
}

// The highlight of the button that closes a tab.
constexpr int CLOSE = 18;
}

void ShellShipStyle::setHighlight(const QColor &colour) { chosen = colour; }

void ShellShipStyle::setTabs(const QColor &front, const QColor &others) {
    frontTab = front;
    otherTab = others;
}

void ShellShipStyle::setTabColours(unsigned how) {
    tabBar = how & 1;
    tabTint = how & 2;
}

// Wider menu items, so a long label never runs into its submenu arrow or
// shortcut, and slightly taller rows.
QSize ShellShipStyle::sizeFromContents(ContentsType type, const QStyleOption *option, const QSize &size, const QWidget *widget) const {
    QSize s = QProxyStyle::sizeFromContents(type, option, size, widget);
    if (type == CT_MenuItem) {
        const auto *item = qstyleoption_cast<const QStyleOptionMenuItem *>(option);
        if (item && item->menuItemType != QStyleOptionMenuItem::Separator) {
            s.rwidth() += 24;
            s.rheight() += 4;
        }
    }
    return s;
}

int ShellShipStyle::pixelMetric(PixelMetric metric, const QStyleOption *option, const QWidget *widget) const {
    const bool close = metric == PM_TabCloseIndicatorWidth || metric == PM_TabCloseIndicatorHeight;
    return close && widget && ours(widget->parentWidget()) ? CLOSE : QProxyStyle::pixelMetric(metric, option, widget);
}

QRect ShellShipStyle::subElementRect(SubElement element, const QStyleOption *option, const QWidget *widget) const {
    const auto *tab = element == SE_TabBarTabRightButton && ours(widget) ? qstyleoption_cast<const QStyleOptionTab *>(option) : nullptr;
    if (!tab || tab->rightButtonSize.isEmpty())
        return QProxyStyle::subElementRect(element, option, widget);
    return visualRect(tab->direction, tab->rect, ui::atEnd(shape(tab->rect), tab->rightButtonSize.width()));
}

void ShellShipStyle::drawPrimitive(PrimitiveElement element, const QStyleOption *option, QPainter *painter, const QWidget *widget) const {
    if (element != PE_IndicatorTabClose || !widget || !ours(widget->parentWidget())) {
        QProxyStyle::drawPrimitive(element, option, painter, widget);
        return;
    }
    QColor ink = option->palette.color(QPalette::WindowText);
    painter->save();
    painter->setRenderHint(QPainter::Antialiasing);
    if (option->state & (State_Raised | State_Sunken)) {
        QColor fill = ink;
        fill.setAlphaF(option->state & State_Sunken ? 0.24 : 0.16);
        painter->setPen(Qt::NoPen);
        painter->setBrush(fill);
        painter->drawRoundedRect(option->rect, 3, 3);
    } else {
        ink.setAlphaF(0.75);
    }
    const QPointF c = QRectF(option->rect).center();
    painter->setPen(QPen(ink, 1.3, Qt::SolidLine, Qt::RoundCap));
    painter->drawLine(c + QPointF(-4, -4), c + QPointF(4, 4));
    painter->drawLine(c + QPointF(-4, 4), c + QPointF(4, -4));
    painter->restore();
}

QRect ShellShipStyle::tabShape(const QTabBar *bar, int tab) { return ours(bar) ? shape(bar->tabRect(tab)) : bar->tabRect(tab); }

int ShellShipStyle::styleHint(StyleHint hint, const QStyleOption *option, const QWidget *widget, QStyleHintReturn *data) const {
    // One that is too high scrolls, rather than having columns.
    return hint == SH_Menu_Scrollable ? 1 : QProxyStyle::styleHint(hint, option, widget, data);
}

namespace {
// Below an entry of All Connections: what shows its group. A heading has the room above its group, and draws its text itself.
void drawGroup(QPainter *painter, const QStyleOptionMenuItem &item, const QString &group, bool heading, bool first, bool last) {
    const QColor text = item.palette.color(QPalette::Active, QPalette::WindowText);
    const auto faint = [&text](float alpha) { QColor c = text; c.setAlphaF(alpha); return c; };
    const QRect line = item.rect.adjusted(4, heading ? ui::unit() : 0, -4, 0);
    painter->save();
    painter->setRenderHint(QPainter::Antialiasing);
    painter->setPen(Qt::NoPen);
    if (group == QLatin1String("blocks")) {
        // Each entry has its part of the block. The corners of the others are outside of it.
        painter->setClipRect(line);
        painter->setBrush(faint(0.07f));
        painter->drawRoundedRect(line.adjusted(0, first ? 0 : -8, 0, last ? 0 : 8), 4, 4);
    } else if (group == QLatin1String("shaded") && heading) {
        painter->setBrush(faint(0.1f));
        painter->drawRoundedRect(line, 4, 4);
    } else if (group == QLatin1String("tree") && !heading) {
        painter->fillRect(QStyle::visualRect(item.direction, item.rect, QRect(item.rect.left() + 4 + 2 * ui::unit(), item.rect.top(), 1, item.rect.height())), faint(0.35f));
    }
    if (heading) {
        QFont bold = item.font;
        bold.setWeight(QFont::DemiBold);
        painter->setFont(bold);
        painter->setPen(text);
        painter->drawText(line.adjusted(2 * ui::unit(), 0, -2 * ui::unit(), 0), Qt::AlignVCenter | Qt::TextHideMnemonic | Qt::TextSingleLine | (item.direction == Qt::RightToLeft ? Qt::AlignRight : Qt::AlignLeft), item.text);
    }
    painter->restore();
}
}

void ShellShipStyle::drawControl(ControlElement element, const QStyleOption *option, QPainter *painter, const QWidget *widget) const {
    // The tab of a pane: a bar above it in the pane that is used, and none in the other one (Breeze has one in both).
    const auto *tab = element == CE_TabBarTabShape ? qstyleoption_cast<const QStyleOptionTab *>(option) : nullptr;
    if (tab && ours(widget)) {
        // Buttons like the others, as round as they are. The line in the one in front says which pane is used.
        const bool front = tab->state & State_Selected;
        QRectF r = shape(tab->rect);
        painter->save();
        painter->setRenderHint(QPainter::Antialiasing);
        painter->setPen(Qt::NoPen);
        painter->setBrush(front ? frontTab : (tab->state & State_MouseOver) ? frontTab.darker(108) : otherTab);
        painter->drawRoundedRect(r, ROUND, ROUND);
        const QColor own = ownColour(tab, widget);
        if (own.isValid())
            drawColour(painter, r, own, front);
        const qreal bar = own.isValid() && tabBar ? BAR : 0;
        if (front && widget->property("used").toBool()) {
            painter->setBrush(tab->palette.color(QPalette::Active, QPalette::Highlight));
            painter->drawRoundedRect(QRectF(r.left() + bar + 6, r.top() + 2, r.width() - bar - 12, 2), 1, 1);
        }
        painter->restore();
        return;
    }
    if (tab && widget && widget->property("used").isValid()) {
        QStyleOptionTab plain(*tab);
        plain.palette.setColor(QPalette::Highlight, tab->palette.color(QPalette::Window));
        QProxyStyle::drawControl(element, &plain, painter, widget);
        if (const QColor own = ownColour(tab, widget); own.isValid())
            drawColour(painter, shape(tab->rect), own, tab->state & State_Selected);
        if ((tab->state & State_Selected) && widget->property("used").toBool())
            painter->fillRect(QRect(tab->rect.topLeft(), QSize(tab->rect.width(), 2)), tab->palette.color(QPalette::Active, QPalette::Highlight));
        return;
    }
    const bool menu = element == CE_MenuItem || element == CE_MenuBarItem;
    const auto *item = qstyleoption_cast<const QStyleOptionMenuItem *>(option);
    QStyleOptionMenuItem inside;
    if (const auto *in = element == CE_MenuItem && item ? qobject_cast<const QMenu *>(widget) : nullptr) {
        const QAction *a = in->actionAt(item->rect.center());
        const QString group = a ? a->property("group").toString() : QString();
        if (!group.isEmpty()) {
            const bool heading = a->property("heading").toBool();
            drawGroup(painter, *item, group, heading, a->property("first").toBool(), a->property("last").toBool());
            if (heading)
                return;
            if (group == QLatin1String("tree")) {
                inside = *item;
                inside.rect = visualRect(item->direction, item->rect, item->rect.adjusted(3 * ui::unit(), 0, 0, 0));
                option = item = &inside;
            }
        }
    }
    const bool hot = item && (option->state & State_Enabled) && (option->state & (State_Selected | State_Sunken)) &&
                     !(element == CE_MenuItem && item->menuItemType == QStyleOptionMenuItem::Separator);
    if (!menu || !chosen.isValid() || !hot) {
        QProxyStyle::drawControl(element, option, painter, widget);
        return;
    }
    // Breeze's look (a tinted, outlined rounded box) in the chosen colour,
    // then the item drawn as not highlighted on top of it.
    QStyleOptionMenuItem plain(*item);
    painter->save();
    painter->setRenderHint(QPainter::Antialiasing);
    QColor fill = chosen;
    fill.setAlphaF(0.25);
    painter->setPen(chosen);
    painter->setBrush(fill);
    const QRectF r = QRectF(option->rect).adjusted(element == CE_MenuItem ? 4.5 : 0.5, 0.5, element == CE_MenuItem ? -4.5 : -0.5, -0.5);
    painter->drawRoundedRect(r, 3, 3);
    painter->restore();
    plain.state &= ~(State_Selected | State_Sunken | State_HasFocus);
    QProxyStyle::drawControl(element, &plain, painter, widget);
}
