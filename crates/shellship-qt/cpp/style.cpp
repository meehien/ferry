#include "style.h"

#include <QPainter>
#include <QStyleOptionMenuItem>

namespace {
QColor chosen;
}

void ShellShipStyle::setHighlight(const QColor &colour) { chosen = colour; }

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

void ShellShipStyle::drawControl(ControlElement element, const QStyleOption *option, QPainter *painter, const QWidget *widget) const {
    const bool menu = element == CE_MenuItem || element == CE_MenuBarItem;
    const auto *item = qstyleoption_cast<const QStyleOptionMenuItem *>(option);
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
