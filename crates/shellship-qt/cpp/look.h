// What ShellShip draws in colours of its own: the theme chosen in Settings (none:
// all is as the desktop has it) and the icons of the toolbar.
#pragma once

#include <QColor>
#include <QIcon>

namespace bridge {
struct Colour;
struct Theme;
} // namespace bridge

namespace look {

struct Colours {
    QColor window, text, list, toolbar, sidebar, popover, accent, accentText, onAccent, zebra, secondary, bar, line, otherSelection, tab, folder;
};

// The theme, or the desktop's colours with the highlight colour from Settings.
void apply(const bridge::Theme &theme);
// A colour of the theme, or `other` without one.
QColor colour(QColor Colours::*part, const QColor &other);
// Null: an invalid one.
QColor colour(const bridge::Colour *c);
// Folders, in the colour of the theme.
QIcon folder();
// The picture of a file, a place or a connection: ShellShip's lines in this colour (invalid: that of the text), or the
// desktop's icon.
QIcon named(const QString &name, const QColor &colour = QColor());
// A spot of this colour.
QIcon dot(const QColor &colour);
// What an action does (its name, or that of what a menu opens): the desktop's icon for it.
QIcon action(const QString &id);
// What a button does: the desktop's icon for it.
QIcon button(const QString &name);
// An icon of the toolbar: ShellShip's, or the desktop's one for it.
QIcon tool(const QString &name);

} // namespace look
