// What ShellShip draws in colours of its own: the theme chosen in Settings (none:
// all is as the desktop has it) and the icons of the toolbar.
#pragma once

#include <QColor>
#include <QIcon>

namespace look {

// The theme, or the desktop's colours with the highlight colour from Settings.
void apply();
// A colour of the theme (theme.rs: "bars", "lines", …), or `other` without one.
QColor colour(const char *key, const QColor &other);
// Folders, in the colour of the theme.
QIcon folder();
// An icon by the name that Rust gives: "sign:<name in icons.rs>:<colour>" is one that the user can choose (without a
// colour it has that of the text), others are the desktop's.
QIcon named(const QString &name);
// An icon of the toolbar by its name in icons.rs: ShellShip's, or the desktop's one for it.
QIcon tool(const QByteArray &name);

} // namespace look
