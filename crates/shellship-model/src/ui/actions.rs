//! What the user can do, and the menus: one list of names, keys and places for
//! all front ends. An action has the same name wherever it is offered.

use crate::commands::{self, List};
use crate::options::{FrontEnd, Row, Shape};
use crate::settings::{self, Change};
use crate::shortcut::Shortcut;
use crate::sites;

/// An action of the window. `id` is its name in the front ends ("win.<id>" in
/// GTK, the object name in Qt).
pub struct Action {
    pub id: &'static str,
    /// The heading it has in the list of shortcuts.
    pub group: &'static str,
    pub label: &'static str,
    /// Its keys if the user chose no others, separated by spaces.
    pub keys: &'static str,
}

const fn a(group: &'static str, id: &'static str, label: &'static str, keys: &'static str) -> Action {
    Action { id, group, label, keys }
}

const GO: &str = "Navigation";
const FILES: &str = "Files";
const VIEW: &str = "View";
const TABS: &str = "Tabs and Panes";
const SERVERS: &str = "Servers and Tools";
const APP: &str = "ShellShip";

pub const ACTIONS: &[Action] = &[
    a(GO, "back", "Back", "Alt+Left"),
    a(GO, "forward", "Forward", "Alt+Right"),
    a(GO, "go-up", "Enclosing Folder", "Alt+Up"),
    a(GO, "go-home", "Home Folder", "Alt+Home"),
    a(GO, "reload", "Refresh", "Ctrl+R"),
    a(GO, "quick-open", "Quick Open…", "Ctrl+P"),
    a(GO, "add-favorite", "Add to Favorites…", "Ctrl+D"),
    a(FILES, "open-selected", "Open", ""),
    a(FILES, "open-with", "Open With…", ""),
    a(FILES, "edit", "Open in Editor", "F4"),
    a(FILES, "open-default", "Open in Default App", ""),
    a(FILES, "preview", "Preview", ""),
    a(FILES, "copy-to-other", "Copy to Other Pane", "F5"),
    a(FILES, "move-to-other", "Move to Other Pane", "F6"),
    a(FILES, "copy-with-options", "Copy With Options…", "Shift+F5"),
    a(FILES, "copy-to", "Copy To…", "Ctrl+F5"),
    a(FILES, "move-to", "Move To…", "Ctrl+F6"),
    a(FILES, "clipboard-cut", "Cut", ""),
    a(FILES, "clipboard-copy", "Copy", ""),
    a(FILES, "clipboard-paste", "Paste", ""),
    a(FILES, "copy-name", "Copy Name", ""),
    a(FILES, "copy-path", "Copy Path", "Ctrl+Shift+C"),
    a(FILES, "copy-url", "Copy URL", ""),
    a(FILES, "new-folder", "New Folder…", "F7"),
    a(FILES, "new-file", "New File…", "Shift+F7"),
    a(FILES, "new-folder-with", "New Folder With Selection…", "Ctrl+Shift+N"),
    a(FILES, "new-link", "New Symbolic Link…", ""),
    a(FILES, "change-link", "Change Target of Link…", ""),
    a(FILES, "show-original", "Show Original", ""),
    a(FILES, "rename", "Rename…", "F2"),
    a(FILES, "duplicate", "Duplicate", "Ctrl+Shift+D"),
    a(FILES, "delete", "Delete", "F8"),
    a(FILES, "delete-permanently", "Delete Permanently…", ""),
    a(FILES, "compress", "Compress…", ""),
    a(FILES, "extract", "Extract Here", ""),
    a(FILES, "compare", "Compare Files", ""),
    a(FILES, "checksums", "Checksums…", "Ctrl+Shift+I"),
    a(FILES, "get-info", "Get Info", "Ctrl+I"),
    a(FILES, "find", "Find…", "Ctrl+F"),
    a(FILES, "select-all", "Select All", ""),
    a(FILES, "select-invert", "Invert Selection", "Ctrl+Shift+A"),
    a(FILES, "quick-select", "Select by Pattern…", "Ctrl+Shift+S"),
    a(VIEW, "view-mode::list", "List", "Ctrl+1"),
    a(VIEW, "view-mode::icons", "Icons", "Ctrl+2"),
    a(VIEW, "view-mode::columns", "Columns", "Ctrl+3"),
    a(VIEW, "show-hidden", "Show Hidden Files", if cfg!(target_os = "macos") { "Ctrl+>" } else { "Ctrl+H" }),
    a(VIEW, "view-options", "View Options…", "Ctrl+J"),
    a(VIEW, "filter", "Filter Names", "Ctrl+Shift+F"),
    a(VIEW, "show-sidebar", "Show Sidebar", "F9"),
    a(VIEW, "show-transfers", "Show Transfers", "Ctrl+Shift+T"),
    a(VIEW, "show-log", "Show Log", "Ctrl+Shift+L"),
    a(TABS, "new-tab", "New Tab", "Ctrl+T"),
    a(TABS, "close-tab", "Close Tab", "Ctrl+W"),
    a(TABS, "close-other-tabs", "Close Other Tabs", ""),
    a(TABS, "open-local", "Open Local", ""),
    a(TABS, "duplicate-tab", "Duplicate Tab", ""),
    a(TABS, "pin-tab", "Pinned", ""),
    a(TABS, "tab-options", "Tab Options…", ""),
    a(TABS, "tab-to-other", "Open in Other Pane", ""),
    a(TABS, "open-in-new-tab", "Open in New Tab", "Ctrl+Return"),
    a(TABS, "open-in-other", "Open in Other Pane", "Ctrl+Shift+O"),
    a(TABS, "panes::side", "Side by Side", ""),
    a(TABS, "panes::stacked", "One Above the Other", ""),
    a(TABS, "panes::one", "Only One", ""),
    a(TABS, "swap-panes", "Swap Panes", "Ctrl+U"),
    a(TABS, "mark-differences", "Mark Differences", "Ctrl+Shift+M"),
    a(TABS, "sync-browsing", "Sync Browsing", "Ctrl+Shift+B"),
    a(SERVERS, "connect", "Connect to Server…", "Ctrl+K"),
    a(SERVERS, "manage-connections", "Manage Connections…", ""),
    a(SERVERS, "disconnect", "Disconnect", ""),
    a(SERVERS, "connection-settings", "Connection Settings…", ""),
    a(SERVERS, "server-information", "Server Information", ""),
    a(SERVERS, "ssh-keys", "SSH Keys…", "Ctrl+Shift+K"),
    a(SERVERS, "new-key", "New SSH Key…", ""),
    a(SERVERS, "import-key", "Import SSH Key…", ""),
    a(SERVERS, "known-hosts", "Known Hosts…", ""),
    a(SERVERS, "key-settings", "Keys and Encryption…", ""),
    a(SERVERS, "terminal", "Open Terminal Here", "Ctrl+Alt+T"),
    a(SERVERS, "open-vscode", "Open in VS Code", ""),
    a(SERVERS, "sync", "Compare and Sync…", "Ctrl+Shift+Y"),
    a(SERVERS, "saved", "Saved Syncs and Searches…", "Ctrl+Alt+S"),
    a(SERVERS, "workspaces", "Workspaces…", "Ctrl+Alt+W"),
    a(SERVERS, "edit-commands", "Edit Commands…", ""),
    a(APP, "show-menu-bar", "Show Menu Bar", "Ctrl+M"),
    a(APP, "show-toolbar", "Show Toolbar", ""),
    a(APP, "show-status-bar", "Show Status Bar", ""),
    a(APP, "customize-toolbar", "Customize Toolbar…", ""),
    a(APP, "preferences", "Settings…", "Ctrl+,"),
    a(APP, "shortcuts", "Keyboard Shortcuts", "Ctrl+?"),
    a(APP, "about", "About ShellShip", ""),
    a(APP, "quit", "Quit", "Ctrl+Q"),
];

/// Keys that these always have, beside their own. A text field has them for itself.
const FIXED: &[(&str, &str)] = &[
    ("open-selected", "Return"),
    ("preview", "Space"),
    ("clipboard-cut", "Ctrl+X"),
    ("clipboard-copy", "Ctrl+C"),
    ("clipboard-paste", "Ctrl+V"),
    ("select-all", "Ctrl+A"),
    ("delete", "Del"),
    ("delete-permanently", "Shift+Del"),
    ("go-up", "Backspace"),
];

#[must_use]
pub fn fixed(id: &str) -> Option<&'static str> {
    FIXED.iter().find(|(i, _)| *i == id).map(|(_, k)| *k)
}

/// The action that has these keys.
#[must_use]
pub fn with_keys(keys: &Shortcut) -> Option<&'static Action> {
    ACTIONS.iter().find(|a| self::keys(a.id).iter().map(String::as_str).chain(fixed(a.id)).any(|k| Shortcut::any(k).as_ref() == Ok(keys)))
}

/// The list of the shortcuts: headings, and below each the actions with their keys.
#[must_use]
pub fn shortcuts() -> Vec<(&'static str, Vec<(String, String)>)> {
    let mut all: Vec<(&'static str, Vec<(String, String)>)> = Vec::new();
    for a in ACTIONS {
        let keys: Vec<String> = keys(a.id).into_iter().chain(fixed(a.id).map(str::to_string)).collect();
        if keys.is_empty() {
            continue;
        }
        if all.last().is_none_or(|(g, _)| *g != a.group) {
            all.push((a.group, Vec::new()));
        }
        let group = all.last_mut().expect("one is there");
        group.1.push((a.label.trim_end_matches('…').to_string(), keys.join(", ")));
        if a.id == "close-tab" {
            group.1.push(("Go to the Other Pane".into(), "Tab".into()));
        }
    }
    let own: Vec<(String, String)> = commands::all(List::Commands).into_iter().filter(|e| !e.shortcut.is_empty()).map(|e| (e.title, e.shortcut)).collect();
    if !own.is_empty() {
        all.push(("Your Commands", own));
    }
    all
}

#[must_use]
pub fn find(id: &str) -> Option<&'static Action> {
    ACTIONS.iter().find(|a| a.id == id)
}

#[must_use]
pub fn label(id: &str) -> &'static str {
    find(id).map_or("", |a| a.label)
}

/// The keys of an action, as "Ctrl+Shift+D": the user's own, or the default.
#[must_use]
pub fn keys(id: &str) -> Vec<String> {
    let own = settings::peek(|s| s.keys.get(id).cloned());
    own.as_deref().or(find(id).map(|a| a.keys)).unwrap_or("").split_whitespace().map(str::to_string).collect()
}

/// A tooltip: `text` and the key of the action.
#[must_use]
pub fn tip(text: &str, id: &str) -> String {
    match keys(id).first() {
        Some(k) => format!("{text} ({k})"),
        None => text.into(),
    }
}

/// What an empty list says about the files that it does not show.
#[must_use]
pub fn hidden_items(n: u32) -> String {
    let what = if n == 1 { "1 hidden item".into() } else { format!("{n} hidden items") };
    match keys("show-hidden").first() {
        Some(k) => format!("{what}. {k} shows {}.", if n == 1 { "it" } else { "them" }),
        None => format!("{what}."),
    }
}

/// Whether this front end has the action.
#[must_use]
pub fn is_in(front: FrontEnd, id: &str) -> bool {
    match id {
        // It is at the top of the screen there.
        "show-menu-bar" => !(front == FrontEnd::Desktop && cfg!(target_os = "macos")),
        _ => true,
    }
}

// ---- other keys ---------------------------------------------------------------------------------

/// The options of the Shortcuts page are called "key:" and the action.
pub(crate) const OPTION: &str = "key:";

pub(crate) fn row(a: &Action) -> Row {
    let value = keys(a.id).join(" ");
    Row {
        id: format!("{OPTION}{}", a.id),
        page: "shortcuts".into(),
        section: a.group.into(),
        title: if a.id == "tab-to-other" { "Open Tab in Other Pane".into() } else { a.label.trim_end_matches('…').into() },
        help: String::new(),
        kind: Shape::Keys,
        changed: value != a.keys,
        enabled: true,
        value,
    }
}

/// What has these keys, besides the action `id`: its name.
#[must_use]
pub fn taken(id: &str, keys: &str) -> Option<String> {
    let wanted = Shortcut::parse(keys).ok()?;
    let name = |a: &Action| a.label.trim_end_matches('…').to_string();
    let same = |k: &str| Shortcut::parse(k).as_ref() == Ok(&wanted);
    let action = ACTIONS.iter().find(|a| a.id != id && self::keys(a.id).iter().any(|k| same(k))).map(name);
    action.or_else(|| commands::all(List::Commands).into_iter().find(|e| same(&e.shortcut)).map(|e| e.title))
}

/// Give an action other keys ("": none). Whatever has them now loses them.
pub fn set_keys(id: &str, keys: &str) -> Result<(), String> {
    let a = find(id).ok_or("Unknown action")?;
    let new = match keys.trim() {
        "" => String::new(),
        k => {
            let k = Shortcut::parse(k)?;
            if let Some((other, _)) = FIXED.iter().find(|(o, f)| *o != id && Shortcut::any(f).as_ref() == Ok(&k)) {
                return Err(format!("{k} is always “{}”", label(other)));
            }
            k.to_string()
        }
    };
    if self::keys(id).join(" ") == new {
        return Ok(());
    }
    let left = |o: &Action| self::keys(o.id).into_iter().filter(|k| *k != new).collect::<Vec<_>>().join(" ");
    let lose: Vec<(&Action, String)> = ACTIONS.iter().filter(|o| o.id != id && !new.is_empty() && self::keys(o.id).contains(&new)).map(|o| (o, left(o))).collect();
    commands::drop_shortcut(&new);
    settings::update(Change::Keys, |s| {
        for (action, keys) in lose.into_iter().chain([(a, new)]) {
            if action.keys == keys {
                s.keys.remove(action.id);
            } else {
                s.keys.insert(action.id.into(), keys);
            }
        }
    });
    Ok(())
}

/// An entry of a menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    /// An action; one that a front end does not have is left out there.
    Do { id: &'static str, label: &'static str },
    Sub(&'static str, Vec<Entry>),
    /// A menu that is filled from elsewhere: "commands", "tags", "sort-by", "group-by" or "favorites", and
    /// "connections" with all of them ([`connections`]). "top-connections" is no menu: its entries are in this one.
    Own(&'static str),
    /// Above the connections of a group.
    Heading(String),
    /// A connection, to open or to pin.
    Site(Box<sites::Site>),
    Line,
}

/// What the menu is for.
#[derive(Debug, Clone, Copy, Default)]
pub struct Facts {
    pub files: bool,
    pub folders: bool,
    /// Exactly one, and it is a link.
    pub link: bool,
    pub archive: bool,
    pub remote: bool,
}

fn act(id: &'static str) -> Entry {
    Entry::Do { id, label: label(id) }
}

fn acts(ids: &[&'static str]) -> Vec<Entry> {
    ids.iter().map(|id| if *id == "-" { Entry::Line } else { act(id) }).collect()
}

fn named(id: &'static str, label: &'static str) -> Entry {
    Entry::Do { id, label }
}

fn copy_as_text() -> Entry {
    Entry::Sub("Copy as Text", vec![named("copy-name", "Name"), named("copy-path", "Path"), named("copy-url", "URL")])
}

fn new() -> Entry {
    Entry::Sub("New", vec![named("new-folder", "Folder…"), named("new-file", "File…"), named("new-link", "Symbolic Link…")])
}

fn panes() -> Entry {
    Entry::Sub("Panes", acts(&["panes::side", "panes::stacked", "panes::one", "-", "swap-panes", "mark-differences", "sync-browsing"]))
}

fn view() -> Vec<Entry> {
    let mut v = vec![Entry::Own("sort-by"), Entry::Own("group-by")];
    v.extend(acts(&["show-hidden", "view-options", "-", "filter", "reload", "-"]));
    v.push(panes());
    v.extend(acts(&["-", "show-menu-bar", "show-toolbar", "customize-toolbar", "show-sidebar", "show-status-bar", "show-transfers", "show-log"]));
    v
}

/// Of the selected files and folders. What is used every day is in the menu
/// itself, the rest one step further.
#[must_use]
pub fn selection_menu(f: Facts) -> Vec<Entry> {
    let mut m = Vec::new();
    m.push(act("open-selected"));
    if f.files {
        m.extend(acts(&["edit", "open-default", "open-with", "preview"]));
    }
    if f.folders && !f.files {
        m.extend(acts(&["open-in-new-tab", "open-in-other"]));
    }
    m.extend(acts(&["-", "copy-to-other", "move-to-other"]));
    m.push(Entry::Sub("Copy or Move", acts(&["copy-to", "move-to", "copy-with-options"])));
    m.extend(acts(&["-", "clipboard-cut", "clipboard-copy"]));
    m.push(copy_as_text());
    m.extend(acts(&["-", "rename", "duplicate"]));
    m.push(named("delete", if f.remote { "Delete…" } else { crate::fileops::MOVE_TO_TRASH }));
    m.push(Entry::Line);
    let mut tools = acts(&["new-folder-with", "new-link"]);
    if f.link {
        tools.extend(acts(&["change-link", "show-original"]));
    }
    tools.extend(acts(&["-", "compress"]));
    if f.archive {
        tools.push(act("extract"));
    }
    if f.files {
        tools.extend(acts(&["compare", "checksums"]));
    }
    if !f.remote {
        tools.extend(acts(&["-", "delete-permanently"]));
    }
    m.push(Entry::Sub("More", tools));
    m.push(Entry::Own("commands"));
    if !f.remote {
        m.push(Entry::Own("tags"));
    }
    m.extend(acts(&["-", "get-info"]));
    m
}

/// Of the folder that is shown.
#[must_use]
pub fn folder_menu() -> Vec<Entry> {
    let mut m = vec![new()];
    m.extend(acts(&["clipboard-paste", "-", "find", "reload", "-"]));
    m.extend([Entry::Own("sort-by"), Entry::Own("group-by")]);
    m.extend(acts(&["show-hidden", "view-options", "-", "terminal", "open-vscode"]));
    m.extend([Entry::Own("commands"), Entry::Line, copy_as_text()]);
    m.extend(acts(&["add-favorite", "get-info"]));
    m
}

#[must_use]
pub fn tab_menu() -> Vec<Entry> {
    acts(&["duplicate-tab", "tab-to-other", "-", "pin-tab", "tab-options", "-", "close-tab", "close-other-tabs"])
}

/// Of the "+" beside the tabs. `remote`: the tab in front is on a server.
#[must_use]
pub fn new_tab_menu(remote: bool) -> Vec<Entry> {
    let mut m = vec![named("new-tab", if remote { "Duplicate Connection" } else { "Duplicate Tab" }), act("open-local"), act("connect")];
    if !sites::top().is_empty() {
        m.extend([Entry::Line, Entry::Own("new-tab-connections")]);
    }
    m
}

/// The connections of a menu: "top-connections", "new-tab-connections", or "connections" for all of them below the names
/// of their groups.
#[must_use]
pub fn connections(which: &str) -> Vec<Entry> {
    let one = |s: sites::Site| Entry::Site(Box::new(s));
    // The "+" has the same ones as the menu, but opens them in a new tab.
    if matches!(which, "top-connections" | "new-tab-connections") {
        return sites::top().into_iter().map(one).collect();
    }
    let (mut m, mut group) = (Vec::new(), String::new());
    // Those without a group come first.
    for s in sites::all() {
        if s.group != group {
            group.clone_from(&s.group);
            m.push(Entry::Heading(sites::heading(&group)));
        }
        m.push(one(s));
    }
    m
}

/// Of the toolbar's button for connections. The menu of the menu bar begins with the same.
#[must_use]
pub fn connections_button() -> Vec<Entry> {
    let mut m = acts(&["manage-connections", "open-local", "connect", "-"]);
    m.extend([Entry::Own("top-connections"), Entry::Line, Entry::Own("connections")]);
    m
}

/// A menu when it opens: with the connections that are in it now.
#[must_use]
pub fn live(menu: Vec<Entry>) -> Vec<Entry> {
    menu.into_iter()
        .flat_map(|e| match e {
            Entry::Own(which @ "top-connections") => connections(which),
            Entry::Own("connections") if sites::all().is_empty() => Vec::new(),
            e => vec![e],
        })
        .collect()
}

/// The menu of the toolbar: the menus of the menu bar, one below the other. What the program itself has is at the end.
#[must_use]
pub fn main_menu() -> Vec<Entry> {
    let end = ["preferences", "shortcuts", "about", "quit"];
    let mut m = only(menu_bar(), &|id| !end.contains(&id));
    m.extend(acts(&["-", "preferences", "shortcuts", "about", "-", "quit"]));
    m
}

/// The same menus everywhere. macOS has Settings, About and Quit in the menu of the program.
#[must_use]
pub fn menu_bar() -> Vec<Entry> {
    let mut file = acts(&["new-tab"]);
    file.push(Entry::Sub("New", vec![named("new-folder", "Folder…"), named("new-file", "File…"), named("new-link", "Symbolic Link…"), named("new-folder-with", "Folder With Selection…")]));
    file.extend(acts(&["-", "open-selected", "open-in-new-tab", "open-in-other", "edit", "open-default", "open-with", "preview", "-", "rename", "duplicate", "delete", "delete-permanently", "-", "get-info"]));
    file.push(Entry::Sub("Tab", acts(&["duplicate-tab", "tab-options", "close-other-tabs"])));
    file.extend(acts(&["-", "close-tab", "quit"]));
    let mut edit = acts(&["clipboard-cut", "clipboard-copy", "clipboard-paste"]);
    edit.push(copy_as_text());
    edit.extend(acts(&["-", "copy-to-other", "move-to-other", "copy-with-options", "copy-to", "move-to", "-", "select-all", "select-invert", "quick-select", "-", "find"]));
    let mut look = acts(&["view-mode::list", "view-mode::icons", "view-mode::columns", "-"]);
    look.extend(view());
    let mut go = acts(&["back", "forward", "go-up", "go-home", "-", "quick-open"]);
    go.push(Entry::Own("favorites"));
    go.push(act("add-favorite"));
    let mut tools = acts(&["compress", "extract", "compare", "checksums", "show-original", "-", "sync", "saved", "workspaces", "-", "terminal", "open-vscode"]);
    tools.extend([Entry::Own("commands"), Entry::Line, act("preferences")]);
    let mut servers = connections_button();
    servers.extend(acts(&["-", "connection-settings", "server-information", "disconnect"]));
    let mut keys = vec![named("ssh-keys", "Manage SSH Keys…"), named("new-key", "New Key…"), named("import-key", "Import Key…")];
    keys.extend(acts(&["-", "known-hosts", "-", "key-settings"]));
    vec![
        Entry::Sub("File", file),
        Entry::Sub("Edit", edit),
        Entry::Sub("View", look),
        Entry::Sub("Go", go),
        Entry::Sub("Connections", servers),
        Entry::Sub("SSH Keys", keys),
        Entry::Sub("Tools", tools),
        Entry::Sub("Help", acts(&["shortcuts", "about"])),
    ]
}

/// Without entries that a front end does not have, and lines with nothing between them.
#[must_use]
pub fn only(menu: Vec<Entry>, has: &dyn Fn(&str) -> bool) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    for e in menu {
        let e = match e {
            Entry::Do { id, .. } if !has(id) => continue,
            Entry::Sub(label, inside) => {
                let inside = only(inside, has);
                if inside.is_empty() {
                    continue;
                }
                Entry::Sub(label, inside)
            }
            Entry::Line if matches!(out.last(), None | Some(Entry::Line)) => continue,
            e => e,
        };
        out.push(e);
    }
    if out.last() == Some(&Entry::Line) {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(menu: &[Entry], out: &mut Vec<&'static str>) {
        for e in menu {
            match e {
                Entry::Do { id, .. } => out.push(id),
                Entry::Sub(_, inside) => all(inside, out),
                _ => {}
            }
        }
    }

    #[test]
    fn keys_are_valid_and_belong_to_one_action() {
        let mut keys = std::collections::HashMap::new();
        for a in ACTIONS {
            assert_eq!(ACTIONS.iter().filter(|b| b.id == a.id).count(), 1, "{}", a.id);
            for k in a.keys.split_whitespace() {
                assert_eq!(Shortcut::parse(k).unwrap().to_string(), k);
                assert_eq!(keys.insert(k, a.id), None, "{k}");
            }
        }
    }

    #[test]
    fn other_keys() {
        crate::options::tests::in_a_file(|_| {
            use crate::options::{get, reset, row_of, set, takes_from};
            set("key:find", "ctrl+alt+j").unwrap();
            settings::forget();
            assert_eq!(get("key:find").unwrap(), "Ctrl+Alt+J");
            assert!(row_of("key:find").unwrap().changed && tip("Find", "find") == "Find (Ctrl+Alt+J)");
            // Ctrl+R goes from Refresh to Find, and back.
            assert_eq!(takes_from("key:find", Some("Ctrl+R")).unwrap().0, "Ctrl+R is used by “Refresh”");
            assert_eq!(takes_from("key:find", Some("<Control>r")).unwrap().0, "Ctrl+R is used by “Refresh”");
            assert!(takes_from("key:find", Some("Ctrl+Alt+J")).is_none() && takes_from("key:find", Some("")).is_none());
            set("key:find", "Ctrl+R").unwrap();
            assert!(keys("reload").is_empty() && tip("Refresh", "reload") == "Refresh");
            assert_eq!(takes_from("key:reload", None).unwrap().0, "Ctrl+R is used by “Find”");
            reset("key:reload").unwrap();
            assert!(keys("find").is_empty() && keys("reload") == ["Ctrl+R"]);
            reset("key:find").unwrap();
            assert!(settings::peek(|s| s.keys.is_empty()));
            for wrong in ["X", "Ctrl+C", "Ctrl+", "Shift+Del"] {
                assert!(set("key:find", wrong).is_err(), "{wrong}");
            }
            assert!(set("key:nothing", "Ctrl+Alt+J").is_err());
            // A command loses them as well.
            settings::update(Change::Commands, |s| s.commands.push([("id", "1"), ("name", "Make"), ("command", "make"), ("shortcut", "Ctrl+Alt+M")].map(|(k, v)| (k.to_string(), v.to_string())).into()));
            assert_eq!(takes_from("key:find", Some("Ctrl+Alt+M")).unwrap().0, "Ctrl+Alt+M is used by “Make”");
            set("key:find", "Ctrl+Alt+M").unwrap();
            assert_eq!(commands::all(List::Commands)[0].shortcut, "");
            set("key:find", "").unwrap();
            settings::forget();
            assert!(keys("find").is_empty());
        });
    }

    #[test]
    fn the_list_of_shortcuts() {
        crate::options::tests::in_a_file(|_| {
            for (id, k) in FIXED {
                let keys = Shortcut::any(k).unwrap();
                assert_eq!(keys.to_string(), *k);
                assert_eq!(with_keys(&keys).unwrap().id, *id);
            }
            assert_eq!(with_keys(&Shortcut::parse("Ctrl+F").unwrap()).unwrap().label, "Find…");
            assert!(with_keys(&Shortcut::parse("Ctrl+Alt+F12").unwrap()).is_none());
            let all = shortcuts();
            assert!(all[0].1.contains(&("Enclosing Folder".into(), "Alt+Up, Backspace".into())));
            assert!(all.iter().any(|(g, a)| *g == TABS && a.contains(&("Go to the Other Pane".into(), "Tab".into()))));
        });
    }

    // Everything can be reached from the menu bar or the menu of a tab, and by its name.
    #[test]
    fn menus_know_every_action() {
        let mut bar = Vec::new();
        all(&menu_bar(), &mut bar);
        all(&tab_menu(), &mut bar);
        for a in ACTIONS {
            let elsewhere = ["change-link", "edit-commands"].contains(&a.id);
            assert!(bar.contains(&a.id) || elsewhere, "{}", a.id);
        }
        let facts = Facts { files: true, folders: true, link: true, archive: true, ..Facts::default() };
        let mut rest = Vec::new();
        for m in [selection_menu(facts), folder_menu(), main_menu()] {
            // A menu that does not fit is not read.
            assert!(m.iter().filter(|e| **e != Entry::Line).count() <= 18, "{m:?}");
            all(&m, &mut rest);
        }
        for id in rest.iter().chain(&bar) {
            assert!(find(id).is_some(), "{id}");
        }
    }

    // An action has one place, and the menu of the toolbar has the menus of the menu bar.
    #[test]
    fn menus_are_alike() {
        let (mut bar, mut main) = (Vec::new(), Vec::new());
        all(&menu_bar(), &mut bar);
        all(&main_menu(), &mut main);
        bar.sort_unstable();
        main.sort_unstable();
        assert_eq!(bar, main);
        bar.dedup();
        assert_eq!(bar.len(), main.len(), "twice in the menus");
        let titles = |m: Vec<Entry>| m.into_iter().filter_map(|e| if let Entry::Sub(t, _) = e { Some(t) } else { None }).collect::<Vec<_>>();
        assert_eq!(titles(main_menu()), titles(menu_bar())[..7]);
    }

    #[test]
    fn menus_of_connections() {
        crate::sites::tests::alone("Host alias\n", |_| {
            let text = |m: Vec<Entry>| {
                let one = |e: Entry| match e {
                    Entry::Do { id, .. } | Entry::Own(id) => id.to_string(),
                    Entry::Heading(t) => format!("[{t}]"),
                    Entry::Site(s) => format!("{}{}", s.title, if s.pinned { "*" } else { "" }),
                    Entry::Line => "-".into(),
                    Entry::Sub(t, _) => t.into(),
                };
                m.into_iter().map(one).collect::<Vec<_>>().join(" ")
            };
            let button = || text(only(live(connections_button()), &|_| true));
            assert_eq!(button(), "manage-connections open-local connect - connections");
            for (host, group) in [("b", "Work/Web"), ("a", "Work"), ("c", "")] {
                let mut d = crate::sites::Draft::load(None);
                d.set("host", host);
                d.set("group", group);
                d.save(true).unwrap();
            }
            crate::sites::visited("a");
            crate::sites::pin(&crate::vfs::Server::new("b"), true);
            assert_eq!(button(), "manage-connections open-local connect - b* a - connections");
            assert_eq!(text(new_tab_menu(true)), "new-tab open-local connect - new-tab-connections");
            assert_eq!(text(connections("new-tab-connections")), "b* a");
            assert_eq!(text(connections("connections")), "c [Work] a [Work / Web] b* [~/.ssh/config] alias");
        });
        crate::sites::tests::alone("", |_| {
            assert_eq!(new_tab_menu(true), [named("new-tab", "Duplicate Connection"), act("open-local"), act("connect")]);
            assert_eq!(new_tab_menu(false)[0], named("new-tab", "Duplicate Tab"));
            assert_eq!(only(live(connections_button()), &|_| true), acts(&["manage-connections", "open-local", "connect"]));
        });
    }

    #[test]
    fn a_front_end_without_an_action() {
        let menu = acts(&["-", "back", "-", "forward", "-", "reload", "-"]);
        assert_eq!(only(menu, &|id| id != "forward"), acts(&["back", "-", "reload"]));
        assert!(only(vec![Entry::Sub("New", acts(&["new-file"]))], &|_| false).is_empty());
    }
}
