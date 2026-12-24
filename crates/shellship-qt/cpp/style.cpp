#include "style.h"

#include <QPainter>
#include <QStyleOptionMenuItem>
#include <QStyleOptionTab>
#include <QWidget>

namespace {
QColor chosen, frontTab, otherTab;
}

void ShellShipStyle::setHighlight(const QColor &colour) { chosen = colour; }

void ShellShipStyle::setTabs(const QColor &front, const QColor &others) {
    frontTab = front;
    otherTab = others;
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

int ShellShipStyle::styleHint(StyleHint hint, const QStyleOption *option, const QWidget *widget, QStyleHintReturn *data) const {
    // One that is too high scrolls, rather than having columns.
    return hint == SH_Menu_Scrollable ? 1 : QProxyStyle::styleHint(hint, option, widget, data);
}

void ShellShipStyle::drawControl(ControlElement element, const QStyleOption *option, QPainter *painter, const QWidget *widget) const {
    // The tab of a pane: a bar above it in the pane that is used, and none in the other one (Breeze has one in both).
    const auto *tab = element == CE_TabBarTabShape ? qstyleoption_cast<const QStyleOptionTab *>(option) : nullptr;
    if (tab && widget && widget->property("used").isValid() && frontTab.isValid()) {
        // Buttons like the others, as round as they are. The line in the one in front says which pane is used.
        const bool front = tab->state & State_Selected;
        QRectF r = QRectF(tab->rect).adjusted(1, 1, -1, -2);
        painter->save();
        painter->setRenderHint(QPainter::Antialiasing);
        painter->setPen(Qt::NoPen);
        painter->setBrush(front ? frontTab : (tab->state & State_MouseOver) ? frontTab.darker(108) : otherTab);
        painter->drawRoundedRect(r, 5, 5);
        if (front && widget->property("used").toBool()) {
            painter->setBrush(tab->palette.color(QPalette::Active, QPalette::Highlight));
            painter->drawRoundedRect(QRectF(r.left() + 6, r.top() + 2, r.width() - 12, 2), 1, 1);
        }
        painter->restore();
        return;
    }
    if (tab && widget && widget->property("used").isValid()) {
        QStyleOptionTab plain(*tab);
        plain.palette.setColor(QPalette::Highlight, tab->palette.color(QPalette::Window));
        QProxyStyle::drawControl(element, &plain, painter, widget);
        if ((tab->state & State_Selected) && widget->property("used").toBool())
            painter->fillRect(QRect(tab->rect.topLeft(), QSize(tab->rect.width(), 2)), tab->palette.color(QPalette::Active, QPalette::Highlight));
        return;
    }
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
