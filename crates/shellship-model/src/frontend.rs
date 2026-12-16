//! Which front end `shellship` runs: Qt on desktops built on Qt (KDE Plasma,
//! LXQt), GTK elsewhere. `SHELLSHIP_FRONTEND=gtk|qt` or Settings override it.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrontEnd {
    Gtk,
    Qt,
}

/// From an override ("gtk", "qt", anything else = automatic) and
/// XDG_CURRENT_DESKTOP (a colon-separated list).
pub fn choose(preference: &str, desktop: &str) -> FrontEnd {
    match preference {
        "gtk" => FrontEnd::Gtk,
        "qt" => FrontEnd::Qt,
        _ if desktop.split(':').any(|d| d.eq_ignore_ascii_case("KDE") || d.eq_ignore_ascii_case("LXQt")) => FrontEnd::Qt,
        _ => FrontEnd::Gtk,
    }
}

/// The front end for this session: SHELLSHIP_FRONTEND, then the setting, then the desktop.
pub fn current() -> FrontEnd {
    let preference = std::env::var("SHELLSHIP_FRONTEND").unwrap_or_else(|_| crate::settings::get().front_end);
    choose(&preference, &std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choice() {
        assert_eq!(choose("auto", "KDE"), FrontEnd::Qt);
        assert_eq!(choose("auto", "LXQt"), FrontEnd::Qt);
        assert_eq!(choose("auto", "GNOME"), FrontEnd::Gtk);
        assert_eq!(choose("auto", "ubuntu:GNOME"), FrontEnd::Gtk);
        assert_eq!(choose("auto", ""), FrontEnd::Gtk);
        assert_eq!(choose("gtk", "KDE"), FrontEnd::Gtk);
        assert_eq!(choose("qt", "GNOME"), FrontEnd::Qt);
    }
}
