//! ShellShip: dual-pane SFTP/SCP file manager.

mod askpass;
mod conn;
mod edit;
mod connect;
mod encoding;
mod favorites;
mod fileops;
mod filetype;
mod fmt;
mod info;
mod jobs;
mod keyring;
mod keys;
mod keysui;
mod pane;
mod prefs;
mod preview;
mod quickopen;
mod rt;
mod settings;
mod sync;
mod tags;
mod sidebar;
mod sshconfig;
mod terminal;
mod theme;
mod toolbar;
mod transfers;
mod vfs;
mod window;
mod workspaces;

use adw::prelude::*;
use gtk::{gdk, gio, glib};

const APP_ID: &str = "io.github.meehien.ShellShip";

fn main() -> glib::ExitCode {
    // Started by ssh as its askpass program: answer and exit, no window.
    if let Some(code) = askpass::client_main() {
        std::process::exit(code);
    }
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_startup(|_| {
        gio::resources_register_include!("shellship.gresource").expect("bundled resources");
        let display = gdk::Display::default().expect("a display");
        // ShellShip's own action icons, consistent on every icon theme.
        gtk::IconTheme::for_display(&display).add_resource_path("/io/github/meehien/ShellShip/icons");
        let css = gtk::CssProvider::new();
        css.load_from_string(include_str!("style.css"));
        gtk::style_context_add_provider_for_display(&display, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        // The user's theme (ShellShip Dark by default) on top, applied live on changes.
        theme::apply();
        theme::watch_system();
        settings::listen(|change| {
            if change == settings::Change::Theme {
                theme::apply();
            }
            true
        });
        askpass::start();
        jobs::watch_settings();
    });
    app.connect_activate(|app| {
        let window = window::build(app);
        window.present();
        // SHELLSHIP_OPEN=<action> opens e.g. "preferences" at start (screenshots, docs).
        if let Ok(action) = std::env::var("SHELLSHIP_OPEN")
            && !action.is_empty() {
                glib::timeout_add_local_once(std::time::Duration::from_millis(400), move || {
                    let _ = WidgetExt::activate_action(&window, &format!("win.{action}"), None);
                });
            }
    });
    app.run()
}
