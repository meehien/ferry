# How ShellShip is made

ShellShip has one application and three versions of its window: GTK, Qt (for Plasma), and Slint (for Windows and macOS). The application is written once in Rust, so that a version only has to draw what the application gives it and to say what the user has done.

| Crate | What it has |
|---|---|
| `shellship-core` | The engine: ssh, transfers, keys |
| `shellship-model` | Settings, connections, the queue, and in `src/ui/` the definitions of the interface |
| `shellship-ui` | The application: what each window shows and what happens when something is pressed |
| `shellship-app`, `shellship-qt`, `shellship-desktop` | The versions for GTK, Qt, and Windows with macOS |

All of this is compiled into one program. There is no language of our own and nothing is interpreted when the program runs, because a definition is only a Rust function that returns a value (e.g. the entries of a menu).

## Where to change something

| What | Where |
|---|---|
| The name, the keys or the menu of an action, or the order of a menu | `shellship-model/src/ui/actions.rs` |
| An option in the settings or of a connection | `shellship-model/src/ui/options.rs`, `shellship-model/src/sites.rs` |
| The items of the toolbar, where the parts of the window are, the size of a window | `toolbar.rs`, `arrange.rs` and `layout.rs` in the same folder |
| Colors and icons | `theme.rs`, `icons.rs` and `signs.rs` in the same folder |
| Where a window is, i.e. beside the main one or inside it | `Stand` in `shellship-ui/src/draw.rs`: the kind of a window decides this, and a window can only choose its kind |
| What a window shows and does | `shellship-ui/src/sheets/`, one file for each kind of window |
| What a click or a key does | `shellship-ui/src/act.rs` for actions, `user.rs` for everything else |
| A word that a version draws by itself, e.g. the hover text of the button for a new tab | `shellship-ui/src/words.rs` |

A change there is in all versions after the next build. The reference of all windows shows what has changed (see below), so it has to be accepted in the same commit.

A new kind of row or button is the only thing that needs code in each version. It is a new entry of an enum in `shellship-ui/src/draw.rs`, therefore no version compiles after this until it draws the new kind.

## How a version is connected

`Screen` (`shellship-ui/src/screen.rs`) is what a version has to be able to draw: the panes, the bars, the windows inside or beside the main one, and menus. Each function gets a value from `draw.rs`, and it is only called when its part has changed. Long lists are asked for one row at a time, so that only the rows which are seen have to be made.

`System` (`system.rs`) is what the desktop or the operating system does in its own way: the trash, the clipboard, passwords, file dialogs and dragging files to other programs. Slint also leaves the drawing of letters to the system.

`user.rs` has one function for each thing that the user can do, and a version calls these functions and nothing else.

The Qt version is written in C++, therefore `cbindgen` makes its header from the Rust code during the build. A change on one side is an error on the other because of this.

## Where the versions are different

Some things are different on purpose, e.g. the buttons that close a window are on the left on macOS. Such a difference is a condition in the shared crates and has its reason beside it, because a version should not decide this by itself. To find all of them one can search `shellship-ui` for `front()` and the functions in `lib.rs` that use it.

## What makes sure that it stays like this

Nobody has to remember these rules, because each of them is checked by one of the following:

- **The compiler:** a version does not have the engine or the model among its dependencies, so it cannot use them. The values of `draw.rs` can only be made by `shellship-ui`, because they have no public constructor.
- **`shellship-ui/tests/architecture.rs`** refuses a version that depends on more than `shellship-ui`, has words of its own, or has one answer for several kinds that it does not know.
- **The reference** has every window of all versions with each text and control, its state, place and size. The tests open all windows again and compare them with it. `tests/reference.rs` does this for Windows and macOS, and `scripts/reference.sh` for GTK and Qt.
- **`scripts/checked.sh`** remembers which state of the code has passed all checks. The hook in `scripts/hooks` refuses to push anything else to `main`, and nothing else is packaged or installed.
