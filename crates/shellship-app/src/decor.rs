//! Window buttons that match the desktop. GTK draws them itself (client-side
//! decorations), and libadwaita draws GNOME's circled buttons everywhere. On
//! KDE, ShellShip draws Breeze's instead, as the Breeze GTK theme does for Firefox
//! and Thunderbird. Their side and order still come from gtk-decoration-layout.

use gtk::gdk;

/// The desktop is KDE Plasma (XDG_CURRENT_DESKTOP is a colon-separated list).
fn on_kde() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.split(':').any(|d| d.eq_ignore_ascii_case("KDE")))
}

pub fn install(display: &gdk::Display) {
    // SHELLSHIP_WINDOW_BUTTONS=breeze|adwaita overrides the desktop check.
    let breeze = match std::env::var("SHELLSHIP_WINDOW_BUTTONS").as_deref() {
        Ok("breeze") => true,
        Ok("adwaita") => false,
        _ => on_kde(),
    };
    if breeze {
        let css = gtk::CssProvider::new();
        css.load_from_string(include_str!("decor-breeze.css"));
        // Above the theme provider (APPLICATION + 1), which sets the colours it uses.
        gtk::style_context_add_provider_for_display(display, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 2);
    }
}
