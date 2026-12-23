//! What can be on the toolbar, and editing its layout (`settings::ToolbarLayout`)
//! in Customize Toolbar: dropping items into the three zones, moving them,
//! removing them. Spacers and separators may appear more than once.

use crate::commands::{self, List};
use crate::settings::{ToolbarLayout, Zone};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Action,
    /// An action that is on or off.
    Toggle,
    BackForward,
    Views,
    Favorites,
    Connections,
    Search,
    Space,
    Flexible,
    Separator,
}

#[derive(Clone, Debug)]
pub struct Item {
    pub id: String,
    pub label: String,
    /// One of icons.rs
    pub icon: &'static str,
    /// With the keys that it has now.
    pub tip: String,
    /// The one that a button starts (actions.rs), or "".
    pub action: String,
    pub kind: Kind,
    /// One of the main buttons: these have their text unless the user chose otherwise.
    pub main: bool,
}

impl Item {
    /// It can have a text beside its icon.
    #[must_use]
    pub fn has_text(&self) -> bool {
        matches!(self.kind, Kind::Action | Kind::Toggle | Kind::Favorites | Kind::Connections)
    }
}

/// ShellShip's items, then the user's commands.
#[must_use]
pub fn items() -> Vec<Item> {
    use Kind::{Action, BackForward, Connections, Favorites, Flexible, Search, Separator, Space, Toggle, Views};
    let own = [
        ("sidebar", "Sidebar", "sidebar", "Show the sidebar", Toggle, "show-sidebar", false),
        ("back-forward", "Back/Forward", "back", "Back and forward", BackForward, "", false),
        ("up", "Enclosing Folder", "folder-up", "Enclosing folder", Action, "go-up", false),
        ("views", "View", "view-list", "List, icons or columns", Views, "", false),
        ("search", "Search", "search", "Search or jump to…", Search, "quick-open", false),
        ("favorites", "Favorites", "star", "Favorites", Favorites, "", true),
        ("connections", "Connections", "server", "Favorite and other connections", Connections, "", true),
        ("connect", "Connect", "connect", "Connect to a server", Action, "connect", true),
        ("disconnect", "Disconnect", "disconnect", "Disconnect from this server", Action, "disconnect", true),
        ("terminal", "Terminal", "terminal", "Open a terminal here", Action, "terminal", true),
        ("edit", "Edit", "edit-file", "Edit in your editor", Action, "edit", true),
        ("vscode", "VS Code", "code", "Open this folder in VS Code", Action, "open-vscode", true),
        ("sync", "Sync", "sync", "Compare and sync the panes", Action, "sync", true),
        ("copy", "Copy", "copy", "Copy to the other pane", Action, "copy-to-other", true),
        ("move", "Move", "move", "Move to the other pane", Action, "move-to-other", true),
        ("new-folder", "New Folder", "new-folder", "New folder", Action, "new-folder", false),
        ("delete", "Delete", "trash", "Delete", Action, "delete", false),
        ("info", "Get Info", "info", "Get info", Action, "get-info", false),
        ("hidden", "Hidden Files", "eye", "Show hidden files", Toggle, "show-hidden", false),
        ("sync-browsing", "Sync Browsing", "link", "Sync Browsing: steps repeat in the other pane", Toggle, "sync-browsing", false),
        ("mark-differences", "Differences", "differences", "Mark what differs between the panes", Toggle, "mark-differences", false),
        ("swap-panes", "Swap Panes", "swap", "Swap the panes", Action, "swap-panes", false),
        ("filter", "Filter", "filter", "Filter names", Action, "filter", false),
        ("reload", "Reload", "reload", "Reload", Action, "reload", false),
        ("new-tab", "New Tab", "add", "New tab", Action, "new-tab", false),
        ("transfers", "Transfers", "transfers", "Transfers", Toggle, "show-transfers", false),
        ("keys", "SSH Keys", "key", "SSH keys and known hosts", Action, "ssh-keys", false),
        ("preferences", "Settings", "settings", "Settings", Action, "preferences", false),
        ("space", "Space", "space", "Space", Space, "", false),
        ("flex-space", "Flexible Space", "flex-space", "Space that takes the free width", Flexible, "", false),
        ("separator", "Separator", "separator", "Line", Separator, "", false),
    ];
    let own = own.into_iter().map(|(id, label, icon, tip, kind, action, main)| Item {
        id: id.into(),
        label: label.into(),
        icon,
        tip: crate::actions::tip(tip, action),
        action: action.into(),
        kind,
        main,
    });
    own.chain(commands::all(List::Commands).into_iter().map(command)).collect()
}

/// The button of one of the user's commands.
fn command(e: commands::Entry) -> Item {
    let id = commands::toolbar_id(&e.id);
    let tip = if e.shortcut.is_empty() { e.line } else { format!("{} ({})", e.line, e.shortcut) };
    Item { action: id.clone(), id, label: e.title, icon: "run", tip, kind: Kind::Action, main: true }
}

/// Fixed space, flexible space (takes the free width) and a separator line.
pub const SPACERS: [&str; 3] = ["space", "flex-space", "separator"];

pub fn repeatable(id: &str) -> bool {
    SPACERS.contains(&id)
}

/// A drag: "tb:<zone>:<index>" for an item on the toolbar, "add:<id>" for one
/// from the palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Payload {
    Placed(Zone, usize),
    New(String),
}

/// `known`: whether the front end has an item with this id.
pub fn parse_payload(s: &str, known: impl Fn(&str) -> bool) -> Option<Payload> {
    if let Some(rest) = s.strip_prefix("tb:") {
        let (z, i) = rest.split_once(':')?;
        return Some(Payload::Placed(Zone::parse(z)?, i.parse().ok()?));
    }
    s.strip_prefix("add:").filter(|id| known(id)).map(|id| Payload::New(id.to_string()))
}

/// Apply a drop of `payload` at `index` in `zone`, or remove it from the
/// toolbar when `target` is None (dropped back on the palette).
pub fn apply_drop(layout: &mut ToolbarLayout, payload: Payload, target: Option<(Zone, usize)>) {
    let (id, index) = match payload {
        Payload::Placed(z, i) => {
            if i >= layout.zone(z).len() {
                return;
            }
            let id = layout.zone_mut(z).remove(i);
            // Moving right within the same zone: the removal shifted the target.
            let index = match target {
                Some((tz, ti)) if tz == z && ti > i => ti - 1,
                Some((_, ti)) => ti,
                None => return,
            };
            (id, index)
        }
        Payload::New(id) => {
            let Some((_, mut ti)) = target else { return };
            if !repeatable(&id) {
                // A single-instance item that is already there moves instead.
                for z in Zone::ALL {
                    if let Some(pos) = layout.zone(z).iter().position(|x| *x == id) {
                        layout.zone_mut(z).remove(pos);
                        if Some(z) == target.map(|t| t.0) && pos < ti {
                            ti -= 1;
                        }
                    }
                }
            }
            (id, ti)
        }
    };
    let (zone, _) = target.expect("checked above");
    let list = layout.zone_mut(zone);
    let index = index.min(list.len());
    list.insert(index, id);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_item_has_its_picture_and_action() {
        for i in items() {
            assert!(crate::icons::path(i.icon).is_some(), "{}", i.id);
            assert_eq!(matches!(i.kind, Kind::Action | Kind::Toggle | Kind::Search), !i.action.is_empty(), "{}", i.id);
            assert!(i.action.is_empty() || crate::actions::ACTIONS.iter().any(|a| a.id == i.action), "{}", i.action);
        }
        let l = ToolbarLayout::default();
        assert!(Zone::ALL.iter().flat_map(|z| l.zone(*z)).all(|id| items().iter().any(|i| i.id == *id)));
    }

    #[test]
    fn a_style_is_for_all() {
        let mut l = ToolbarLayout::default();
        l.labels.insert("sync".into(), true);
        l.set_style(crate::settings::ToolbarStyle::IconsOnly);
        assert!(items().iter().all(|i| !l.shows_label(&i.id, i.main)));
    }

    #[test]
    fn move_within_zone() {
        let mut l = ToolbarLayout::default(); // end: favorites connections terminal edit vscode sync search
        apply_drop(&mut l, Payload::Placed(Zone::End, 0), Some((Zone::End, 3)));
        assert_eq!(l.end, ["connections", "terminal", "favorites", "edit", "vscode", "sync", "search"]);
        apply_drop(&mut l, Payload::Placed(Zone::End, 4), Some((Zone::End, 0)));
        assert_eq!(l.end, ["vscode", "connections", "terminal", "favorites", "edit", "sync", "search"]);
    }

    #[test]
    fn move_between_zones_add_and_remove() {
        let mut l = ToolbarLayout::default();
        apply_drop(&mut l, Payload::Placed(Zone::End, 0), Some((Zone::Start, 0)));
        assert_eq!(l.start[0], "favorites");
        assert!(!l.end.contains(&"favorites".to_string()));
        // Adding an item that is already present moves it.
        apply_drop(&mut l, Payload::New("favorites".into()), Some((Zone::End, 99)));
        assert_eq!(l.end.last().unwrap(), "favorites");
        assert!(!l.start.contains(&"favorites".to_string()));
        // Spacers repeat.
        for id in ["space", "space", "flex-space", "separator", "flex-space"] {
            apply_drop(&mut l, Payload::New(id.into()), Some((Zone::End, 0)));
        }
        assert_eq!(l.end.iter().filter(|i| *i == "space").count(), 2);
        assert_eq!(l.end.iter().filter(|i| *i == "flex-space").count(), 2);
        // Removal.
        apply_drop(&mut l, Payload::Placed(Zone::End, 0), None);
        assert_eq!(l.end.iter().filter(|i| *i == "flex-space").count(), 1);
    }

    #[test]
    fn payloads() {
        let known = |id: &str| id == "sync";
        assert_eq!(parse_payload("tb:end:2", known), Some(Payload::Placed(Zone::End, 2)));
        assert_eq!(parse_payload("add:sync", known), Some(Payload::New("sync".into())));
        assert!(parse_payload("add:nope", known).is_none());
        assert!(parse_payload("tb:middle:1", known).is_none());
    }
}
