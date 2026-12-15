//! ShellShip: dual-pane SFTP/SCP file manager.

mod filetype;
mod sample;
mod transfers;
mod window;

use adw::prelude::*;
use gtk::{gdk, gio, glib};

const APP_ID: &str = "io.github.meehien.ShellShip";

fn main() -> glib::ExitCode {
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_startup(|_| {
        // Dark by default; a setting will offer "follow system" and light.
        adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);
        gio::resources_register_include!("shellship.gresource").expect("bundled resources");
        let display = gdk::Display::default().expect("a display");
        // ShellShip's own action icons, consistent on every icon theme.
        gtk::IconTheme::for_display(&display).add_resource_path("/io/github/meehien/ShellShip/icons");
        let css = gtk::CssProvider::new();
        css.load_from_string(include_str!("style.css"));
        gtk::style_context_add_provider_for_display(
            &display,
            &css,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    });
    app.connect_activate(|app| window::build(app).present());
    app.run()
}
