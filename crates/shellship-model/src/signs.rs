//! The icons that the user can give to connections, favorites and tabs. They are drawn in the colour of the connection.

use crate::vfs::{Location, Server};

type Group = (&'static str, &'static [(&'static str, &'static str)]);

/// By what they stand for: the name in icons.rs, and what it is called.
pub const GROUPS: &[Group] = &[
    ("Network", &[
        ("firewall", "Firewall"), ("wall", "Firewall, plain"), ("router", "Router"), ("access-point", "Access point"), ("switch", "Switch"),
        ("fiber-box", "Fiber box"), ("powerline", "Powerline"), ("vpn", "VPN"), ("network", "Network"), ("cloud", "Cloud"),
    ]),
    ("Servers and storage", &[
        ("server", "Server"), ("rack", "Rack"), ("mini-pc", "Mini PC"), ("nas", "NAS"), ("drive", "Drive"),
        ("usb-drive", "USB stick"), ("database", "Database"), ("backup", "Backup"), ("virtual-machine", "Virtual machine"), ("container", "Container"),
    ]),
    ("Computers and personal devices", &[
        ("desktop", "Desktop"), ("tower", "Tower"), ("computer", "Laptop"), ("phone", "Phone"), ("tablet", "Tablet"),
        ("e-reader", "E-ink tablet"), ("watch", "Watch"), ("console", "Console"), ("printer", "Printer"), ("printer-3d", "3D printer"),
    ]),
    ("Cameras and media", &[
        ("nvr", "NVR"), ("security-camera", "Security camera"), ("doorbell", "Doorbell"), ("webcam", "Webcam"), ("camera", "Camera"),
        ("tv", "TV"), ("media-player", "Media player"), ("speaker", "Speaker"), ("projector", "Projector"), ("recorder", "Recorder"),
    ]),
    ("Smart home", &[
        ("home-automation", "Home automation"), ("heating", "Heating"), ("air-conditioning", "Air conditioning"), ("lights", "Lights"), ("connect", "Smart plug"),
        ("door-lock", "Door lock"), ("washing-machine", "Washing machine"), ("vacuum", "Vacuum"), ("solar", "Solar"), ("battery", "UPS and battery"),
    ]),
    ("Radio and boards", &[
        ("sdr", "Software radio"), ("base-station", "Base station"), ("dish", "Dish"), ("radar", "Radar"), ("antenna", "Antenna"),
        ("sim-card", "SIM"), ("small-board", "Small board"), ("microcontroller", "Microcontroller"), ("terminal", "Serial console"), ("bricks", "Bricks"),
    ]),
    ("Places", &[
        ("home", "Home"), ("office", "Office"), ("university", "University"), ("flat", "Flat"), ("garage", "Garage"),
        ("garden", "Garden"), ("living-room", "Living room"), ("bedroom", "Bedroom"), ("study", "Study"), ("folder-remote", "Remote"),
    ]),
    ("What is on it", &[
        ("code", "Code"), ("repository", "Repository"), ("documents", "Documents"), ("image", "Pictures"), ("film", "Films"),
        ("music", "Music"), ("mail", "Mail"), ("calendar", "Calendar"), ("users", "Shared"), ("key", "Passwords"),
    ]),
];

/// An icon and a colour (an id of `tablook::COLOURS`); empty: the usual one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sign {
    pub icon: String,
    pub colour: String,
}

impl Sign {
    /// As "#rrggbb".
    pub fn rgb(&self) -> Option<&'static str> {
        crate::tablook::COLOURS.iter().find(|c| c.0 == self.colour).map(|c| c.2)
    }
}

/// What it is called. None: there is no such icon to choose.
pub fn label(id: &str) -> Option<&'static str> {
    GROUPS.iter().flat_map(|g| g.1).find(|i| i.0 == id).map(|i| i.1)
}

/// Every word is in the name of the icon or of its group.
pub fn find(text: &str) -> Vec<(&'static str, Vec<(&'static str, &'static str)>)> {
    let words: Vec<String> = text.to_lowercase().split_whitespace().map(String::from).collect();
    let fits = |group: &str, label: &str| words.iter().all(|w| format!("{group} {label}").to_lowercase().contains(w.as_str()));
    let groups = GROUPS.iter().map(|(g, all)| (*g, all.iter().copied().filter(|(_, l)| fits(g, l)).collect::<Vec<_>>()));
    groups.filter(|(_, all)| !all.is_empty()).collect()
}

/// Of a connection. Without one of its own it has the picture of a server.
pub fn of_server(server: &Server) -> Sign {
    let get = |id| crate::sites::value(&server.label(), id);
    let icon = get("icon");
    Sign { icon: if icon.is_empty() { "server".into() } else { icon }, colour: get("colour") }
}

/// The usual icon of a tab at `loc`.
pub fn usual(loc: &Location) -> &'static str {
    if loc.server().is_some() { "server" } else { "computer" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_can_be_drawn() {
        let all: Vec<_> = GROUPS.iter().flat_map(|g| g.1).collect();
        let names: std::collections::HashSet<_> = all.iter().map(|i| i.0).collect();
        assert!(all.len() == names.len() && all.iter().all(|i| crate::icons::path(i.0).is_some()));
        assert_eq!((label("nvr"), label("trash")), (Some("NVR"), None));
        let found = |t: &str| find(t).into_iter().flat_map(|g| g.1).map(|i| i.0).collect::<Vec<_>>();
        assert_eq!(found("access"), ["access-point"]);
        assert_eq!(found("network wall"), ["firewall", "wall"]);
        assert!(found("nothing like this").is_empty() && found("").len() == all.len());
    }
}
