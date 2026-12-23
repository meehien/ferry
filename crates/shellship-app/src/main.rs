//! ShellShip: dual-pane SFTP/SCP file manager.

mod actions;
mod askpass;
mod platform;
mod edit;
mod checksums;
mod commands;
mod connect;
mod decor;
mod favorites;
mod fileops;
mod filetype;
mod icons;
mod info;
mod keyring;
mod keysui;
mod layout;
mod logwin;
mod menus;
mod optrows;
mod pane;
mod prefs;
mod preview;
mod quickopen;
mod serverinfo;
mod shortcuts;
mod sidebar;
mod theme;
mod toolbar;
mod toolwin;
mod transfers;
mod viewoptions;
mod window;
mod workspaces;

// The toolkit-free model, under the names the app has always used.
use shellship_model::{conn, fmt, jobs, keys, rt, settings, sshconfig, tags, terminal, vfs};

use adw::prelude::*;
use gtk::{gdk, gio, glib};

const APP_ID: &str = "io.github.meehien.ShellShip";

fn main() -> glib::ExitCode {
    // Started by ssh as its askpass program: answer and exit, no window.
    if let Some(code) = askpass::client_main() {
        std::process::exit(code);
    }
    shellship_core::renamed::take_over();
    // On Plasma and LXQt (or when chosen), the Qt front end, if installed.
    if shellship_model::frontend::current() == shellship_model::frontend::FrontEnd::Qt {
        hand_over_to_qt();
    }
    platform::install();
    let app = adw::Application::builder().application_id(APP_ID).flags(gio::ApplicationFlags::HANDLES_OPEN).build();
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
        // Window buttons like the desktop's (Breeze on KDE).
        decor::install(&display);
        // Popovers without the pointing arrow, always as large as their content.
        menus::install_popover_fixes();
        layout::follow_font();
        settings::listen(|change| {
            if change == settings::Change::Theme {
                theme::apply();
            }
            true
        });
        askpass::start();
        jobs::watch_settings();
        shellship_model::log::start();
        jobs::restore();
        shellship_model::keeping::start_all();
    });
    app.connect_activate(|app| {
        let window = main_window(app);
        // SHELLSHIP_OPEN=<action> opens e.g. "preferences" at start (screenshots, docs).
        if let Ok(action) = std::env::var("SHELLSHIP_OPEN")
            && !action.is_empty()
        {
            glib::timeout_add_local_once(std::time::Duration::from_millis(400), move || {
                let _ = WidgetExt::activate_action(&window, &format!("win.{action}"), None);
            });
        }
    });
    // `shellship PATH|URI…`, Open With, the D-Bus Open method: a tab for each.
    app.connect_open(|app, files, _| {
        let window = main_window(app);
        for f in files {
            let loc = f.path().filter(|_| f.uri_scheme().as_deref() == Some("file")).map(vfs::Location::Local).or_else(|| vfs::Location::from_uri(&f.uri()));
            match loc {
                Some(l) => window::open_location(&window, l),
                None => eprintln!("shellship: can't open {}", f.uri()),
            }
        }
    });

    // App actions, reachable over D-Bus (org.freedesktop.Application.ActivateAction),
    // e.g.: gapplication action io.github.meehien.ShellShip open-location "'sftp://host/srv'"
    let connect = gio::SimpleAction::new("connect", None);
    let a = app.clone();
    connect.connect_activate(move |_, _| {
        let w = main_window(&a);
        let _ = WidgetExt::activate_action(&w, "win.connect", None);
    });
    app.add_action(&connect);
    let open = gio::SimpleAction::new("open-location", Some(glib::VariantTy::STRING));
    let a = app.clone();
    open.connect_activate(move |_, v| {
        let w = main_window(&a);
        if let Some(l) = v.and_then(|v| v.str()).and_then(vfs::Location::from_uri) {
            window::open_location(&w, l);
        }
    });
    app.add_action(&open);

    app.add_main_option("connect", glib::Char::from(b'k'), glib::OptionFlags::NONE, glib::OptionArg::None, "Open the Connect to Server dialog", None);
    app.connect_handle_local_options(|app, opts| {
        if opts.contains("connect") {
            if app.register(None::<&gio::Cancellable>).is_ok() {
                app.activate_action("connect", None);
            }
            return std::ops::ControlFlow::Break(glib::ExitCode::SUCCESS);
        }
        std::ops::ControlFlow::Continue(())
    });
    app.run()
}

/// The window, created on first use.
fn main_window(app: &adw::Application) -> adw::ApplicationWindow {
    if let Some(w) = app.active_window().and_downcast::<adw::ApplicationWindow>() {
        w.present();
        return w;
    }
    let w = window::build(app);
    w.present();
    w
}

/// Replace this process with `shellship-qt` (next to this binary, or in PATH),
/// with the same arguments. Returns only if it is not installed or fails to start.
fn hand_over_to_qt() {
    use std::os::unix::process::CommandExt;
    let beside = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("shellship-qt"))).filter(|p| p.is_file());
    let Some(qt) = beside.or_else(|| shellship_model::util::find_program("shellship-qt")) else { return };
    let err = std::process::Command::new(&qt).args(std::env::args_os().skip(1)).exec();
    eprintln!("shellship: cannot start {}: {err}; using the GTK front end", qt.display());
}
