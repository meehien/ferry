# Windows: measures, names and texts

All windows follow the same rules, so that they look alike and nothing is cut off with another font or on a small screen.

## Measures

- The table in `crates/shellship-model/src/ui/layout.rs` has the size of every window in characters and lines of the font. A window is never larger than 90 % of the screen, and one without a height is as high as its content.
- One unit is a third of a line (6 pixels with a usual font). It is the space between things that belong together, and two units separate groups.
- The versions add only the size of their font: `layout.rs` in `shellship-app`, `layout.h` in `shellship-qt`. A window has no pixel sizes of its own.
- Each version has one general window that draws all of them: `sheet.rs` in `shellship-app`, `sheet.cpp` in `shellship-qt`, and `ui/sheet.slint` in `shellship-desktop`, which draws them inside the main window. Their content is in `shellship-ui/src/sheets/`.
- All fields of a form have the same width and end at the same edge. Buttons are where the desktop has them: in the title bar in the GTK version, at the bottom right in the Qt version and on Windows and macOS.

## Buttons in a line

Tabs, fields, titles and the entries of menus can have small buttons (close, clear, edit, pin). One rule places all of them:

1. The picture is in the middle of the button, i.e. of what lights up under the pointer.
2. The button is in the middle of the height of its line, with 3 pixels or more above and below it. So it never touches a line or a frame.
3. The last button is as far from the end of the line as from its top and bottom: `gap = (height of the line - size of the button) / 2`, on all three sides.
4. Buttons side by side have the same size, and at least 2 pixels between them.

Nobody calculates this for a window. `LineButton` in `ui/widgets.slint` is a square as high as its line with the button in the middle, and `ui::atEnd()` in `layout.h` does the same for Qt. GTK has it in `style.css`, except for the lines of libadwaita, which have their own distance at the end. The checks below measure every button that is shown.

## Names and menus

`crates/shellship-model/src/ui/actions.rs` has the name, the keys and the menus of each action, for all front ends. What is used every day is in the menu itself, the rest is in a submenu.

`toolbar.rs` beside it has the items of the toolbar and `icons.rs` their icons, which are drawn as lines in the colour of the text at any size. `scripts/icons/` makes `icons.rs`, and `signs.rs` has the ones that a connection can get, below the names of their groups. `options.rs` has every option with its page, and says which front ends have it.

## Texts

- A window does not explain what its names already say.
- An example goes into the empty field.
- What nobody can guess (e.g. that an option needs a program on the server) goes into a small sign behind the name. The text appears when the pointer is on it.
- An empty list says so in a few words.
- Questions and warnings say what is going to happen.

## Where things are

`crates/shellship-model/src/ui/arrange.rs` says where the parts of the window are, for all front ends. Each of them asks there and only draws the parts with its own widgets. The checks below measure the result.

- ☰ is at the end of the toolbar, also while there is a menu bar. The title bar has it when the toolbar is hidden.
- The icon of the program is as large as the icons beside it, or as the text in the menu bar.
- The line between two columns of a list is the right edge of the column on its left. It stays below the pointer, and the column on its right gives the room.
- "+" is beside the last tab. When the tabs need all the room, it is at the end of the row.

## When there is no room

- A text of more than one line goes on in the next one. Only what is in a column, a list or a title is shortened.
- The toolbar shows only icons when its texts do not fit, and what is left goes into a menu at its end. ☰ is always the last one, before the buttons of the window.
- What closes a window, a tab or a panel is where the system has it: on the left on macOS (the windows inside the main one have its round buttons too), and on the right on Windows and Linux.
- A tab is as high and as round as the other buttons, with the line of the pane in use inside it. The tabs of a pane share its whole width in the flat theme. In the other themes each is as wide as its name. A switch in the settings changes that for any theme (`theme::wide_tabs`).
- The path loses its first folders. They are in a menu in front of it.
- The last columns of a list go first, never the name.

## The check of the Slint version

`crates/shellship-desktop/tests/layout.rs` shows every window, menu and page of the settings at eight sizes and scales of the screen, without a display. It fails when a text is cut, when texts or buttons lie over each other or outside of their place, when a button is smaller than 24 pixels, and when one breaks the rule above. A new window needs a line in `scenes()` in `src/stage.rs`.

    cargo test --release -p shellship-desktop --features shots --test layout

[testing.md](testing.md) has the other tests and the one command for all of them.

`shellship-shots` makes a picture of each of them: `cargo run --release -p shellship-desktop --features shots --bin shellship-shots -- FOLDER [scale] [width] [height] [name]`.

## The check of the GTK and Qt versions

The two programs in `scripts/layout-check` are loaded into ShellShip and look at every window that is shown. They write down text that is cut, things that overlap or are outside of their place, buttons that are too small or break the rule above, and edges that are nearly aligned.

    gcc -shared -fPIC -o gtk.so scripts/layout-check/gtk.c $(pkg-config --cflags --libs libadwaita-1)
    LAYOUT_CHECK=/tmp/layout.txt LD_PRELOAD=$PWD/gtk.so shellship

    g++ -std=c++20 -shared -fPIC -o qt.so scripts/layout-check/qt.cpp $(pkg-config --cflags --libs Qt6Widgets)
    LAYOUT_CHECK=/tmp/layout.txt LD_PRELOAD=$PWD/qt.so shellship-qt

Open all windows, once with a larger font and once on a small screen. Each line of the file is a window, what is wrong and where. The lines with `measured` are the buttons that were compared with the rule above, so an empty list is no success.
