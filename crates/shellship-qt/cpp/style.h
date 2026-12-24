// ShellShip's style: the desktop's (Breeze on Plasma) with a little more room in
// menus, and menu highlights in the highlight colour chosen in Settings
// (Breeze takes those from the desktop's colour scheme, not the palette).
#pragma once

#include <QColor>
#include <QProxyStyle>

// The icon size of a list with this row height (Settings, or a folder's own).
inline int rowIconSize(const QString &density) {
    return density == QLatin1String("compact") ? 16 : density == QLatin1String("large") ? 32 : 22;
}

class ShellShipStyle : public QProxyStyle {
public:
    using QProxyStyle::QProxyStyle;
    // The chosen highlight colour; invalid: the desktop's (Breeze draws it).
    static void setHighlight(const QColor &colour);
    // The tabs of the panes in a theme of ShellShip: the one in front, and the others. Invalid: as the desktop draws them.
    static void setTabs(const QColor &front, const QColor &others);

    QSize sizeFromContents(ContentsType type, const QStyleOption *option, const QSize &size, const QWidget *widget) const override;
    int styleHint(StyleHint hint, const QStyleOption *option, const QWidget *widget, QStyleHintReturn *data) const override;
    void drawControl(ControlElement element, const QStyleOption *option, QPainter *painter, const QWidget *widget) const override;
};
