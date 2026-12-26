//! ShellShip's application, without a toolkit. It has the state of the window and everything that the user can do; a
//! version of the program (GTK, Qt, or the one that draws itself) gives it a [`Screen`] that draws the values of [`draw`]
//! and a [`System`] for what the desktop does, and tells it by the functions of [`user`] what the user has done.
//!
//! Everything else is private: a version cannot decide what its window says or does.

use std::ffi::OsString;
use std::rc::Rc;

use shellship_model::log::{self, Kind};
use shellship_model::settings::{self, Change};
use shellship_model::vfs::Location;
use shellship_model::{askpass, conn, jobs, keeping, theme};

mod act;
mod app;
mod bars;
pub mod draw;
mod failed;
mod files;
mod heard;
mod host;
mod list;
pub mod look;
pub mod menu;
mod pane;
mod rows;
pub mod screen;
mod sheet;
mod sheets;
pub mod system;
pub mod user;
pub mod words;

pub use act::all as actions;
pub use screen::{Metrics, Screen};
pub use shellship_model::exec::Executor;
pub use shellship_model::options::FrontEnd as Front;
pub use system::System;

use app::{App, JOBS, THEME, app};

static FRONT: std::sync::OnceLock<Front> = std::sync::OnceLock::new();

/// The version that runs. Some options are only for one of them.
#[must_use]
pub fn front() -> Front {
    FRONT.get().copied().unwrap_or(Front::Desktop)
}

pub(crate) fn qt() -> bool {
    front() == Front::Qt
}

/// The version for Windows and macOS. GTK and Qt share what a desktop of Linux wants.
pub(crate) fn desktop() -> bool {
    front() == Front::Desktop
}

/// The first one for the version with GTK, whose words and ways are GNOME's.
pub(crate) fn for_gtk<T>(this: T, others: T) -> T {
    if front() == Front::Gtk { this } else { others }
}

/// The program was started by ssh to ask for a password: answer, and end with this code. Call it before all others.
#[must_use]
pub fn answer_ssh() -> Option<i32> {
    askpass::client_main()
}

/// Settings beside the program, if it is on a stick. Call it before anything is read.
#[cfg(windows)]
pub fn become_portable() {
    shellship_core::private::become_portable();
}

/// The window with all that is in it, drawn once on `screen`. `open`: folders and addresses, each for a tab.
/// Nothing runs beside it before [`begin`]: that is also the way for pictures and tests.
pub fn start(screen: Rc<dyn Screen>, system: &'static dyn System, front: Front, executor: impl Executor + 'static, open: impl IntoIterator<Item = OsString>) {
    // The second window of a test is of the same version.
    let _ = FRONT.set(front);
    if qt() {
        theme::for_qt();
    }
    system::install(system);
    shellship_model::exec::install(executor);
    shellship_model::platform::install(host::Desk);
    settings::peek(shellship_model::fmt::apply);
    let a = App::start(screen);
    settings::listen(|c| {
        app().settings_changed(c);
        true
    });
    a.open(open.into_iter().filter_map(|o| place(&o)).collect());
    a.render();
}

/// These folders and addresses, each in a tab of the active pane: another start of the program gives them to this one.
pub fn open(all: impl IntoIterator<Item = OsString>) {
    for l in all.into_iter().filter_map(|o| place(&o)) {
        app().pane().open(l);
    }
}

/// The program of the version that the user or the desktop prefers to the one of GTK, if it is installed.
#[must_use]
pub fn preferred() -> Option<std::path::PathBuf> {
    use shellship_model::frontend::{FrontEnd, current};
    const QT: &str = "shellship-qt";
    let beside = || std::env::current_exe().ok()?.parent().map(|d| d.join(QT)).filter(|p| p.is_file());
    (current() == FrontEnd::Qt).then(|| beside().or_else(|| shellship_model::util::find_program(QT))).flatten()
}

fn place(text: &OsString) -> Option<Location> {
    Location::from_uri(&text.to_string_lossy()).or_else(|| std::path::absolute(text).ok().filter(|p| p.is_dir()).map(Location::Local))
}

/// What runs beside the window: the connections, the transfers and the log. Call it when the loop runs.
pub fn begin() {
    askpass::start(host::Questions, host::Store);
    conn::watch(|server, status| {
        app().connection_changed(server, status);
        true
    });
    jobs::listen(|| {
        app().change(JOBS);
        true
    });
    jobs::on_refresh(|folder| app().refresh(folder));
    jobs::watch_settings();
    log::start();
    for (kind, _) in Kind::ALL {
        log::follow(kind, move || {
            app().bottom.more_log(kind);
            true
        });
    }
    shellship_model::afterwards::listen(sheets::ended::done);
    if jobs::restore() > 0 {
        app().bottom.open(0);
    }
    keeping::start_all();
}

/// Draw what has changed. The answer to [`Screen::redraw`], once the event is over.
pub fn render() {
    app().render();
}

/// A picture of the window is about to be made: what has changed belongs in it.
pub fn ready() {
    app().ready();
}

/// The system is dark now, or light. Before [`start`] it only says so.
pub fn set_dark(dark: bool) {
    theme::set_system_dark(dark);
    if app::is_there() {
        app().change(THEME);
        app().settings_changed(Change::Theme);
    }
}

/// The parts by themselves. Only the tests and the pictures of every window use them.
#[cfg(feature = "shots")]
pub mod inside {
    macro_rules! parts {
        ($($name:ident),*) => {$(
            pub mod $name {
                pub use crate::$name::*;
            }
        )*};
    }
    parts!(act, app, bars, files, heard, host, list, pane, sheet, sheets);

    pub mod menu {
        use crate::menu::{self, GroupStyle, Item};

        pub fn open(items: Vec<Item>, at: (f32, f32), above: f32, width: f32) {
            menu::open(items, at, above, width);
        }
        pub fn open_live(source: impl Fn() -> Vec<Item> + 'static, at: (f32, f32), above: f32) {
            menu::open_live(source, at, above);
        }
        #[must_use]
        pub fn grouped(items: Vec<Item>) -> Vec<Item> {
            menu::in_groups(items, GroupStyle::now())
        }
    }
}
