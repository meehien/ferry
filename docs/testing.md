# Tests

`scripts/check.sh` checks ShellShip after a change and says PASS or FAIL for each part. It runs in the dev container (`docker/Dockerfile`), or on any Linux with Rust and the libraries of the front ends.

    scripts/check.sh static    # only from the source: seconds
    scripts/check.sh           # also the unit tests and everything in the window: about a minute
    scripts/check.sh all       # as root in the container, also the GTK and Qt versions and the security check: 15 minutes

What can be said from the source alone is checked there, because this is exact, takes less than a second and needs no window. The window is only started for what depends on how things are drawn or on what the program does when something is pressed.

## From the source

| Rule | Test |
|---|---|
| Each callback of the Slint interface is used, and the program answers it; each property is read | `shellship-desktop/tests/interface.rs` |
| What can be clicked has a role, a name and an action for the keyboard and screen readers, and says when it is off | the same |
| A text is a `Label`, a field is a `Field`, colors come from the theme, a button without a text has a hover text, and only what is about time has a timer | the same |
| A version only draws: it does not use the engine or the model, has no words of its own, and answers each kind by itself | `shellship-ui/tests/architecture.rs` |
| All functions between C++ and Rust in the Qt version are called | `shellship-model/tests/from_source.rs` |
| The styles of the GTK version exist and are used | the same |
| The texts for the user have one spelling, in all front ends | the same |
| All versions have the same options, and all actions are done | `shellship-model/tests/same_in_all_front_ends.rs` |
| Code that needs a security review was reviewed | `scripts/security-check.sh reviewed` |

The Slint files are read with the parser of Slint, so that the test sees the same elements as the compiler does. If something has to be different from a rule, it is in a list at the top of the test together with the reason.

## The window

These tests start the interface of Windows and macOS without a display (`src/stage.rs`).

- `everything.rs` presses everything there is. It goes through all scenes with a wide and a narrow window, finds each button, field, switch, tab and row by itself, and presses it. The press has to reach the program and it also has to change the picture, because a button without an effect is a fault as well. The same test does every action of `actions.rs`, looks at the layout of what opens, and types every shortcut. At the end each callback of the interface has to have been used by somebody.
- `layout.rs` looks at all scenes at eight sizes, on screens with a scale from 100 to 200 %, with the rules that are in [layout.md](layout.md). A window that goes to a screen with another scale has to look as one that was opened there.
- `reference.rs` compares every window with `tests/reference.txt`: each text and each control with its state, place and size. A change that is wanted is accepted with `ACCEPT=1`, and the commit shows it.
- `letters.rs` checks that Windows and macOS draw the letters themselves. It runs only on these systems.
- `clicks.rs` checks what comes of the pointer and the keys, e.g. where a file or a tab is after it was dragged.

Something new is found without a line in a test if it is in a scene or behind an action. A window that opens in another way needs a line in `scenes()` of `src/stage.rs`, and if this is forgotten the new callback is reported as one that nothing has used.

The test `a_part` of `everything.rs` looks into one scene, with the name of the scene in `PART` and a part of the name of an element in `ONLY`, e.g. `PART=connections ONLY=Duplicate`. It has to be started with the arguments `--ignored --nocapture`, since it is only a part of the other test.

## The GTK and Qt versions

`scripts/reference.sh gtk|qt PROGRAM` opens every window and compares it with `scripts/reference/`, as `reference.rs` does for Windows and macOS. With `accept` at the end the present windows are the new reference.

`scripts/press-everything.sh gtk|qt PROGRAM` starts the program on a display of its own. The two libraries of `scripts/layout-check` are loaded into it, do every action and press everything in the main window and in each window that opens. They also look at the layout of these windows, and say if nothing listens to a button. A crash is reported with the last thing that was pressed.

The program really deletes and moves files, and it can go to any folder. Therefore it has to be started as root in the container and runs as the user nobody, who cannot change anything except its own temporary home folder. The test fails if a file was changed somewhere else.

## What is not checked here

- In the GTK and Qt versions the test does not know whether a press has changed something in the picture, as it does in the version for Windows and macOS.
- What the system does itself is left out, i.e. its file dialogs, its title bar and the clipboard. There are real mouse events for macOS in `examples/on-the-mac.rs`, which has to be started on a Mac.
- `scripts/test-integration.sh` and [security.md](security.md) have the tests with servers, because these need a container with several kinds of them.
