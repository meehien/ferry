# Windows: measures, names and texts

All windows follow the same rules, so that they look alike and nothing is cut off with another font or on a small screen.

## Measures

- The table in `crates/shellship-model/src/layout.rs` has the size of every window in characters and lines of the font. A window is never larger than 90 % of the screen, and one without a height is as high as its content.
- One unit is a third of a line (6 pixels with a usual font). It is the space between things that belong together, and two units separate groups.
- The front ends add only the size of their font: `layout.rs` in `shellship-app`, `layout.h` in `shellship-qt`. A window has no pixel sizes of its own.
- All fields of a form have the same width and end at the same edge. Buttons are where the desktop has them: in the title bar in the GTK version, at the bottom right in the Qt version.

## Names and menus

`crates/shellship-model/src/actions.rs` has the name, the keys and the menus of each action, for all front ends. What is used every day is in the menu itself, the rest is in a submenu.

## Texts

- A window does not explain what its names already say.
- An example goes into the empty field.
- What nobody can guess (e.g. that an option needs a program on the server) goes into a small sign behind the name. The text appears when the pointer is on it.
- An empty list says so in a few words.
- Questions and warnings say what is going to happen.

## The check

The two programs in `scripts/layout-check` are loaded into ShellShip and look at every window that is shown. They write down text that is cut, things that overlap or are outside of their place, buttons that are too small, and edges that are nearly aligned.

    gcc -shared -fPIC -o gtk.so scripts/layout-check/gtk.c $(pkg-config --cflags --libs libadwaita-1)
    LAYOUT_CHECK=/tmp/layout.txt LD_PRELOAD=$PWD/gtk.so shellship

    g++ -std=c++20 -shared -fPIC -o qt.so scripts/layout-check/qt.cpp $(pkg-config --cflags --libs Qt6Widgets)
    LAYOUT_CHECK=/tmp/layout.txt LD_PRELOAD=$PWD/qt.so shellship-qt

Open all windows, once with a larger font and once on a small screen. Each line of the file is a window, what is wrong and where.
