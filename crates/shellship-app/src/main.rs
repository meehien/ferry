//! ShellShip for GNOME: the window that `shellship-ui` describes, drawn with GTK 4 and libadwaita. Nothing is decided here.

mod bars;
mod bottom;
mod cards;
mod decor;
mod form;
mod icons;
mod keyring;
mod layout;
mod list;
mod menu;
mod pane;
mod rows;
mod sheet;
mod side;
mod system;
mod theme;
mod tiles;
mod window;

use std::ffi::OsString;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use shellship_ui::look::{self, Change};
use shellship_ui::{Front, user, words};

use crate::window::Window;

const APP_ID: &str = "io.github.meehien.ShellShip";

fn main() -> glib::ExitCode {
    // Started by ssh to ask for a password: answer and exit, no window.
    if let Some(code) = shellship_ui::answer_ssh() {
        std::process::exit(code);
    }
    if let Some(other) = shellship_ui::preferred() {
        use std::os::unix::process::CommandExt;
        let e = std::process::Command::new(&other).args(std::env::args_os().skip(1)).exec();
        eprintln!("shellship: cannot start {}: {e}; using the GTK version", other.display());
    }
    glib::set_application_name("ShellShip");
    let app = adw::Application::builder().application_id(APP_ID).flags(gio::ApplicationFlags::HANDLES_OPEN).build();
    app.connect_startup(|_| startup());
    app.connect_activate(|app| {
        let w = open(app, Vec::new());
        // An action at the start, for pictures.
        if let Ok(action) = std::env::var("SHELLSHIP_OPEN")
            && !action.is_empty()
        {
            glib::timeout_add_local_once(Duration::from_millis(400), move || {
                let _ = WidgetExt::activate_action(&w.win, &format!("win.{action}"), None);
            });
        }
    });
    // Folders and addresses in a shell, Open With, or by D-Bus: a tab for each.
    app.connect_open(|app, files, _| {
        open(app, files.iter().map(|f| f.path().map_or_else(|| f.uri().as_str().into(), Into::into)).collect());
    });

    // Reachable by D-Bus: gapplication action io.github.meehien.ShellShip open-location "'sftp://host/srv'"
    let connect = gio::SimpleAction::new("connect", None);
    let a = app.clone();
    connect.connect_activate(move |_, _| {
        open(&a, Vec::new());
        user::run("connect");
    });
    app.add_action(&connect);
    let location = gio::SimpleAction::new("open-location", Some(glib::VariantTy::STRING));
    let a = app.clone();
    location.connect_activate(move |_, v| {
        open(&a, v.and_then(|v| v.str()).map(OsString::from).into_iter().collect());
    });
    app.add_action(&location);

    app.add_main_option("connect", glib::Char::from(b'k'), glib::OptionFlags::NONE, glib::OptionArg::None, words::CONNECT_HELP, None);
    app.connect_handle_local_options(|app, options| {
        if !options.contains("connect") {
            return std::ops::ControlFlow::Continue(());
        }
        if app.register(gio::Cancellable::NONE).is_ok() {
            app.activate_action("connect", None);
        }
        std::ops::ControlFlow::Break(glib::ExitCode::SUCCESS)
    });
    app.run()
}

fn startup() {
    gio::resources_register_include!("shellship.gresource").expect("bundled resources");
    let display = gdk::Display::default().expect("a display");
    gtk::IconTheme::for_display(&display).add_resource_path("/io/github/meehien/ShellShip/icons");
    let css = gtk::CssProvider::new();
    css.load_from_string(include_str!("style.css"));
    gtk::style_context_add_provider_for_display(&display, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    gtk::Window::set_default_icon_name(APP_ID);
    decor::install(&display);
    menu::install_popover_fixes();
    layout::follow_font();
    theme::follow_system();
}

/// The window, made on first use, with these in tabs.
fn open(app: &adw::Application, places: Vec<OsString>) -> Rc<Window> {
    if let Some(w) = window::there() {
        shellship_ui::open(places);
        w.win.present();
        return w;
    }
    let w = Window::start(app);
    shellship_ui::start(w.clone(), &system::Desktop, Front::Gtk, system::Loop, places);
    shellship_ui::begin();
    look::listen(|c| match c {
        Change::Toolbar | Change::Keys => {
            if let Some(w) = window::there() {
                w.bars.forget();
            }
        }
    });
    w.win.present();
    w
}
