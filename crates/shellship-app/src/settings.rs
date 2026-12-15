//! User settings, stored in `$XDG_CONFIG_HOME/shellship/settings.ini` (GKeyFile,
//! so no extra dependencies). Changes are saved at once and announced to
//! listeners, which apply them live (theme CSS, toolbar, file lists).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;

use gtk::glib;

/// What changed, so listeners only redo their part.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Change {
    Theme,
    Toolbar,
    Favorites,
    Transfers,
    Editing,
    /// Open tabs and other window state, saved at close; nothing listens.
    Session,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Density {
    Compact,
    #[default]
    Regular,
    Large,
}

impl Density {
    pub const ALL: [Density; 3] = [Density::Compact, Density::Regular, Density::Large];
    pub fn id(self) -> &'static str {
        match self {
            Density::Compact => "compact",
            Density::Regular => "regular",
            Density::Large => "large",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Density::Compact => "Compact",
            Density::Regular => "Regular",
            Density::Large => "Large",
        }
    }
    pub fn row_height(self) -> u32 {
        match self {
            Density::Compact => 22,
            Density::Regular => 27,
            Density::Large => 33,
        }
    }
    fn parse(s: &str) -> Self {
        Self::ALL.into_iter().find(|d| d.id() == s).unwrap_or_default()
    }
}

/// How toolbar buttons show: icon only, or icon and label.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ToolbarStyle {
    /// Labels on the main actions (Connect, Terminal, Edit, Sync…), icons elsewhere.
    #[default]
    ActionLabels,
    IconsAndLabels,
    IconsOnly,
}

impl ToolbarStyle {
    pub const ALL: [ToolbarStyle; 3] = [ToolbarStyle::ActionLabels, ToolbarStyle::IconsAndLabels, ToolbarStyle::IconsOnly];
    pub fn id(self) -> &'static str {
        match self {
            ToolbarStyle::ActionLabels => "action-labels",
            ToolbarStyle::IconsAndLabels => "icons-and-labels",
            ToolbarStyle::IconsOnly => "icons",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            ToolbarStyle::ActionLabels => "Icons, Labels on Actions",
            ToolbarStyle::IconsAndLabels => "Icons and Labels",
            ToolbarStyle::IconsOnly => "Icons Only",
        }
    }
    pub fn parse(s: &str) -> Self {
        Self::ALL.into_iter().find(|d| d.id() == s).unwrap_or_default()
    }
}

/// Toolbar items, left to right, in the three header-bar zones.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ToolbarLayout {
    pub start: Vec<String>,
    pub center: Vec<String>,
    pub end: Vec<String>,
    pub style: ToolbarStyle,
}

impl Default for ToolbarLayout {
    fn default() -> Self {
        let v = |items: &[&str]| items.iter().map(|s| s.to_string()).collect();
        ToolbarLayout {
            start: v(&["sidebar", "back-forward", "views"]),
            center: v(&["search"]),
            end: v(&["favorites", "connect", "terminal", "edit", "vscode", "sync"]),
            style: ToolbarStyle::default(),
        }
    }
}

impl ToolbarLayout {
    pub fn zone(&self, z: Zone) -> &Vec<String> {
        match z {
            Zone::Start => &self.start,
            Zone::Center => &self.center,
            Zone::End => &self.end,
        }
    }
    pub fn zone_mut(&mut self, z: Zone) -> &mut Vec<String> {
        match z {
            Zone::Start => &mut self.start,
            Zone::Center => &mut self.center,
            Zone::End => &mut self.end,
        }
    }
    pub fn contains(&self, id: &str) -> bool {
        Zone::ALL.iter().any(|z| self.zone(*z).iter().any(|i| i == id))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Zone {
    Start,
    Center,
    End,
}

impl Zone {
    pub const ALL: [Zone; 3] = [Zone::Start, Zone::Center, Zone::End];
    pub fn id(self) -> &'static str {
        match self {
            Zone::Start => "start",
            Zone::Center => "center",
            Zone::End => "end",
        }
    }
    pub fn parse(s: &str) -> Option<Zone> {
        Self::ALL.into_iter().find(|z| z.id() == s)
    }
}

/// A saved set of tabs for both panes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Workspace {
    pub name: String,
    pub panes: Vec<(Vec<String>, u32)>,
    pub active: u32,
}

#[derive(Clone, Debug)]
pub struct Settings {
    /// Theme id, see `theme::PRESETS`, or "system" (ShellShip Dark or Light).
    pub theme: String,
    /// Per-theme colour overrides from the colour editor: theme id → key → #rrggbb.
    pub colors: BTreeMap<String, BTreeMap<String, String>>,
    pub density: Density,
    pub zebra: bool,
    /// File-list text size, percent of the UI font.
    pub list_text: u32,
    pub toolbar: ToolbarLayout,
    /// Favorite folders (local or on servers), as `Location::encode` strings.
    pub favorites: Vec<String>,
    /// Names given to favorites in Edit Favorite (encoded location → name).
    pub favorite_names: BTreeMap<String, String>,
    /// Tabs per pane (encoded locations) and the selected tab, from the last run.
    pub session: Vec<(Vec<String>, u32)>,
    pub active_pane: u32,
    pub show_hidden: bool,
    /// "list", "icons" or "columns".
    pub view_mode: String,
    /// Recently visited folders (encoded), newest first, for Quick Open.
    pub recent: Vec<String>,
    /// Saved sets of tabs.
    pub workspaces: Vec<Workspace>,
    /// File-name encodings of servers that do not use UTF-8: server label → charset.
    pub encodings: BTreeMap<String, String>,
    /// Jobs running at once; more wait in the queue.
    pub transfers_at_once: u32,
    /// Automatic retries after a dropped connection.
    pub transfer_retries: u32,
    /// Send folders as one tar stream (fastest for many small files; needs tar on the server).
    pub tar_folders: bool,
    /// Ask before deleting.
    pub confirm_delete: bool,
    /// Reopen the last tabs at start (else the home folder in both panes).
    pub restore_session: bool,
    /// Ask before quitting while transfers run or wait.
    pub confirm_quit: bool,
    /// Speed limits in KB/s; 0 = none.
    pub upload_limit: u32,
    pub download_limit: u32,
    /// Terminal: "auto", an id from terminal::TERMINALS, or "custom".
    pub terminal: String,
    /// Custom terminal command; {dir}, {cmd} and {cmdline} are filled in.
    pub terminal_custom: String,
    /// Editor command ({file} is filled in), or "auto" (VS Code if installed).
    pub editor: String,
    pub upload_on_save: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: "shellship-dark".into(),
            colors: BTreeMap::new(),
            density: Density::Regular,
            zebra: true,
            list_text: 95,
            toolbar: ToolbarLayout::default(),
            favorites: Vec::new(),
            favorite_names: BTreeMap::new(),
            session: Vec::new(),
            active_pane: 0,
            show_hidden: false,
            view_mode: "list".into(),
            recent: Vec::new(),
            workspaces: Vec::new(),
            encodings: BTreeMap::new(),
            transfers_at_once: 3,
            transfer_retries: 3,
            tar_folders: false,
            confirm_delete: true,
            restore_session: true,
            confirm_quit: true,
            upload_limit: 0,
            download_limit: 0,
            terminal: "auto".into(),
            terminal_custom: String::new(),
            editor: "auto".into(),
            upload_on_save: true,
        }
    }
}

fn path() -> PathBuf {
    if let Ok(p) = std::env::var("SHELLSHIP_SETTINGS") {
        return p.into();
    }
    glib::user_config_dir().join("shellship").join("settings.ini")
}

/// Write a string list that `KeyFile::string_list` reads back (glib's Rust
/// bindings have no setter): escape backslash, separator and control
/// characters, as GKeyFile does.
fn set_list(kf: &glib::KeyFile, group: &str, key: &str, items: &[&str]) {
    let mut raw = String::new();
    for item in items {
        for (i, c) in item.chars().enumerate() {
            match c {
                '\\' => raw.push_str("\\\\"),
                ';' => raw.push_str(r"\;"),
                '\n' => raw.push_str("\\n"),
                '\t' => raw.push_str("\\t"),
                '\r' => raw.push_str("\\r"),
                ' ' if i == 0 => raw.push_str("\\s"),
                c => raw.push(c),
            }
        }
        raw.push(';');
    }
    kf.set_value(group, key, &raw);
}

fn split_list(s: &str) -> Vec<String> {
    s.split(';').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect()
}

impl Settings {
    fn load() -> Settings {
        let mut s = Settings::default();
        let kf = glib::KeyFile::new();
        if kf.load_from_file(path(), glib::KeyFileFlags::NONE).is_err() {
            return s;
        }
        let get = |g: &str, k: &str| kf.string(g, k).ok().map(|v| v.to_string());
        if let Some(v) = get("appearance", "theme") {
            s.theme = v;
        }
        if let Some(v) = get("appearance", "density") {
            s.density = Density::parse(&v);
        }
        if let Ok(v) = kf.boolean("appearance", "zebra") {
            s.zebra = v;
        }
        if let Ok(v) = kf.integer("appearance", "list-text") {
            s.list_text = v.clamp(70, 160) as u32;
        }
        for group in kf.groups().iter() {
            let group = group.as_str();
            if let Some(theme) = group.strip_prefix("colors:") {
                let mut map = BTreeMap::new();
                if let Ok(keys) = kf.keys(group) {
                    for k in keys.iter() {
                        if let Some(v) = get(group, k.as_str()) {
                            map.insert(k.to_string(), v);
                        }
                    }
                }
                s.colors.insert(theme.to_string(), map);
            }
        }
        if let Ok(list) = kf.string_list("places", "favorites") {
            s.favorites = list.iter().map(|v| v.to_string()).collect();
        }
        // Names are kept in step with the favorites list ("" = the folder's own name).
        if let Ok(names) = kf.string_list("places", "favorite-names") {
            for (loc, name) in s.favorites.iter().zip(names.iter()) {
                if !name.is_empty() {
                    s.favorite_names.insert(loc.clone(), name.to_string());
                }
            }
        }
        if let Some(v) = get("places", "view").filter(|v| ["list", "icons", "columns"].contains(&v.as_str())) {
            s.view_mode = v;
        }
        if let Ok(v) = kf.boolean("places", "show-hidden") {
            s.show_hidden = v;
        }
        for pane in 0..2 {
            if let Ok(list) = kf.string_list("session", &format!("pane{pane}")) {
                let selected = kf.integer("session", &format!("pane{pane}-selected")).unwrap_or(0).max(0) as u32;
                s.session.push((list.iter().map(|v| v.to_string()).collect(), selected));
            }
        }
        s.active_pane = kf.integer("session", "active").unwrap_or(0).clamp(0, 1) as u32;
        if let Ok(v) = kf.integer("transfers", "at-once") {
            s.transfers_at_once = v.clamp(1, 16) as u32;
        }
        if let Ok(v) = kf.integer("transfers", "retries") {
            s.transfer_retries = v.clamp(0, 10) as u32;
        }
        if let Ok(v) = kf.boolean("transfers", "tar-folders") {
            s.tar_folders = v;
        }
        if let Ok(v) = kf.integer("transfers", "upload-limit") {
            s.upload_limit = v.max(0) as u32;
        }
        if let Ok(v) = kf.integer("transfers", "download-limit") {
            s.download_limit = v.max(0) as u32;
        }
        if let Some(v) = get("editing", "terminal") {
            s.terminal = v;
        }
        if let Some(v) = get("editing", "terminal-command") {
            s.terminal_custom = v;
        }
        if let Some(v) = get("editing", "editor") {
            s.editor = v;
        }
        if let Ok(v) = kf.boolean("editing", "upload-on-save") {
            s.upload_on_save = v;
        }
        if let Ok(v) = kf.boolean("general", "restore-session") {
            s.restore_session = v;
        }
        if let Ok(v) = kf.boolean("general", "confirm-quit") {
            s.confirm_quit = v;
        }
        if let Ok(v) = kf.boolean("transfers", "confirm-delete") {
            s.confirm_delete = v;
        }
        if let Ok(keys) = kf.keys("encodings") {
            for k in keys.iter() {
                if let Some(v) = get("encodings", k.as_str()) {
                    s.encodings.insert(k.to_string(), v);
                }
            }
        }
        if let Ok(list) = kf.string_list("places", "recent") {
            s.recent = list.iter().map(|v| v.to_string()).collect();
        }
        for group in kf.groups().iter() {
            let Some(name) = group.as_str().strip_prefix("workspace:") else { continue };
            let mut ws = Workspace { name: name.to_string(), panes: Vec::new(), active: kf.integer(group, "active").unwrap_or(0).clamp(0, 1) as u32 };
            for pane in 0..2 {
                let tabs = kf.string_list(group, &format!("pane{pane}")).map(|l| l.iter().map(|v| v.to_string()).collect()).unwrap_or_default();
                let selected = kf.integer(group, &format!("pane{pane}-selected")).unwrap_or(0).max(0) as u32;
                ws.panes.push((tabs, selected));
            }
            s.workspaces.push(ws);
        }
        if kf.has_group("toolbar") {
            let t = &mut s.toolbar;
            if let Some(v) = get("toolbar", "start") {
                t.start = split_list(&v);
            }
            if let Some(v) = get("toolbar", "center") {
                t.center = split_list(&v);
            }
            if let Some(v) = get("toolbar", "end") {
                t.end = split_list(&v);
            }
            if let Some(v) = get("toolbar", "style") {
                t.style = ToolbarStyle::parse(&v);
            }
        }
        s
    }

    fn save(&self) {
        let kf = glib::KeyFile::new();
        kf.set_string("appearance", "theme", &self.theme);
        kf.set_string("appearance", "density", self.density.id());
        kf.set_boolean("appearance", "zebra", self.zebra);
        kf.set_integer("appearance", "list-text", self.list_text as i32);
        for (theme, map) in &self.colors {
            for (k, v) in map {
                kf.set_string(&format!("colors:{theme}"), k, v);
            }
        }
        let t = &self.toolbar;
        kf.set_string("toolbar", "start", &t.start.join(";"));
        kf.set_string("toolbar", "center", &t.center.join(";"));
        kf.set_string("toolbar", "end", &t.end.join(";"));
        kf.set_string("toolbar", "style", t.style.id());
        set_list(&kf, "places", "favorites", &self.favorites.iter().map(String::as_str).collect::<Vec<_>>());
        let names: Vec<&str> = self.favorites.iter().map(|f| self.favorite_names.get(f).map(String::as_str).unwrap_or("")).collect();
        set_list(&kf, "places", "favorite-names", &names);
        kf.set_boolean("places", "show-hidden", self.show_hidden);
        kf.set_string("places", "view", &self.view_mode);
        for (pane, (tabs, selected)) in self.session.iter().enumerate() {
            set_list(&kf, "session", &format!("pane{pane}"), &tabs.iter().map(String::as_str).collect::<Vec<_>>());
            kf.set_integer("session", &format!("pane{pane}-selected"), *selected as i32);
        }
        kf.set_integer("session", "active", self.active_pane as i32);
        set_list(&kf, "places", "recent", &self.recent.iter().map(String::as_str).collect::<Vec<_>>());
        for (server, charset) in &self.encodings {
            kf.set_string("encodings", server, charset);
        }
        for ws in &self.workspaces {
            let group = format!("workspace:{}", ws.name);
            for (pane, (tabs, selected)) in ws.panes.iter().enumerate() {
                set_list(&kf, &group, &format!("pane{pane}"), &tabs.iter().map(String::as_str).collect::<Vec<_>>());
                kf.set_integer(&group, &format!("pane{pane}-selected"), *selected as i32);
            }
            kf.set_integer(&group, "active", ws.active as i32);
        }
        kf.set_integer("transfers", "at-once", self.transfers_at_once as i32);
        kf.set_integer("transfers", "retries", self.transfer_retries as i32);
        kf.set_boolean("transfers", "tar-folders", self.tar_folders);
        kf.set_boolean("transfers", "confirm-delete", self.confirm_delete);
        kf.set_boolean("general", "restore-session", self.restore_session);
        kf.set_boolean("general", "confirm-quit", self.confirm_quit);
        kf.set_string("editing", "terminal", &self.terminal);
        kf.set_string("editing", "terminal-command", &self.terminal_custom);
        kf.set_string("editing", "editor", &self.editor);
        kf.set_boolean("editing", "upload-on-save", self.upload_on_save);
        kf.set_integer("transfers", "upload-limit", self.upload_limit as i32);
        kf.set_integer("transfers", "download-limit", self.download_limit as i32);
        let p = path();
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = kf.save_to_file(&p) {
            eprintln!("shellship: cannot save {}: {e}", p.display());
        }
    }
}

type Listener = Box<dyn Fn(Change) -> bool>;

/// Held by tests that point SHELLSHIP_SETTINGS at their own file (tests run in parallel).
#[cfg(test)]
pub static TEST_ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());

thread_local! {
    static CURRENT: RefCell<Option<Settings>> = const { RefCell::new(None) };
    static LISTENERS: RefCell<Vec<Listener>> = const { RefCell::new(Vec::new()) };
}

/// A copy of the current settings.
pub fn get() -> Settings {
    CURRENT.with(|c| c.borrow_mut().get_or_insert_with(Settings::load).clone())
}

/// Change the settings, save them, and tell the listeners.
pub fn update(change: Change, f: impl FnOnce(&mut Settings)) {
    CURRENT.with(|c| {
        let mut c = c.borrow_mut();
        let s = c.get_or_insert_with(Settings::load);
        f(s);
        s.save();
    });
    // Listeners may read settings or register new listeners: call them
    // with nothing borrowed.
    let listeners = LISTENERS.with(|l| std::mem::take(&mut *l.borrow_mut()));
    let kept: Vec<Listener> = listeners.into_iter().filter(|l| l(change)).collect();
    LISTENERS.with(|l| {
        let mut l = l.borrow_mut();
        let added = std::mem::take(&mut *l);
        *l = kept;
        l.extend(added);
    });
}

/// Call `f` after every change; it returns false to stop listening (for
/// example when the widget it updates is gone).
pub fn listen(f: impl Fn(Change) -> bool + 'static) {
    LISTENERS.with(|l| l.borrow_mut().push(Box::new(f)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let dir = std::env::temp_dir().join(format!("shellship-settings-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.ini");
        let _env = TEST_ENV.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: tests that set this variable hold TEST_ENV.
        unsafe { std::env::set_var("SHELLSHIP_SETTINGS", &file) };
        let mut s = Settings::default();
        s.theme = "midnight".into();
        s.density = Density::Compact;
        s.zebra = false;
        s.colors.entry("midnight".into()).or_default().insert("folder".into(), "#e0761b".into());
        s.toolbar.end = vec!["terminal".into(), "space".into(), "terminal".into()];
        s.toolbar.style = ToolbarStyle::IconsOnly;
        s.favorites = vec!["local|/a;b\\c d".into(), " sftp|h|22|/x".into()];
        s.favorite_names.insert(" sftp|h|22|/x".into(), "Web; root".into());
        s.session = vec![(vec!["local|/".into()], 0), (vec!["local|/tmp".into(), "sftp|h||".into()], 1)];
        s.active_pane = 1;
        s.workspaces = vec![Workspace { name: "deploy".into(), panes: vec![(vec!["local|/x".into()], 0), (vec!["sftp|h||/srv".into(), "local|/".into()], 1)], active: 1 }];
        s.recent = vec!["local|/a".into()];
        s.save();
        let t = Settings::load();
        assert_eq!(t.theme, "midnight");
        assert_eq!(t.density, Density::Compact);
        assert!(!t.zebra);
        assert_eq!(t.colors["midnight"]["folder"], "#e0761b");
        assert_eq!(t.toolbar.end, s.toolbar.end);
        assert_eq!(t.toolbar.start, s.toolbar.start);
        assert_eq!(t.toolbar.style, ToolbarStyle::IconsOnly);
        assert_eq!(t.favorites, s.favorites);
        assert_eq!(t.favorite_names, s.favorite_names);
        assert_eq!(t.session, s.session);
        assert_eq!(t.active_pane, 1);
        assert_eq!(t.workspaces, s.workspaces);
        assert_eq!(t.recent, s.recent);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
