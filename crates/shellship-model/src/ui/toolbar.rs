//! What can be on the toolbar, and editing its layout (`settings::ToolbarLayout`)
//! in Customize Toolbar: dropping items into the three zones, moving them,
//! removing them, and the menu of the right button. Spacers and separators may
//! appear more than once.

use crate::commands::{self, List};
use crate::options;
use crate::settings::{self, Change, ToolbarLayout, ToolbarStyle, Zone};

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
        ("search", "Search", "search", "Narrow this folder down. Return looks in its folders as well", Search, "find", false),
        ("favorites", "Favorites", "star", "Favorites", Favorites, "", true),
        ("connections", "Connections", "server", "Connections", Connections, "", true),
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
        ("reload", "Refresh", "reload", "Refresh the active pane", Action, "reload", false),
        ("new-tab", "New Tab", "add", "New tab", Action, "new-tab", false),
        ("transfers", "Transfers", "transfers", "Transfers", Toggle, "show-transfers", false),
        ("keys", "SSH Keys", "key", "SSH keys and known hosts", Action, "ssh-keys", false),
        ("preferences", "Settings", "settings", "Settings", Action, "preferences", false),
        ("separator", "Separator", "separator", "Line", Separator, "", false),
        ("space", "Space", "space", "Space", Space, "", false),
        ("flex-space", "Flexible Space", "flex-space", "Space that takes the free width", Flexible, "", false),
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

// ---- the menu of the right button --------------------------------------------------------------

/// The place of an item on the toolbar.
pub type Place = (Zone, usize);

/// "end:2" as a place.
#[must_use]
pub fn parse_place(s: &str) -> Option<Place> {
    let (z, i) = s.split_once(':')?;
    Some((Zone::parse(z)?, i.parse().ok()?))
}

#[derive(Clone, Debug, PartialEq)]
pub enum MenuLine {
    /// Something for [`act`]; `on`: it is one of a choice, and chosen or not.
    Do { id: String, label: String, on: Option<bool> },
    /// One of actions.rs
    Action(&'static str),
    Sub(&'static str, Vec<MenuLine>),
    Line,
}

/// Where the item goes with one step, over the end of its zone too.
fn step(l: &ToolbarLayout, (z, i): Place, on: bool) -> Option<Place> {
    let zone = Zone::ALL.iter().position(|o| *o == z)?;
    match (on, i) {
        (true, _) if i + 1 < l.zone(z).len() => Some((z, i + 2)),
        (true, _) => Zone::ALL.get(zone + 1).map(|z| (*z, 0)),
        (false, 1..) => Some((z, i - 1)),
        (false, 0) => zone.checked_sub(1).map(|n| (Zone::ALL[n], usize::MAX)),
    }
}

/// `at`: the item under the pointer.
#[must_use]
pub fn menu(at: Option<Place>) -> Vec<MenuLine> {
    let l = settings::peek(|s| s.toolbar.clone());
    let all = items();
    let entry = |id: String, label: String| MenuLine::Do { id, label, on: None };
    let mut m = Vec::new();
    let under = at.and_then(|p| l.zone(p.0).get(p.1).map(|id| (p, id)));
    if let Some((p, i)) = under.and_then(|(p, id)| all.iter().find(|i| i.id == *id).map(|i| (p, i))) {
        if i.has_text() {
            m.push(entry("text".into(), format!("{} Text on “{}”", if l.shows_label(&i.id, i.main) { "Hide" } else { "Show" }, i.label)));
        }
        let side = matches!(l.position.as_str(), "left" | "right");
        for (id, on, label) in [("back", false, if side { "Move Up" } else { "Move Left" }), ("on", true, if side { "Move Down" } else { "Move Right" })] {
            if step(&l, p, on).is_some() {
                m.push(entry(id.into(), label.into()));
            }
        }
        m.push(entry("remove".into(), format!("Remove “{}”", i.label)));
        m.push(MenuLine::Line);
    }
    let (again, once): (Vec<_>, Vec<_>) = all.iter().filter(|i| repeatable(&i.id) || !l.contains(&i.id)).partition(|i| repeatable(&i.id));
    let add = |i: &Item| entry(format!("add:{}", i.id), i.label.clone());
    let mut new: Vec<_> = again.into_iter().map(add).collect();
    if !once.is_empty() {
        new.push(MenuLine::Line);
        new.extend(once.into_iter().map(add));
    }
    m.push(MenuLine::Sub("Add to Toolbar", new));
    let choice = |id: String, label: &str, on: bool| MenuLine::Do { id, label: label.into(), on: Some(on) };
    m.push(MenuLine::Sub("Icons and Text", ToolbarStyle::ALL.iter().map(|s| choice(format!("style:{}", s.id()), s.label(), *s == l.style)).collect()));
    let edges = [("top", "Top"), ("bottom", "Bottom"), ("left", "Left"), ("right", "Right")];
    m.push(MenuLine::Sub("Toolbar Position", edges.iter().map(|(id, label)| choice(format!("position:{id}"), label, *id == l.position)).collect()));
    m.push(MenuLine::Line);
    m.extend(["show-menu-bar", "show-toolbar", "show-status-bar"].map(MenuLine::Action));
    m.extend([MenuLine::Line, MenuLine::Action("customize-toolbar")]);
    m
}

/// What an entry of [`menu`] does. A new item goes behind the one under the pointer, or to the end.
pub fn act(at: Option<Place>, id: &str) {
    if let Some(edge) = id.strip_prefix("position:") {
        let _ = options::set("toolbar-position", edge);
        return;
    }
    let all = items();
    settings::update(Change::Toolbar, |s| {
        let l = &mut s.toolbar;
        if let Some(style) = id.strip_prefix("style:") {
            return l.set_style(ToolbarStyle::parse(style));
        }
        if let Some(new) = id.strip_prefix("add:") {
            return apply_drop(l, Payload::New(new.into()), Some(at.map_or((Zone::End, usize::MAX), |(z, i)| (z, i + 1))));
        }
        let Some((z, i)) = at.filter(|(z, i)| *i < l.zone(*z).len()) else { return };
        match id {
            "text" => {
                if let Some(item) = all.iter().find(|a| a.id == l.zone(z)[i]) {
                    let shown = l.shows_label(&item.id, item.main);
                    l.labels.insert(item.id.clone(), !shown);
                }
            }
            "remove" => apply_drop(l, Payload::Placed(z, i), None),
            "back" | "on" => {
                if let Some(to) = step(l, (z, i), id == "on") {
                    apply_drop(l, Payload::Placed(z, i), Some(to));
                }
            }
            _ => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_item_has_its_picture_and_action() {
        crate::sites::tests::alone("", |_| {
            for i in items() {
                assert!(crate::icons::path(i.icon).is_some(), "{}", i.id);
                assert_eq!(matches!(i.kind, Kind::Action | Kind::Toggle | Kind::Search), !i.action.is_empty(), "{}", i.id);
                assert!(i.action.is_empty() || crate::actions::ACTIONS.iter().any(|a| a.id == i.action), "{}", i.action);
            }
            let l = ToolbarLayout::default();
            assert!(Zone::ALL.iter().flat_map(|z| l.zone(*z)).all(|id| items().iter().any(|i| i.id == *id)));
        });
    }

    #[test]
    fn a_style_is_for_all() {
        crate::sites::tests::alone("", |_| {
            let mut l = ToolbarLayout::default();
            l.labels.insert("sync".into(), true);
            l.set_style(crate::settings::ToolbarStyle::IconsOnly);
            assert!(items().iter().all(|i| !l.shows_label(&i.id, i.main)));
        });
    }

    #[test]
    fn the_menu_of_the_right_button() {
        crate::sites::tests::alone("", |_| {
            let label = |m: &[MenuLine], n: usize| if let MenuLine::Do { label, .. } = &m[n] { label.clone() } else { String::new() };
            let end = || settings::peek(|s| s.toolbar.end.join(" "));
            let m = menu(Some((Zone::End, 0)));
            assert_eq!([0, 1, 2, 3].map(|n| label(&m, n)), ["Hide Text on “Favorites”", "Move Left", "Move Right", "Remove “Favorites”"]);
            assert!(menu(None).iter().all(|l| !matches!(l, MenuLine::Do { .. })), "nothing under the pointer");
            assert_eq!(menu(Some((Zone::End, 99))), menu(None));
            settings::update(Change::Toolbar, |s| s.toolbar.end = ["favorites", "terminal"].map(String::from).to_vec());
            // As many separators and spaces as one likes, where the pointer is.
            act(Some((Zone::End, 0)), "add:separator");
            act(Some((Zone::End, 0)), "add:separator");
            act(None, "add:flex-space");
            assert_eq!(end(), "favorites separator separator terminal flex-space");
            act(Some((Zone::End, 2)), "on");
            assert_eq!(end(), "favorites separator terminal separator flex-space");
            act(Some((Zone::End, 3)), "back");
            act(Some((Zone::End, 1)), "remove");
            assert_eq!(end(), "favorites separator terminal flex-space");
            // Over the end of the zone and back.
            act(Some((Zone::End, 0)), "back");
            assert_eq!(settings::peek(|s| s.toolbar.center.join(" ")), "favorites");
            act(Some((Zone::Center, 0)), "on");
            assert_eq!(end(), "favorites separator terminal flex-space");
            assert_eq!(menu(Some((Zone::Start, 0))).iter().filter(|l| matches!(l, MenuLine::Do { id, .. } if id == "back")).count(), 0);
            act(Some((Zone::End, 0)), "text");
            assert_eq!(label(&menu(Some((Zone::End, 0))), 0), "Show Text on “Favorites”");
            act(None, "style:text");
            act(None, "position:left");
            assert!(settings::peek(|s| s.toolbar.style == ToolbarStyle::TextOnly && s.toolbar.position == "left" && s.toolbar.labels.is_empty()));
            // An item that is there is not offered, and nothing happens to one that has gone.
            assert!(!format!("{:?}", menu(None)).contains("add:terminal"));
            act(Some((Zone::End, 99)), "remove");
        });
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
