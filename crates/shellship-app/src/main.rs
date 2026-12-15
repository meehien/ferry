//! ShellShip: dual-pane SFTP/SCP file manager.

mod favorites;
mod filetype;
mod prefs;
mod sample;
mod settings;
mod theme;
mod toolbar;
mod transfers;
mod window;

use adw::prelude::*;
use gtk::{gdk, gio, glib};

const APP_ID: &str = "io.github.meehien.ShellShip";

fn main() -> glib::ExitCode {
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
    });
    app.connect_activate(|app| {
        let window = window::build(app);
        window.present();
        // SHELLSHIP_OPEN=<action> opens e.g. "preferences" at start (screenshots, docs).
        if let Ok(action) = std::env::var("SHELLSHIP_OPEN") {
            glib::timeout_add_local_once(std::time::Duration::from_millis(400), move || {
                let _ = WidgetExt::activate_action(&window, &format!("win.{action}"), None);
            });
        }
    });
    app.run()
}
