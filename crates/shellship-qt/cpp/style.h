// ShellShip's style: the desktop's (Breeze on Plasma) with a little more room in
// menus, and menu highlights in the highlight colour chosen in Settings
// (Breeze takes those from the desktop's colour scheme, not the palette).
#pragma once

#include <QColor>
#include <QProxyStyle>

class ShellShipStyle : public QProxyStyle {
public:
    using QProxyStyle::QProxyStyle;
    // The chosen highlight colour; invalid: the desktop's (Breeze draws it).
    static void setHighlight(const QColor &colour);

    QSize sizeFromContents(ContentsType type, const QStyleOption *option, const QSize &size, const QWidget *widget) const override;
    void drawControl(ControlElement element, const QStyleOption *option, QPainter *painter, const QWidget *widget) const override;
};
