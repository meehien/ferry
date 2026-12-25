//! User settings, stored in `$XDG_CONFIG_HOME/shellship/settings.ini` (GKeyFile
//! format, see keyfile.rs). Changes are saved at once and announced to
//! listeners, which apply them live (theme CSS, toolbar, file lists).

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::commands::List;
use crate::keyfile::KeyFile;
use crate::views::{Folders, View};

/// What changed, so listeners only redo their part.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Change {
    Theme,
    Toolbar,
    Favorites,
    Transfers,
    Editing,
    /// The ".." row, date and size formats.
    Browsing,
    /// How folders are shown, all or some (views.rs).
    Views,
    /// Where the panes are.
    Layout,
    /// The user's own commands, and editors for file types.
    Commands,
    /// The keys of actions.
    Keys,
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
    /// The height for a text of this size in pixels, where the front end draws the rows itself.
    #[must_use]
    pub fn height_for(self, text: f32) -> f32 {
        let lines = match self {
            Density::Compact => 1.55,
            Density::Regular => 1.8,
            Density::Large => 2.3,
        };
        (text * lines).round()
    }
    /// Of the lists with such rows, in the GTK version.
    pub fn css_class(self) -> &'static str {
        match self {
            Density::Compact => "rows-compact",
            Density::Regular => "rows-regular",
            Density::Large => "rows-large",
        }
    }
    pub(crate) fn parse(s: &str) -> Self {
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
    /// Labels under the icons.
    TextUnderIcons,
    IconsOnly,
    /// Labels without icons.
    TextOnly,
}

impl ToolbarStyle {
    pub const ALL: [ToolbarStyle; 5] = [ToolbarStyle::IconsOnly, ToolbarStyle::ActionLabels, ToolbarStyle::IconsAndLabels, ToolbarStyle::TextUnderIcons, ToolbarStyle::TextOnly];
    pub fn id(self) -> &'static str {
        match self {
            ToolbarStyle::ActionLabels => "action-labels",
            ToolbarStyle::IconsAndLabels => "icons-and-labels",
            ToolbarStyle::TextUnderIcons => "text-under-icons",
            ToolbarStyle::IconsOnly => "icons",
            ToolbarStyle::TextOnly => "text",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            ToolbarStyle::ActionLabels => "Icons, Text on Main Buttons",
            ToolbarStyle::IconsAndLabels => "Text Beside Icons",
            ToolbarStyle::TextUnderIcons => "Text Under Icons",
            ToolbarStyle::IconsOnly => "Icons Only",
            ToolbarStyle::TextOnly => "Text Only",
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
    /// Per-item label choices that override the style: id → label shown.
    pub labels: BTreeMap<String, bool>,
    /// It is shown, and on which edge ("top", "bottom", "left", "right").
    pub visible: bool,
    pub position: String,
    /// Its icons are the desktop's, not ShellShip's (GTK and Qt).
    pub desktop_icons: bool,
    /// The menu bar is shown (else its menus are under ☰ in the toolbar).
    pub menu_bar: bool,
    /// The same in GTK, whose programs have none unless one asks for it.
    pub gtk_menu_bar: bool,
    /// The bars are the title bar, and the buttons of the window are in them.
    pub blend: bool,
}

impl ToolbarLayout {
    /// The usual items and texts. Where the bars are stays as it is.
    #[must_use]
    pub fn with_usual_items(&self) -> ToolbarLayout {
        let new = ToolbarLayout::default();
        ToolbarLayout { start: new.start, center: new.center, end: new.end, style: new.style, labels: new.labels, ..self.clone() }
    }
}

impl Default for ToolbarLayout {
    fn default() -> Self {
        let v = |items: &[&str]| items.iter().map(|s| s.to_string()).collect();
        ToolbarLayout {
            start: v(&["sidebar", "back-forward", "reload", "views"]),
            center: Vec::new(),
            end: v(&["favorites", "connections", "terminal", "edit", "vscode", "sync", "search"]),
            style: ToolbarStyle::default(),
            labels: BTreeMap::new(),
            visible: true,
            position: "top".into(),
            desktop_icons: false,
            menu_bar: true,
            gtk_menu_bar: false,
            blend: true,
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
    /// For all buttons: what was chosen for single ones is over.
    pub fn set_style(&mut self, style: ToolbarStyle) {
        self.style = style;
        self.labels.clear();
    }

    /// Whether item `id` shows its label: its own choice, else the style's
    /// (`action_label`: labelled under "Icons, Text on Main Buttons").
    pub fn shows_label(&self, id: &str, action_label: bool) -> bool {
        self.labels.get(id).copied().unwrap_or(match self.style {
            ToolbarStyle::IconsOnly => false,
            ToolbarStyle::ActionLabels => action_label,
            _ => true,
        })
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

/// The list view's columns: left-to-right order, which show in local folders
/// and which on servers. Ids are those of `ColumnLayout::ALL`. Their widths
/// belong to the pane, see `Settings::column_widths`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnLayout {
    pub order: Vec<String>,
    pub local: Vec<String>,
    pub remote: Vec<String>,
}

impl ColumnLayout {
    /// Every column id with its title. Name is always shown.
    pub const ALL: &'static [(&'static str, &'static str)] = &[
        ("name", "Name"),
        ("size", "Size"),
        ("modified", "Modified"),
        ("created", "Created"),
        ("accessed", "Accessed"),
        ("kind", "Kind"),
        ("extension", "Extension"),
        ("tags", "Tags"),
        ("permissions", "Permissions"),
        ("octal", "Octal"),
        ("owner", "Owner"),
        ("group", "Group"),
        ("owner-group", "Owner:Group"),
    ];

    /// Those that local folders, or servers, can have. Files on Windows have
    /// no Unix owner and permissions.
    pub fn of(remote: bool) -> impl Iterator<Item = &'static (&'static str, &'static str)> {
        let unix = remote || !cfg!(windows);
        Self::ALL.iter().filter(move |(id, _)| unix || !matches!(*id, "permissions" | "octal" | "owner" | "group" | "owner-group"))
    }

    /// Shown in local folders, or on servers.
    pub fn shows(&self, id: &str, remote: bool) -> bool {
        id == "name" || Self::of(remote).any(|c| c.0 == id) && self.list(remote).iter().any(|c| c == id)
    }

    pub fn set_shown(&mut self, id: &str, remote: bool, on: bool) {
        let list = self.list_mut(remote);
        list.retain(|c| c != id);
        if on {
            list.push(id.to_string());
        }
    }

    /// The columns shown, besides Name.
    pub fn list(&self, remote: bool) -> &Vec<String> {
        if remote { &self.remote } else { &self.local }
    }

    pub fn list_mut(&mut self, remote: bool) -> &mut Vec<String> {
        if remote { &mut self.remote } else { &mut self.local }
    }

    /// In the settings file: "size:120".
    pub(crate) fn width_list(widths: &BTreeMap<String, i32>) -> Vec<String> {
        widths.iter().map(|(id, px)| format!("{id}:{px}")).collect()
    }

    pub(crate) fn parse_widths(list: Vec<String>) -> BTreeMap<String, i32> {
        list.iter().filter_map(|w| w.split_once(':')).filter_map(|(id, px)| Some((id.to_string(), px.parse::<i32>().ok()?.clamp(30, 2000)))).collect()
    }

    /// The order after a header was dragged: `shown` are the ids of the shown
    /// columns; the hidden ones keep their places.
    pub fn arrange(&mut self, shown: &[String], remote: bool) {
        let mut order = self.full_order();
        let slots: Vec<usize> = (0..order.len()).filter(|&i| self.shows(&order[i], remote) && shown.contains(&order[i])).collect();
        let known = order.clone();
        for (slot, id) in slots.into_iter().zip(shown.iter().filter(|w| known.contains(w))) {
            order[slot] = id.clone();
        }
        self.order = order;
    }

    /// Move a column one place left (-1) or right (+1) past the next column
    /// shown in this mode; hidden columns keep their places around it.
    pub fn move_shown(&mut self, id: &str, remote: bool, step: isize) {
        let mut order = self.full_order();
        let shown: Vec<usize> = (0..order.len()).filter(|&i| self.shows(&order[i], remote)).collect();
        let Some(k) = shown.iter().position(|&i| order[i] == id) else { return };
        let Some(&other) = k.checked_add_signed(step).and_then(|j| shown.get(j)) else { return };
        let item = order.remove(shown[k]);
        order.insert(other, item);
        self.order = order;
    }

    /// The saved order, completed with any column it misses (new in a later
    /// version) and without unknown ids.
    pub fn full_order(&self) -> Vec<String> {
        let known = |id: &str| Self::ALL.iter().any(|(k, _)| *k == id);
        let mut out: Vec<String> = Vec::new();
        for id in self.order.iter().filter(|id| known(id)) {
            if !out.contains(id) {
                out.push(id.clone());
            }
        }
        for (id, _) in Self::ALL {
            if !out.iter().any(|c| c == id) {
                out.push(id.to_string());
            }
        }
        out
    }
}

impl Default for ColumnLayout {
    fn default() -> Self {
        let v = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        ColumnLayout {
            order: Self::ALL.iter().map(|(id, _)| id.to_string()).collect(),
            local: v(&["size", "modified", "kind"]),
            remote: v(&["size", "modified", "permissions", "owner"]),
        }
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
    /// Qt version: one of the themes, or "desktop" for the colours that the desktop gives.
    pub qt_theme: String,
    /// Qt version, with the desktop's colours: the highlight (selection) colour as #rrggbb, or empty for the desktop's.
    pub highlight: String,
    /// The main window: size and maximized state (both front ends), and Qt's
    /// saveGeometry() record as base64 (also holds the position, which only X11 honours).
    pub window_size: (i32, i32),
    pub window_maximized: bool,
    pub qt_geometry: String,
    /// Per-theme colour overrides from the colour editor: theme id → key → #rrggbb.
    pub colors: BTreeMap<String, BTreeMap<String, String>>,
    pub zebra: bool,
    /// The tabs share the whole width of their pane; None: as the theme has it.
    pub wide_tabs: Option<bool>,
    /// How a tab shows its colour: an id of `tablook::STYLES`.
    pub tab_colours: String,
    /// How the menu All Connections shows its groups: an id of `sites::GROUP_STYLES`.
    pub connection_groups: String,
    /// The line under each pane; without it one only shows while something runs.
    pub status_bar: bool,
    /// File-list text size, percent of the UI font.
    pub list_text: u32,
    pub toolbar: ToolbarLayout,
    /// Favorites: folders (local or on servers) and pairs for both panes, as places.rs writes them.
    pub favorites: Vec<String>,
    /// Names given to favorites (the favorite → its name).
    pub favorite_names: BTreeMap<String, String>,
    /// The icons of those that have one of their own.
    pub favorite_icons: BTreeMap<String, String>,
    /// Folders of the system (Documents, Downloads…) that the user took from the favorites, encoded.
    pub hidden_places: Vec<String>,
    /// Tabs per pane (encoded locations) and the selected tab, from the last run.
    pub session: Vec<(Vec<String>, u32)>,
    pub active_pane: u32,
    /// "side" by side, "stacked" one above the other, or only "one" of the panes.
    pub panes: String,
    /// What typing in a list does: "filter" it, or "jump" to a name.
    pub typing: String,
    /// How folders are shown that have no options of their own.
    pub view: View,
    /// Folders that have.
    pub folders: Folders,
    /// A ".." row at the top of file lists, for the enclosing folder.
    pub parent_row: bool,
    /// Recently visited folders (encoded), newest first, for Quick Open.
    pub recent: Vec<String>,
    /// How often connections are used: label → score and when that was, in seconds (sites.rs).
    pub visits: BTreeMap<String, (f64, i64)>,
    /// Groups of connections that are folded in the lists.
    pub folded: Vec<String>,
    /// Saved sets of tabs.
    pub workspaces: Vec<Workspace>,
    /// Syncs and searches with a name (saved.rs).
    pub saved: Vec<BTreeMap<String, String>>,
    /// Widths of columns that the user dragged, for the left (or upper) pane and the other one.
    pub column_widths: [BTreeMap<String, i32>; 2],
    /// What belongs to one connection: server label → id → value (see sites.rs).
    pub servers: BTreeMap<String, BTreeMap<String, String>>,
    /// Jobs running at once; more wait in the queue.
    pub transfers_at_once: u32,
    /// Automatic retries after a dropped connection.
    pub transfer_retries: u32,
    /// When all transfers are done (afterwards.rs).
    pub notify_after: bool,
    pub disconnect_after: bool,
    /// How much of the connections goes in the log (log.rs).
    pub log_level: String,
    /// Send folders as one tar stream (fastest for many small files; needs tar on the server).
    pub tar_folders: bool,
    /// Write a file under another name until it is complete.
    pub temporary_names: bool,
    /// Which files copies take, and what they get (copying.rs).
    pub copying: crate::copying::Copying,
    /// Ask before deleting.
    pub confirm_delete: bool,
    /// Ask before a connection or a workspace is deleted.
    pub confirm_remove: bool,
    /// Names that exist at the target: "ask", or the answer (see `fileops::Resolve`).
    pub taken_names: String,
    /// Keys that the user chose, by action; "": none.
    pub keys: BTreeMap<String, String>,
    /// Reopen the last tabs at start (else the home folder in both panes).
    pub restore_session: bool,
    /// Ask before quitting while transfers run or wait.
    pub confirm_quit: bool,
    /// Which front end `shellship` starts: "auto" (Qt on KDE Plasma and LXQt, GTK
    /// elsewhere), "gtk" or "qt".
    pub front_end: String,
    /// What carries connections: "auto", "openssh" or "builtin" (see `engine`).
    pub ssh_engine: String,
    /// ShellShip's encrypted key store is in use.
    pub key_store: bool,
    /// Where its keys are; empty: the usual place.
    pub key_store_folder: String,
    /// Keys that only the connections offer which choose them, as in a connection's "key-file".
    pub kept_keys: Vec<String>,
    /// Files: "Today 09:14" and "Yesterday" instead of full dates.
    pub relative_dates: bool,
    /// Files: sizes in KiB/MiB (1024) instead of KB/MB (1000).
    pub binary_sizes: bool,
    /// Speed limits in KB/s; 0 = none.
    pub upload_limit: u32,
    pub download_limit: u32,
    /// Terminal: "auto", an id from terminal::TERMINALS, or "custom".
    pub terminal: String,
    /// Command lines of terminals that the user changed, by id ("custom" too).
    pub terminal_lines: BTreeMap<String, String>,
    /// The user's own commands, and editors for file types (commands.rs).
    pub commands: Vec<BTreeMap<String, String>>,
    pub editors: Vec<BTreeMap<String, String>>,
    /// Editor command line (see cmdline.rs), or "auto" (VS Code if installed).
    pub editor: String,
    /// The command that compares two files; "auto": the first that is installed.
    pub compare: String,
    /// The commands of Open in VS Code, for a folder here and one on a server; "auto": edit::ready_folder.
    pub vscode: String,
    pub vscode_server: String,
    /// More options for the ssh of a terminal.
    pub terminal_ssh: String,
    pub upload_on_save: bool,
    /// Double-click on a file: "edit" (the editor above) or "open" (the default application).
    pub double_click: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: "shellship-dark".into(),
            highlight: String::new(),
            window_size: (1280, 800),
            window_maximized: false,
            qt_geometry: String::new(),
            colors: BTreeMap::new(),
            zebra: false,
            wide_tabs: None,
            tab_colours: "bar".into(),
            connection_groups: "shaded".into(),
            status_bar: true,
            list_text: 100,
            qt_theme: "desktop".into(),
            toolbar: ToolbarLayout::default(),
            favorites: Vec::new(),
            favorite_names: BTreeMap::new(),
            favorite_icons: BTreeMap::new(),
            hidden_places: Vec::new(),
            session: Vec::new(),
            active_pane: 0,
            panes: "side".into(),
            typing: "filter".into(),
            view: View::default(),
            folders: Folders::new(),
            parent_row: true,
            recent: Vec::new(),
            visits: BTreeMap::new(),
            folded: Vec::new(),
            workspaces: Vec::new(),
            saved: Vec::new(),
            column_widths: Default::default(),
            servers: BTreeMap::new(),
            transfers_at_once: 3,
            transfer_retries: 10,
            notify_after: true,
            disconnect_after: false,
            log_level: "normal".into(),
            tar_folders: false,
            temporary_names: true,
            copying: Default::default(),
            confirm_delete: true,
            confirm_remove: true,
            taken_names: "ask".into(),
            keys: BTreeMap::new(),
            restore_session: true,
            confirm_quit: true,
            front_end: "auto".into(),
            ssh_engine: "auto".into(),
            key_store: false,
            key_store_folder: String::new(),
            kept_keys: Vec::new(),
            relative_dates: true,
            binary_sizes: false,
            upload_limit: 0,
            download_limit: 0,
            terminal: "auto".into(),
            terminal_lines: BTreeMap::new(),
            commands: Vec::new(),
            editors: Vec::new(),
            editor: "auto".into(),
            compare: "auto".into(),
            vscode: "auto".into(),
            vscode_server: "auto".into(),
            terminal_ssh: String::new(),
            upload_on_save: true,
            double_click: "edit".into(),
        }
    }
}

/// Bumped when a default changes for existing settings files (see load).
const SETTINGS_VERSION: i32 = 8;

/// Groups with a number each: command:1, command:2, …
const LISTS: [(&str, List); 2] = [("command", List::Commands), ("editor", List::Editors)];

fn path() -> PathBuf {
    if let Ok(p) = std::env::var("SHELLSHIP_SETTINGS") {
        return p.into();
    }
    shellship_core::private::portable_dir().map_or_else(|| crate::util::config_dir().join("shellship"), PathBuf::from).join("settings.ini")
}

/// Where relative paths of the user start, see places.rs.
pub(crate) fn folder() -> PathBuf {
    let own = std::env::var_os("SHELLSHIP_SETTINGS").is_none().then(shellship_core::private::portable_dir).flatten();
    own.map_or_else(path, PathBuf::from).parent().map(PathBuf::from).unwrap_or_default()
}

fn split_list(s: &str) -> Vec<String> {
    s.split(';').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect()
}

impl Settings {
    fn load() -> Settings {
        // Without it a test would read the user's settings, or those of a test beside it.
        #[cfg(test)]
        assert!(TEST_ENV.try_lock().is_err(), "a test that reads the settings has to hold TEST_ENV");
        KeyFile::load(path()).map_or_else(|_| Settings::default(), |kf| Settings::read(&kf))
    }

    fn read(kf: &KeyFile) -> Settings {
        let mut s = Settings::default();
        for o in crate::options::OPTIONS.iter() {
            o.load(kf, &mut s);
        }
        let get = |g: &str, k: &str| kf.string(g, k).ok().map(|v| v.to_string());
        if let (Ok(w), Ok(h)) = (kf.integer("window", "width"), kf.integer("window", "height")) {
            s.window_size = (w.clamp(400, 10000), h.clamp(300, 10000));
        }
        if let Ok(v) = kf.boolean("window", "maximized") {
            s.window_maximized = v;
        }
        if let Some(v) = get("window", "qt-geometry") {
            s.qt_geometry = v;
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
        s.wide_tabs = kf.boolean("appearance", "wide-tabs").ok();
        if let Ok(list) = kf.string_list("places", "favorites") {
            s.favorites = list.iter().map(|v| v.to_string()).collect();
        }
        if let Ok(list) = kf.string_list("places", "hidden") {
            s.hidden_places = list.iter().map(|v| v.to_string()).collect();
        }
        // Names are kept in step with the favorites list ("" = the folder's own name).
        if let Ok(names) = kf.string_list("places", "favorite-names") {
            for (loc, name) in s.favorites.iter().zip(names.iter()) {
                if !name.is_empty() {
                    s.favorite_names.insert(loc.clone(), name.to_string());
                }
            }
        }
        if let Ok(icons) = kf.string_list("places", "favorite-icons") {
            let own = s.favorites.iter().zip(icons.iter()).filter(|(_, i)| crate::signs::label(i).is_some());
            s.favorite_icons = own.map(|(loc, i)| (loc.clone(), i.to_string())).collect();
        }
        let strings = |key: &str| kf.string_list("columns", key).ok().map(|l| l.iter().map(|v| v.to_string()).collect::<Vec<_>>());
        if let Some(order) = strings("order") {
            s.view.columns.order = order;
        }
        if let Some(local) = strings("local") {
            s.view.columns.local = local;
        }
        if let Some(remote) = strings("remote") {
            s.view.columns.remote = remote;
        }
        // Both panes had the same widths before.
        let left = strings("widths").unwrap_or_default();
        let right = strings("widths-right").unwrap_or_else(|| left.clone());
        s.column_widths = [left, right].map(ColumnLayout::parse_widths);
        s.folders = kf.groups().iter().filter(|g| g.starts_with("folder:")).filter_map(|g| crate::views::read(kf, g)).collect();
        // Version 2 made "show hidden files" the default (user, 2026-12-15):
        // files saved before then had it off by default, so turn it on once.
        if kf.integer("general", "settings-version").unwrap_or(1) < 2 {
            s.view.show_hidden = true;
        }
        for (key, line) in s.programs_mut() {
            if let Some(v) = get("editing", key).filter(|v| !v.trim().is_empty()) {
                *line = v;
            }
        }
        for pane in 0..2 {
            if let Ok(list) = kf.string_list("session", &format!("pane{pane}")) {
                let selected = kf.integer("session", &format!("pane{pane}-selected")).unwrap_or(0).max(0) as u32;
                s.session.push((list.iter().map(|v| v.to_string()).collect(), selected));
            }
        }
        s.active_pane = kf.integer("session", "active").unwrap_or(0).clamp(0, 1) as u32;
        // Until version 3 these two had groups of their own: server = value.
        for (group, id) in [("encodings", "encoding"), ("protocols", "protocol")] {
            for label in kf.keys(group).unwrap_or_default() {
                if let Some(v) = get(group, &label).filter(|v| crate::sites::is_value(id, v)) {
                    s.servers.entry(label).or_default().insert(id.into(), v);
                }
            }
        }
        for group in kf.groups().iter() {
            let Some(label) = group.strip_prefix("server:") else { continue };
            let own: BTreeMap<String, String> = kf.keys(group).unwrap_or_default().into_iter()
                .filter_map(|k| Some((k.clone(), get(group, &k)?))).filter(|(k, v)| crate::sites::is_value(k, v)).collect();
            if !own.is_empty() {
                s.servers.entry(label.to_string()).or_default().extend(own);
            }
        }
        // Until version 4 only the custom terminal had a line.
        if let Some(line) = get("editing", "terminal-command").filter(|l| !l.is_empty()) {
            s.terminal_lines.insert("custom".into(), line);
        }
        for id in kf.keys("terminals").unwrap_or_default() {
            if let Some(line) = get("terminals", &id) {
                s.terminal_lines.insert(id, line);
            }
        }
        for group in kf.groups().iter() {
            for (kind, list) in LISTS {
                if group.strip_prefix(kind).is_some_and(|n| n.starts_with(':')) {
                    let values = kf.keys(group).unwrap_or_default().into_iter().filter_map(|k| Some((k.clone(), get(group, &k)?))).collect();
                    match list {
                        List::Commands => &mut s.commands,
                        List::Editors => &mut s.editors,
                    }
                    .extend(crate::commands::read(list, values));
                }
            }
        }
        for id in kf.keys("shortcuts").unwrap_or_default() {
            if let Some(keys) = get("shortcuts", &id).filter(|k| crate::actions::find(&id).is_some() && (k.is_empty() || crate::shortcut::Shortcut::parse(k).is_ok())) {
                s.keys.insert(id, keys);
            }
        }
        for group in kf.groups().iter().filter(|g| g.starts_with("saved:")) {
            let values: BTreeMap<String, String> = kf.keys(group).unwrap_or_default().into_iter().filter_map(|k| Some((k.clone(), get(group, &k)?))).collect();
            if values.get("name").is_some_and(|n| !n.is_empty()) {
                s.saved.push(values);
            }
        }
        if let Ok(list) = kf.string_list("general", "keys-only-where-chosen") {
            s.kept_keys = list.iter().map(|v| v.to_string()).collect();
        }
        if let Ok(list) = kf.string_list("places", "recent") {
            s.recent = list.iter().map(|v| v.to_string()).collect();
        }
        if let Ok(list) = kf.string_list("places", "visits") {
            // "score|when|label"
            s.visits = list.iter().filter_map(|v| {
                let mut f = v.splitn(3, '|');
                let (score, at) = (f.next()?.parse::<f64>().ok().filter(|n| n.is_finite())?, f.next()?.parse().ok()?);
                Some((f.next()?.to_string(), (score, at)))
            }).collect();
        }
        if let Ok(list) = kf.string_list("places", "folded") {
            s.folded = list.iter().map(|v| v.to_string()).collect();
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
            if let Some(v) = get("toolbar", "labels") {
                t.labels = split_list(&v).iter().filter_map(|e| e.split_once(':')).map(|(id, on)| (id.to_string(), on == "1")).collect();
            }
            if let Some(v) = get("toolbar", "visible") {
                t.visible = v != "false";
            }
            if let Some(v) = get("toolbar", "menu-bar") {
                t.menu_bar = v != "false";
            }
        }
        // Until version 5 rows had two colours, and the search was in the middle of the toolbar.
        if kf.integer("general", "settings-version").unwrap_or(1) < 5 {
            s.zebra = false;
            // It was the usual number, and used up in 12 seconds.
            if s.transfer_retries == 3 {
                s.transfer_retries = 10;
            }
            // 95 % of the desktop's text was what is 100 % now.
            s.list_text = ((s.list_text as f32 / 0.95 / 5.0).round() as u32 * 5).clamp(70, 160);
            let (t, new) = (&mut s.toolbar, ToolbarLayout::default());
            if t.start == ["sidebar", "back-forward", "views"] && t.center == ["search"] && t.end == ["favorites", "connect", "terminal", "edit", "vscode", "sync"] {
                (t.center, t.end) = (new.center, new.end);
            }
        }
        // Until version 6 there was no menu of connections.
        if kf.integer("general", "settings-version").unwrap_or(1) < 6 {
            let (t, new) = (&mut s.toolbar, ToolbarLayout::default());
            if t.start == ["sidebar", "back-forward", "views"] && t.center == new.center && t.end == ["favorites", "connect", "terminal", "edit", "vscode", "sync", "search"] {
                t.end = new.end;
            }
        }
        // Until version 8 the toolbar had no Refresh.
        if kf.integer("general", "settings-version").unwrap_or(1) < 8 && !s.toolbar.contains("reload") {
            let start = &mut s.toolbar.start;
            let at = start.iter().position(|i| i == "back-forward").map_or(start.len(), |n| n + 1);
            start.insert(at, "reload".into());
        }
        crate::tablook::colours_to_connections(&mut s);
        s
    }

    /// The command lines of the programs that ShellShip starts, as they are stored.
    fn programs_mut(&mut self) -> [(&'static str, &mut String); 4] {
        [("editor", &mut self.editor), ("compare", &mut self.compare), ("vscode", &mut self.vscode), ("vscode-server", &mut self.vscode_server)]
    }

    fn write(&self) -> KeyFile {
        let kf = KeyFile::new();
        for o in crate::options::OPTIONS.iter() {
            o.save(&kf, self);
        }
        kf.set_integer("window", "width", self.window_size.0);
        kf.set_integer("window", "height", self.window_size.1);
        kf.set_boolean("window", "maximized", self.window_maximized);
        kf.set_string("window", "qt-geometry", &self.qt_geometry);
        for (theme, map) in &self.colors {
            for (k, v) in map {
                kf.set_string(&format!("colors:{theme}"), k, v);
            }
        }
        for (key, line) in self.clone().programs_mut() {
            kf.set_string("editing", key, line);
        }
        let t = &self.toolbar;
        kf.set_string("toolbar", "start", &t.start.join(";"));
        kf.set_string("toolbar", "center", &t.center.join(";"));
        kf.set_string("toolbar", "end", &t.end.join(";"));
        let labels: Vec<String> = t.labels.iter().map(|(id, on)| format!("{id}:{}", u8::from(*on))).collect();
        kf.set_string("toolbar", "labels", &labels.join(";"));
        kf.set_boolean("toolbar", "visible", t.visible);
        kf.set_boolean("toolbar", "menu-bar", t.menu_bar);
        if let Some(on) = self.wide_tabs {
            kf.set_boolean("appearance", "wide-tabs", on);
        }
        kf.set_string_list("places", "favorites", &self.favorites.iter().map(String::as_str).collect::<Vec<_>>());
        kf.set_string_list("places", "hidden", &self.hidden_places.iter().map(String::as_str).collect::<Vec<_>>());
        let names: Vec<&str> = self.favorites.iter().map(|f| self.favorite_names.get(f).map(String::as_str).unwrap_or("")).collect();
        kf.set_string_list("places", "favorite-names", &names);
        let icons: Vec<&str> = self.favorites.iter().map(|f| self.favorite_icons.get(f).map_or("", String::as_str)).collect();
        kf.set_string_list("places", "favorite-icons", &icons);
        let c = &self.view.columns;
        kf.set_string_list("columns", "order", &c.order.iter().map(String::as_str).collect::<Vec<_>>());
        kf.set_string_list("columns", "local", &c.local.iter().map(String::as_str).collect::<Vec<_>>());
        kf.set_string_list("columns", "remote", &c.remote.iter().map(String::as_str).collect::<Vec<_>>());
        for (key, widths) in ["widths", "widths-right"].iter().zip(&self.column_widths) {
            kf.set_string_list("columns", key, &ColumnLayout::width_list(widths).iter().map(String::as_str).collect::<Vec<_>>());
        }
        for (i, (place, own)) in self.folders.iter().enumerate() {
            crate::views::write(&kf, &format!("folder:{}", i + 1), place, own);
        }
        for (pane, (tabs, selected)) in self.session.iter().enumerate() {
            kf.set_string_list("session", &format!("pane{pane}"), &tabs.iter().map(String::as_str).collect::<Vec<_>>());
            kf.set_integer("session", &format!("pane{pane}-selected"), *selected as i32);
        }
        kf.set_integer("session", "active", self.active_pane as i32);
        kf.set_string_list("general", "keys-only-where-chosen", &self.kept_keys.iter().map(String::as_str).collect::<Vec<_>>());
        kf.set_string_list("places", "recent", &self.recent.iter().map(String::as_str).collect::<Vec<_>>());
        let visits: Vec<String> = self.visits.iter().map(|(label, (score, at))| format!("{score:.3}|{at}|{label}")).collect();
        kf.set_string_list("places", "visits", &visits.iter().map(String::as_str).collect::<Vec<_>>());
        kf.set_string_list("places", "folded", &self.folded.iter().map(String::as_str).collect::<Vec<_>>());
        for ws in &self.workspaces {
            let group = format!("workspace:{}", ws.name);
            for (pane, (tabs, selected)) in ws.panes.iter().enumerate() {
                kf.set_string_list(&group, &format!("pane{pane}"), &tabs.iter().map(String::as_str).collect::<Vec<_>>());
                kf.set_integer(&group, &format!("pane{pane}-selected"), *selected as i32);
            }
            kf.set_integer(&group, "active", ws.active as i32);
        }
        kf.set_integer("general", "settings-version", SETTINGS_VERSION);
        for (id, keys) in &self.keys {
            kf.set_string("shortcuts", id, keys);
        }
        for (id, line) in &self.terminal_lines {
            kf.set_string("terminals", id, line);
        }
        for (i, values) in self.saved.iter().enumerate() {
            for (id, v) in values {
                kf.set_string(&format!("saved:{}", i + 1), id, v);
            }
        }
        for (kind, list) in LISTS {
            for (i, f) in if list == List::Commands { &self.commands } else { &self.editors }.iter().enumerate() {
                for (id, v) in f {
                    kf.set_string(&format!("{kind}:{}", i + 1), id, v);
                }
            }
        }
        for (server, own) in &self.servers {
            for (id, v) in own {
                kf.set_string(&format!("server:{server}"), id, v);
            }
        }
        kf
    }

    fn save(&self) {
        if ALONE.get() {
            return;
        }
        let kf = self.write();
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

/// Held by tests (here and in the front ends) that point SHELLSHIP_SETTINGS at
/// their own file, since tests run in parallel.
#[doc(hidden)]
pub static TEST_ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());

thread_local! {
    static CURRENT: RefCell<Option<Settings>> = const { RefCell::new(None) };
    static LISTENERS: RefCell<Vec<Listener>> = const { RefCell::new(Vec::new()) };
    static ALONE: Cell<bool> = const { Cell::new(false) };
}

/// Neither the user's settings nor a file: what is set stays in this process.
/// (At startup, for programs that take all from their command line.)
pub fn alone() {
    ALONE.set(true);
    CURRENT.with(|c| *c.borrow_mut() = Some(Settings::default()));
}

/// A copy of the current settings.
pub fn get() -> Settings {
    CURRENT.with(|c| c.borrow_mut().get_or_insert_with(Settings::load).clone())
}

/// Part of the current settings, without a copy of all.
pub fn peek<T>(f: impl FnOnce(&Settings) -> T) -> T {
    CURRENT.with(|c| {
        if c.borrow().is_none() {
            *c.borrow_mut() = Some(Settings::load());
        }
        f(c.borrow().as_ref().expect("just loaded"))
    })
}

/// Read the file again (tests).
#[cfg(test)]
pub(crate) fn forget() {
    CURRENT.with(|c| *c.borrow_mut() = None);
}

/// Groups about this computer's window and history.
const OWN: [&str; 2] = ["window", "session"];

/// Write all settings to a file for another computer: without the window's
/// place, the open tabs and the recent folders.
pub fn export(file: &std::path::Path) -> Result<(), String> {
    let mut s = get();
    s.recent.clear();
    s.visits.clear();
    s.kept_keys.clear();
    let kf = s.write();
    let out = KeyFile::new();
    for g in kf.groups().iter().filter(|g| !OWN.contains(&g.as_str())) {
        for k in kf.keys(g).unwrap_or_default() {
            if let Ok(v) = kf.value(g, &k) {
                out.set_value(g, &k, &v);
            }
        }
    }
    out.save_to_file(file).map_err(|e| format!("Can't write {}: {e}", file.display()))
}

/// Replace all settings with those of an exported file, except what is about
/// this computer: window, tabs, recent folders and the key store. The
/// settings from before are kept next to the settings file.
pub fn import(file: &std::path::Path) -> Result<(), String> {
    let kf = KeyFile::load(file).map_err(|e| format!("Can't read {}: {e}", file.display()))?;
    if kf.integer("general", "settings-version").is_err() {
        return Err(format!("{} is not a file with ShellShip's settings", file.display()));
    }
    let old = get();
    let backup = path().with_extension("before-import.ini");
    old.write().save_to_file(&backup).map_err(|e| format!("Can't write {}: {e}", backup.display()))?;
    let new = Settings {
        window_size: old.window_size,
        window_maximized: old.window_maximized,
        qt_geometry: old.qt_geometry,
        session: old.session,
        active_pane: old.active_pane,
        recent: old.recent,
        visits: old.visits,
        key_store: old.key_store,
        key_store_folder: old.key_store_folder.clone(),
        kept_keys: old.kept_keys,
        ..Settings::read(&kf)
    };
    update(Change::Session, |s| *s = new);
    for change in [Change::Theme, Change::Toolbar, Change::Favorites, Change::Transfers, Change::Editing, Change::Commands, Change::Browsing, Change::Views, Change::Layout, Change::Keys] {
        update(change, |_| {});
    }
    Ok(())
}

/// Change the settings, save them, and tell the listeners.
pub fn update(change: Change, f: impl FnOnce(&mut Settings)) {
    CURRENT.with(|c| {
        let mut c = c.borrow_mut();
        let s = c.get_or_insert_with(Settings::load);
        f(s);
        s.save();
        if change == Change::Browsing {
            crate::fmt::apply(s);
        }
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
        s.view.density = Density::Compact;
        s.zebra = true;
        s.colors.entry("midnight".into()).or_default().insert("folder".into(), "#e0761b".into());
        s.toolbar.end = vec!["terminal".into(), "space".into(), "terminal".into()];
        s.toolbar.style = ToolbarStyle::IconsOnly;
        s.toolbar.labels.insert("sync".into(), true);
        s.toolbar.labels.insert("connect".into(), false);
        s.toolbar.visible = false;
        s.toolbar.menu_bar = false;
        s.toolbar.blend = false;
        s.toolbar.position = "left".into();
        s.favorites = vec!["local|/a;b\\c d".into(), " sftp|h|22|/x".into()];
        s.favorite_names.insert(" sftp|h|22|/x".into(), "Web; root".into());
        s.favorite_icons.insert(" sftp|h|22|/x".into(), "nvr".into());
        s.view.columns.order = vec!["size".into(), "name".into(), "owner".into()];
        s.view.columns.local = vec![];
        s.view.columns.set_shown("owner", true, false);
        s.column_widths[0].insert("size".into(), 120);
        s.column_widths[1].insert("kind".into(), 90);
        s.session = vec![(vec!["local|/".into()], 0), (vec!["local|/tmp".into(), "sftp|h||".into()], 1)];
        s.active_pane = 1;
        s.workspaces = vec![Workspace { name: "deploy".into(), panes: vec![(vec!["local|/x".into()], 0), (vec!["sftp|h||/srv".into(), "local|/".into()], 1)], active: 1 }];
        s.recent = vec!["local|/a".into()];
        s.folded = vec!["Work/A;b".into()];
        s.save();
        let t = Settings::load();
        assert_eq!(t.theme, "midnight");
        assert_eq!(t.view.density, Density::Compact);
        assert!(t.zebra);
        assert_eq!(t.colors["midnight"]["folder"], "#e0761b");
        assert_eq!(t.toolbar.end, s.toolbar.end);
        assert_eq!(t.toolbar.start, s.toolbar.start);
        assert_eq!(t.toolbar.style, ToolbarStyle::IconsOnly);
        assert_eq!(t.toolbar.labels, s.toolbar.labels);
        assert!(!t.toolbar.visible && !t.toolbar.menu_bar && !t.toolbar.blend && t.toolbar.position == "left");
        assert!(!t.toolbar.shows_label("connect", true) && t.toolbar.shows_label("sync", false));
        assert_eq!(t.favorites, s.favorites);
        assert_eq!((t.favorite_names, t.favorite_icons), (s.favorite_names, s.favorite_icons));
        assert_eq!(t.view, s.view);
        let columns = &t.view.columns;
        assert!(!columns.shows("owner", true) && columns.shows("permissions", true) && columns.shows("name", false));
        // Columns missing from a saved order (added in a later version) are appended.
        let full = columns.full_order();
        assert_eq!(&full[..4], ["size", "name", "owner", "modified"]);
        assert_eq!(full.len(), ColumnLayout::ALL.len());
        assert_eq!((ColumnLayout::of(true).count(), ColumnLayout::of(false).count()), (full.len(), full.len() - if cfg!(windows) { 5 } else { 0 }));

        // Moving skips columns hidden in this mode: locally (size, modified,
        // kind shown) "kind" goes left past "modified", not past the hidden
        // created/accessed.
        let shown = |c: &ColumnLayout, remote: bool| c.full_order().into_iter().filter(|id| c.shows(id, remote)).collect::<Vec<_>>();
        let mut c = ColumnLayout::default();
        assert_eq!(shown(&c, false), ["name", "size", "modified", "kind"]);
        assert_eq!(shown(&c, true), ["name", "size", "modified", "permissions", "owner"]);
        c.move_shown("kind", false, -1);
        assert_eq!(shown(&c, false), ["name", "size", "kind", "modified"]);
        c.move_shown("size", false, 1);
        assert_eq!(shown(&c, false), ["name", "kind", "size", "modified"]);
        // On servers kind is hidden: owner moves left past permissions.
        c.move_shown("owner", true, -1);
        assert_eq!(shown(&c, true), ["name", "size", "modified", "owner", "permissions"]);
        // Edges and hidden columns: no change.
        let before = c.order.clone();
        c.move_shown("name", false, -1);
        c.move_shown("owner", false, 1);
        assert_eq!(c.order, before);
        assert_eq!(t.session, s.session);
        assert_eq!(t.active_pane, 1);
        assert_eq!(t.workspaces, s.workspaces);
        assert_eq!(t.recent, s.recent);
        assert_eq!(t.folded, s.folded);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn hidden_files_on_after_upgrade() {
        let _env = TEST_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("shellship-upgrade-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.ini");
        // SAFETY: tests that set this variable hold TEST_ENV.
        unsafe { std::env::set_var("SHELLSHIP_SETTINGS", &file) };
        // Saved by an older version: hidden files off, no settings-version.
        std::fs::write(&file, "[places]\nshow-hidden=false\n").unwrap();
        let s = Settings::load();
        assert!(s.view.show_hidden, "turned on once by the upgrade");
        assert!(s.view.folders_first && s.relative_dates && !s.binary_sizes);
        // Version 2 kept two options of servers in groups of their own.
        std::fs::write(&file, "[general]\nsettings-version=2\n[encodings]\nbox=ISO-8859-1\nodd=NOPE\n[protocols]\nbox=scp\n[server:box]\ntar-folders=true\n").unwrap();
        let old = Settings::load();
        assert_eq!(old.servers["box"].iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>(), ["encoding=ISO-8859-1", "protocol=scp", "tar-folders=true"]);
        assert!(!old.servers.contains_key("odd"));
        old.save();
        assert_eq!(Settings::load().servers, old.servers);
        // Turned off again by the user after the upgrade: stays off.
        let mut s = s;
        s.view.show_hidden = false;
        s.binary_sizes = true;
        s.save();
        let t = Settings::load();
        assert!(!t.view.show_hidden);
        assert!(t.binary_sizes);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
