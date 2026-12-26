//! Every option of the Settings window, described once: its name, help, page,
//! kind, range and place in the settings file. The front ends build their
//! windows from [`rows`], and `settings.rs` loads and saves from the same list,
//! so a new option is one entry here and one field in `Settings`.

use std::sync::LazyLock;

use crate::actions;
use crate::theme;
use crate::settings::{self, Change, Density, Settings, ToolbarStyle};
use crate::vfs::Server;
use crate::views::{self, Group, View};

type Pairs = Vec<(String, String)>;

pub enum Kind {
    Switch,
    /// (value, label) pairs, in the order shown.
    Choice(fn() -> Pairs),
    /// `zero` is shown in place of 0 if it is not empty.
    Number { min: u32, max: u32, step: u32, unit: &'static str, zero: &'static str },
    /// An empty field stores `empty`.
    Text { hint: &'static str, empty: &'static str },
    /// A folder of this computer, or empty for the one that is shown then.
    Folder(fn() -> String),
    /// #rrggbb, or empty for the desktop's.
    Colour,
    /// Not stored: what the options above it lead to.
    Example,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FrontEnd {
    Gtk,
    Qt,
    /// The one of Windows and macOS, which draws itself with the colours of the themes.
    Desktop,
}

pub struct Opt {
    pub id: &'static str,
    /// Group and key in settings.ini.
    file: (&'static str, &'static str),
    pub page: &'static str,
    pub section: &'static str,
    pub title: &'static str,
    pub help: &'static str,
    pub kind: Kind,
    change: Change,
    /// Only this front end has it.
    only: Option<FrontEnd>,
    /// Usable while another option has this value.
    needs: Option<(&'static str, &'static str)>,
    get: fn(&Settings) -> String,
    set: fn(&mut Settings, &str),
}

pub struct Page {
    pub id: &'static str,
    pub title: &'static str,
    /// Names in the icon themes of GTK and Qt.
    pub icons: (&'static str, &'static str),
    /// Found by the search too, for what is on the page besides options.
    pub words: &'static str,
}

const fn page(id: &'static str, title: &'static str, gtk: &'static str, qt: &'static str, words: &'static str) -> Page {
    Page { id, title, icons: (gtk, qt), words }
}

pub const PAGES: &[Page] = &[
    page("general", "General", "preferences-system-symbolic", "preferences-system", "export import all settings"),
    page("appearance", "Appearance", "applications-graphics-symbolic", "preferences-desktop-color", ""),
    page("files", "Files", "folder-symbolic", "folder", ""),
    page("columns", "Columns", "view-list-symbolic", "view-file-columns", "list view columns order name size modified owner permissions"),
    page("toolbar", "Toolbar", "shellship-toolbar-symbolic", "configure-toolbars", "customize toolbar buttons items"),
    page("shortcuts", "Shortcuts", "input-keyboard-symbolic", "preferences-desktop-keyboard", "keyboard shortcuts keys"),
    page("connections", "Connections", "network-wired-symbolic", "network-connect", ""),
    page("keys", "Keys and Encryption", "dialog-password-symbolic", "dialog-password", "encrypted key store master password lock unlock ssh"),
    page("transfers", "Transfers", "shellship-activities-symbolic", "folder-sync", ""),
    page("editing", "Editor and Terminal", "document-edit-symbolic", "document-edit", "editors for file types"),
    page("commands", "Commands", "system-run-symbolic", "system-run", "custom commands scripts shortcut button output"),
];

fn pairs(p: &[(&str, &str)]) -> Pairs {
    p.iter().map(|(v, l)| (v.to_string(), l.to_string())).collect()
}

macro_rules! opt {
    ($id:literal, $file:expr, $page:literal / $section:literal, $title:expr, $help:expr, $kind:expr, $change:ident, $get:expr, $set:expr $(, $field:ident = $value:expr)*) => {{
        #[allow(unused_mut)]
        let mut o = Opt { id: $id, file: $file, page: $page, section: $section, title: $title, help: $help, kind: $kind, change: Change::$change, only: None, needs: None, get: $get, set: $set };
        $(o.$field = Some($value);)*
        o
    }};
}
macro_rules! switch {
    ($id:literal, $group:literal, $page:literal / $section:literal, $title:expr, $help:expr, $change:ident, $($field:ident).+ $(, $extra:ident = $value:expr)*) => {
        opt!($id, ($group, $id), $page / $section, $title, $help, Kind::Switch, $change, |s| s.$($field).+.to_string(), |s, v| s.$($field).+ = v == "true" $(, $extra = $value)*)
    };
}
macro_rules! number {
    ($id:literal, $page:literal / $section:literal, $title:expr, $help:expr, $min:literal..=$max:literal step $step:literal, $unit:literal, $zero:literal, $field:ident) => {
        opt!($id, ("transfers", $id), $page / $section, $title, $help, Kind::Number { min: $min, max: $max, step: $step, unit: $unit, zero: $zero },
             Transfers, |s| s.$field.to_string(), |s, v| if let Ok(n) = v.parse() { s.$field = n })
    };
}
macro_rules! text {
    ($id:literal, $file:expr, $page:literal / $section:literal, $title:expr, $help:expr, $kind:expr, $change:ident, $($field:ident).+ $(, $extra:ident = $value:expr)*) => {
        opt!($id, $file, $page / $section, $title, $help, $kind, $change, |s| s.$($field).+.clone(), |s, v| s.$($field).+ = v.to_string() $(, $extra = $value)*)
    };
}

pub static OPTIONS: LazyLock<Vec<Opt>> = LazyLock::new(|| {
    vec![
        switch!("restore-session", "general", "general" / "Startup", "Reopen the last tabs", "", Session, restore_session),
        text!("front-end", ("general", "front-end"), "general" / "Startup", "Interface", "Takes effect when ShellShip starts again",
              Kind::Choice(|| pairs(&[("auto", "Match the desktop"), ("gtk", "GTK"), ("qt", "Qt")])), Session, front_end),
        switch!("confirm-quit", "general", "general" / "Confirmations", "Before quitting during transfers", "", Session, confirm_quit),
        switch!("confirm-delete", "transfers", "general" / "Confirmations", if cfg!(windows) { "Before moving files to the Recycle Bin" } else { "Before moving files to the Trash" }, "", Transfers, confirm_delete),
        opt!("confirm-permanent", ("", ""), "general" / "Confirmations", "Before deleting files permanently", "", Kind::Switch, Session, |_| "true".into(), |_, _| (), needs = ("confirm-permanent", "never")),
        switch!("confirm-remove", "general", "general" / "Confirmations", "Before deleting connections and workspaces", "", Session, confirm_remove),
        text!("theme", ("appearance", "theme"), "appearance" / "Theme", "Theme", "",
              Kind::Choice(|| crate::theme::PRESETS.iter().map(|p| (p.id.to_string(), p.name.to_string())).chain([("system".to_string(), "Automatic".to_string())]).collect()),
              Theme, theme),
        text!("qt-theme", ("appearance", "qt-theme"), "appearance" / "Theme", "Theme", "",
              Kind::Choice(|| [("desktop".to_string(), "As the desktop".to_string())].into_iter().chain(crate::theme::PRESETS.iter().map(|p| (p.id.to_string(), p.name.to_string()))).collect()),
              Theme, qt_theme, only = FrontEnd::Qt),
        text!("highlight", ("appearance", "highlight"), "appearance" / "Colors", "Highlight color", "", Kind::Colour, Theme, highlight, only = FrontEnd::Qt, needs = ("qt-theme", "desktop")),
        opt!("density", ("appearance", "density"), "appearance" / "File Lists", "Row height", "", Kind::Choice(|| Density::ALL.iter().map(|d| (d.id().to_string(), d.label().to_string())).collect()),
             Views, |s| s.view.density.id().to_string(), |s, v| s.view.density = Density::parse(v)),
        opt!("list-text", ("appearance", "list-text"), "appearance" / "File Lists", "Text size", "",
             Kind::Number { min: 70, max: 160, step: 5, unit: "%", zero: "" }, Theme, |s| s.list_text.to_string(), |s, v| if let Ok(n) = v.parse() { s.list_text = n }),
        switch!("zebra", "appearance", "appearance" / "File Lists", "Alternating row colors", "", Theme, zebra),
        text!("panes", ("window", "panes"), "appearance" / "Window", "Panes", "", Kind::Choice(|| pairs(&[("side", "Side by side"), ("stacked", "One above the other"), ("one", "Only one")])), Layout, panes),
        // Stored only when it is not as the theme has it.
        opt!("wide-tabs", ("", ""), "appearance" / "Window", "Tabs fill the width", "", Kind::Switch, Theme, |s| theme::wide_tabs(s).to_string(), |s, v| {
            let on = v == "true";
            s.wide_tabs = (on != theme::has_wide_tabs(s)).then_some(on);
        }),
        text!("tab-colors", ("appearance", "tab-colors"), "appearance" / "Window", "Tab colors", "", Kind::Choice(|| pairs(crate::tablook::STYLES)), Theme, tab_colours),
        text!("connection-groups", ("appearance", "connection-groups"), "appearance" / "Window", "Groups in All Connections", "", Kind::Choice(|| pairs(crate::sites::GROUP_STYLES)), Session, connection_groups),
        switch!("status-bar", "window", "appearance" / "Window", "Status bar", "", Layout, status_bar),
        text!("view-mode", ("places", "view"), "files" / "File Lists", "View", "", Kind::Choice(|| pairs(&[("list", "List"), ("icons", "Icons"), ("columns", "Columns")])), Views, view.mode),
        text!("sort", ("files", "sort"), "files" / "File Lists", "Sort by", "", Kind::Choice(|| pairs(settings::ColumnLayout::ALL)), Views, view.sort),
        opt!("sort-order", ("files", "sort-order"), "files" / "File Lists", "Order", "", Kind::Choice(|| pairs(&[("ascending", "Ascending"), ("descending", "Descending")])),
             Views, |s| if s.view.descending { "descending" } else { "ascending" }.to_string(), |s, v| s.view.descending = v == "descending"),
        switch!("folders-first", "files", "files" / "File Lists", "Folders first", "", Views, view.folders_first),
        opt!("group", ("files", "group"), "files" / "File Lists", "Group by", "", Kind::Choice(|| Group::ALL.iter().map(|(_, id, l)| (id.to_string(), l.to_string())).collect()),
             Views, |s| s.view.group.id().to_string(), |s, v| s.view.group = Group::parse(v)),
        switch!("show-hidden", "places", "files" / "File Lists", "Show hidden files", "", Views, view.show_hidden),
        switch!("folder-sizes", "files", "files" / "File Lists", "Sizes of folders", "Slow for large folders. A server needs the command du for it", Views, view.folder_sizes),
        switch!("parent-row", "places", "files" / "File Lists", "Show “..”", "", Browsing, parent_row),
        text!("typing", ("files", "typing"), "files" / "File Lists", "Typing in a list", "", Kind::Choice(|| pairs(&[("filter", "Filters it"), ("jump", "Jumps to the name")])), Session, typing),
        switch!("relative-dates", "files", "files" / "Dates and Sizes", "Relative dates", "", Browsing, relative_dates),
        opt!("binary-sizes", ("files", "binary-sizes"), "files" / "Dates and Sizes", "Size units", "", Kind::Choice(|| pairs(&[("false", "KB, MB (1000)"), ("true", "KiB, MiB (1024)")])),
             Browsing, |s| s.binary_sizes.to_string(), |s, v| s.binary_sizes = v == "true"),
        opt!("toolbar-style", ("toolbar", "style"), "toolbar" / "Buttons", "Icons and text", "", Kind::Choice(|| ToolbarStyle::ALL.iter().map(|d| (d.id().to_string(), d.label().to_string())).collect()),
             Toolbar, |s| s.toolbar.style.id().to_string(), |s, v| s.toolbar.set_style(ToolbarStyle::parse(v))),
        opt!("toolbar-icons", ("toolbar", "icons"), "toolbar" / "Buttons", "Icon set", "", Kind::Choice(|| pairs(&[("shellship", "ShellShip’s"), ("desktop", "The desktop’s")])),
             Toolbar, |s| if s.toolbar.desktop_icons { "desktop" } else { "shellship" }.into(), |s, v| s.toolbar.desktop_icons = v == "desktop"),
        opt!("toolbar-shown", ("", ""), "toolbar" / "Bars", "Toolbar", "", Kind::Switch, Toolbar, |s| s.toolbar.visible.to_string(), |s, v| show_bars(s, Some(v == "true"), None)),
        text!("toolbar-position", ("toolbar", "position"), "toolbar" / "Bars", "Position", "",
              Kind::Choice(|| pairs(&[("top", "Top"), ("bottom", "Bottom"), ("left", "Left"), ("right", "Right")])), Toolbar, toolbar.position, needs = ("toolbar-shown", "true")),
        opt!("menu-bar", ("", ""), "toolbar" / "Bars", "Menu bar", "", Kind::Switch, Toolbar, |s| s.toolbar.menu_bar.to_string(), |s, v| show_bars(s, None, Some(v == "true"))),
        switch!("gtk-menu-bar", "toolbar", "toolbar" / "Bars", "Menu bar", "", Toolbar, toolbar.gtk_menu_bar, only = FrontEnd::Gtk),
        switch!("title-bar", "toolbar", "toolbar" / "Bars", "Combine with the title bar", "", Toolbar, toolbar.blend),
        text!("ssh-engine", ("general", "ssh-engine"), "connections" / "SSH", "SSH", crate::engine::HINT, Kind::Choice(|| pairs(crate::engine::CHOICES)), Session, ssh_engine),
        text!("log-level", ("general", "log-level"), "connections" / "Log", "Log level", "",
              Kind::Choice(|| pairs(crate::log::LEVELS)), Session, log_level),
        switch!("key-store", "general", "keys" / "Encryption", "Encrypted key store", crate::keystore::HINT, Session, key_store),
        text!("key-store-folder", ("general", "key-store-folder"), "keys" / "Encryption", "Key store folder", "The keys move along", Kind::Folder(crate::keystore::folder_hint), Session, key_store_folder,
              needs = ("key-store", "true")),
        number!("at-once", "transfers" / "Queue", "Transfers at once", "", 1..=16 step 1, "", "", transfers_at_once),
        number!("retries", "transfers" / "Queue", "Retries after a dropped connection", "", 0..=100 step 1, "", "None", transfer_retries),
        switch!("notify", "transfers", "transfers" / "When Transfers Finish", "Show a notification", "", Transfers, notify_after),
        switch!("disconnect", "transfers", "transfers" / "When Transfers Finish", "Disconnect from all servers", "", Transfers, disconnect_after),
        number!("upload-limit", "transfers" / "Speed Limits", "Uploads", "", 0..=10_000_000 step 500, "KB/s", "No limit", upload_limit),
        number!("download-limit", "transfers" / "Speed Limits", "Downloads", "", 0..=10_000_000 step 500, "KB/s", "No limit", download_limit),
        text!("taken-names", ("transfers", "taken-names"), "transfers" / "Files", "When a file already exists", "",
              Kind::Choice(|| pairs(&[("ask", "Ask"), ("replace", "Replace"), ("older", "Replace older"), ("keep", "Keep both"), ("skip", "Skip")])), Transfers, taken_names),
        switch!("temporary-names", "transfers", "transfers" / "Files", "Replace a file only when the new one is complete",
                "Needed to go on with a large file after a lost connection", Transfers, temporary_names),
        switch!("verify-copies", "transfers", "transfers" / "Files", "Check each copy",
                "Compares SHA-256 sums. A server without commands has to send the files back for it", Transfers, copying.verify),
        switch!("tar-folders", "transfers", "transfers" / "Folders", "Send folders as a tar stream",
                "Faster for many small files. Needs tar on the server, and does not check the copies", Transfers, tar_folders),
        text!("leave-out", ("transfers", "leave-out"), "transfers" / "Files to Copy", "Leave out", "A / at the end is for folders only. Moves take everything",
              Kind::Text { hint: "*.log; .git/; node_modules/", empty: "" }, Transfers, copying.leave_out),
        opt!("copy-hidden", ("transfers", "copy-hidden"), "transfers" / "Files to Copy", "Copy hidden files", "", Kind::Switch, Transfers, |s| s.copying.hidden.to_string(), |s, v| s.copying.hidden = v == "true"),
        opt!("copy-empty", ("transfers", "copy-empty"), "transfers" / "Files to Copy", "Copy empty folders", "", Kind::Switch, Transfers, |s| s.copying.empty.to_string(), |s, v| s.copying.empty = v == "true"),
        switch!("folder-times", "transfers", "transfers" / "Names and Permissions", "Folders keep their dates", "", Transfers, copying.folder_times),
        text!("upload-file-mode", ("transfers", "upload-file-mode"), "transfers" / "Names and Permissions", "Permissions of uploaded files", "", Kind::Choice(|| modes(&["644", "664", "640", "600"])), Transfers, copying.file_mode),
        text!("upload-folder-mode", ("transfers", "upload-folder-mode"), "transfers" / "Names and Permissions", "Permissions of uploaded folders", "", Kind::Choice(|| modes(&["755", "775", "750", "700"])), Transfers, copying.folder_mode),
        switch!("safe-names", "transfers", "transfers" / "Names and Permissions", "Names that Windows can store", "A downloaded “a:b” becomes “a%3Ab”", Transfers, copying.safe_names),
        text!("double-click", ("editing", "double-click"), "editing" / "Editor", "Open files in", "",
              Kind::Choice(|| pairs(&[("edit", "Text editor"), ("open", "Default application")])), Editing, double_click),
        opt!("editor", ("", ""), "editing" / "Editor", "Editor command", crate::edit::EDITOR_HELP,
             Kind::Text { hint: "The default application", empty: "" }, Editing, |s| own_or(&s.editor, crate::edit::ready_editor), |s, v| s.editor = own_line(v, crate::edit::ready_editor)),
        opt!("editor-example", ("", ""), "editing" / "Editor", "Example", "", Kind::Example, Editing, |_| crate::edit::example(), |_, _| ()),
        opt!("compare-command", ("", ""), "editing" / "Editor", "Command to compare two files", "",
             Kind::Text { hint: "code --diff {files}", empty: "" }, Editing, |s| own_or(&s.compare, crate::edit::ready_comparer), |s, v| s.compare = own_line(v, crate::edit::ready_comparer)),
        switch!("upload-on-save", "editing", "editing" / "Editor", "Upload server files when saved", "", Editing, upload_on_save),
        opt!("vscode-command", ("", ""), "editing" / "Open in VS Code", "Folder on this computer", "{dir} is the folder. An option such as --profile Work can go in front of it",
             Kind::Text { hint: "code {dir}", empty: "" }, Editing, |s| own_or(&s.vscode, crate::edit::ready_folder), |s, v| s.vscode = own_line(v, crate::edit::ready_folder)),
        opt!("vscode-server-command", ("", ""), "editing" / "Open in VS Code", "Folder on a server", "{uri} is the folder for Remote-SSH",
             Kind::Text { hint: "code --folder-uri {uri}", empty: "" }, Editing, |s| own_or(&s.vscode_server, crate::edit::ready_server_folder), |s, v| s.vscode_server = own_line(v, crate::edit::ready_server_folder)),
        text!("terminal", ("editing", "terminal"), "editing" / "Terminal", "Terminal", "", Kind::Choice(terminals), Editing, terminal),
        opt!("terminal-command", ("", ""), "editing" / "Terminal", "Command line", "{dir} is the folder and {cmd} the command to run. {server}, {user}, {port} and {path} are those of the tab",
             Kind::Text { hint: crate::terminal::HINT, empty: "" }, Editing, crate::terminal::line, crate::terminal::set_line),
        text!("terminal-ssh", ("editing", "terminal-ssh"), "editing" / "Terminal", "More options for ssh", "Only with OpenSSH, not with the built-in SSH",
              Kind::Text { hint: "-A -L 8080:localhost:80", empty: "" }, Editing, terminal_ssh),
        opt!("terminal-example", ("", ""), "editing" / "Terminal", "Example", "", Kind::Example, Editing, |_| crate::terminal::example(), |_, _| ()),
    ]
});

/// The menus are in the menu bar and at the end of the toolbar, so one of the two is always there. macOS has them at
/// the top of the screen.
pub fn show_bars(s: &mut Settings, tools: Option<bool>, menus: Option<bool>) {
    let t = &mut s.toolbar;
    t.visible = tools.unwrap_or(t.visible);
    t.menu_bar = menus.unwrap_or(t.menu_bar);
    if !cfg!(target_os = "macos") && !t.visible && !t.menu_bar {
        if tools.is_some() { t.menu_bar = true } else { t.visible = true }
    }
}

/// The command line of a program: the user's own, or the one that ShellShip has for this computer.
fn own_or(own: &str, ready: fn() -> String) -> String {
    if crate::edit::is_own(own) { own.into() } else { ready() }
}

/// As it is stored: the one that ShellShip has can be another on the next computer.
fn own_line(line: &str, ready: fn() -> String) -> String {
    if line.trim().is_empty() || line == ready() { "auto".into() } else { line.into() }
}

/// Permissions to choose from, with what they allow.
fn modes(all: &[&str]) -> Pairs {
    let mut out = pairs(&[("same", "As here")]);
    out.extend(all.iter().map(|m| {
        let mode = u32::from_str_radix(m, 8).unwrap_or(0);
        (m.to_string(), format!("{m} ({})", &shellship_core::attributes::mode_text(mode)))
    }));
    out
}

/// Installed terminals, and the chosen one even if it was removed since.
fn terminals() -> Pairs {
    let mut all = pairs(&[("auto", "Automatic")]);
    all.extend(pairs(&crate::terminal::installed()));
    let chosen = settings::peek(|s| s.terminal.clone());
    if chosen != "custom" && !all.iter().any(|(id, _)| *id == chosen) {
        let label = crate::terminal::TERMINALS.iter().find(|t| t.0 == chosen).map_or(chosen.as_str(), |t| t.1);
        all.push((chosen.clone(), format!("{label} (not installed)")));
    }
    all.push(("custom".into(), "Custom command".into()));
    all
}

impl Opt {
    /// The value as it is stored, or None if this option can't have it.
    fn accept(&self, value: &str) -> Option<String> {
        match &self.kind {
            Kind::Switch => matches!(value, "true" | "false").then(|| value.into()),
            // Another computer has other terminals.
            Kind::Choice(_) if self.id == "terminal" => (value == "auto" || value == "custom" || crate::terminal::TERMINALS.iter().any(|t| t.0 == value)).then(|| value.into()),
            Kind::Choice(all) => all().iter().any(|(v, _)| v == value).then(|| value.into()),
            Kind::Number { min, max, .. } => value.trim().parse::<i64>().ok().map(|n| n.clamp(*min as i64, *max as i64).to_string()),
            Kind::Text { empty, .. } => Some(if value.trim().is_empty() { empty.to_string() } else { value.trim().to_string() }),
            Kind::Folder(_) => Some(value.trim().into()),
            Kind::Example => None,
            Kind::Colour => (value.is_empty() || crate::theme::Rgb::parse(value).is_some() && value.len() == 7).then(|| value.to_ascii_lowercase()),
        }
    }

    /// Others keep their value elsewhere in the file, or nowhere.
    fn in_file(&self) -> bool {
        !self.file.0.is_empty()
    }

    pub(crate) fn load(&self, kf: &crate::keyfile::KeyFile, s: &mut Settings) {
        if !self.in_file() {
            return;
        }
        let stored = kf.string(self.file.0, self.file.1).ok().map(|v| match (&self.kind, v.trim()) {
            // As GLib wrote booleans.
            (Kind::Switch, "1") => "true".into(),
            (Kind::Switch, "0") => "false".into(),
            _ => v,
        });
        if let Some(v) = stored.and_then(|v| self.accept(&v)) {
            (self.set)(s, &v);
        }
    }

    pub(crate) fn save(&self, kf: &crate::keyfile::KeyFile, s: &Settings) {
        if self.in_file() {
            kf.set_string(self.file.0, self.file.1, &(self.get)(s));
        }
    }
}

fn find(id: &str) -> Option<&'static Opt> {
    OPTIONS.iter().find(|o| o.id == id)
}

/// An option's value as text; None if there is no such option.
pub fn get(id: &str) -> Option<String> {
    if let Some(action) = id.strip_prefix(actions::OPTION) {
        return Some(actions::keys(action).join(" "));
    }
    if let Some(key) = id.strip_prefix(COLOUR) {
        return colour_rows().find(|r| r.id[COLOUR.len()..] == *key).map(|r| r.value);
    }
    find(id).map(|o| settings::peek(o.get))
}

/// Change an option: saved, and active at once. Err says why not.
pub fn set(id: &str, value: &str) -> Result<(), String> {
    if let Some(action) = id.strip_prefix(actions::OPTION) {
        return actions::set_keys(action, value);
    }
    if let Some(key) = id.strip_prefix(COLOUR) {
        return theme::edit(key, Some(value));
    }
    let o = find(id).ok_or_else(|| format!("Unknown option “{id}”"))?;
    let v = o.accept(value).ok_or_else(|| format!("“{value}” is not possible for {}", o.title))?;
    if matches!(id, "sort" | "sort-order") {
        views::order_chosen();
    } else if settings::peek(o.get) == v {
        return Ok(());
    }
    if id == "key-store" {
        return crate::keystore::turn(v == "true");
    }
    if id == "key-store-folder" {
        return crate::keystore::move_to(&v);
    }
    settings::update(o.change, |s| (o.set)(s, &v));
    Ok(())
}

pub fn reset(id: &str) -> Result<(), String> {
    if id.starts_with(actions::OPTION) {
        return set(id, &default_keys(id));
    }
    if let Some(key) = id.strip_prefix(COLOUR) {
        return theme::edit(key, None);
    }
    if id == "terminal-command" {
        crate::terminal::reset_line();
        return Ok(());
    }
    if id == "wide-tabs" {
        settings::update(Change::Theme, |s| s.wide_tabs = None);
        return Ok(());
    }
    set(id, &default_of(find(id).ok_or("Unknown option")?))
}

// ---- the colours of the theme (Qt; the other front ends have an editor of their own) -------------

const COLOUR: &str = "colour:";

fn colour_rows() -> impl Iterator<Item = Row> {
    let s = settings::get();
    let there = s.qt_theme != "desktop";
    let preset = theme::active_preset(&s);
    let now = theme::colors_of(&s, preset);
    theme::KEYS.iter().filter(move |_| there).map(move |(key, label, group)| Row {
        id: format!("{COLOUR}{key}"),
        page: "appearance".into(),
        section: if *key == "accent" { "Colors".into() } else { format!("{group} Colors") },
        title: (*label).into(),
        help: String::new(),
        kind: Shape::Colour,
        value: now[key].hex(),
        changed: now[key].hex() != theme::preset_color(preset, key).hex(),
        enabled: true,
    })
}

fn default_keys(id: &str) -> String {
    id.strip_prefix(actions::OPTION).and_then(actions::find).map_or("", |a| a.keys).into()
}

/// The question before `id` gets these keys (None: its default), if something
/// else has them.
pub fn takes_from(id: &str, keys: Option<&str>) -> Option<(String, String)> {
    let action = id.strip_prefix(actions::OPTION)?;
    let keys = keys.map_or_else(|| default_keys(id), str::to_string);
    let other = actions::taken(action, &keys)?;
    // GTK says "<Control>r".
    let keys = crate::shortcut::Shortcut::parse(&keys).map_or(keys, |k| k.to_string());
    Some((format!("{keys} is used by “{other}”"), format!("Use it for “{}” instead?", actions::label(action).trim_end_matches('…'))))
}

fn default_of(o: &Opt) -> String {
    (o.get)(&Settings::default())
}

// ---- what the windows show ---------------------------------------------------------------------

/// One option as a front end shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: String,
    pub page: String,
    pub section: String,
    pub title: String,
    pub help: String,
    pub kind: Shape,
    pub value: String,
    /// It differs from the default.
    pub changed: bool,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Switch,
    Choice(Pairs),
    Number { min: u32, max: u32, step: u32, unit: String, zero: String },
    Text { hint: String, empty: String },
    /// A path, with a button to choose one.
    /// `keys`: with [`crate::keys::choices`] before it.
    File { hint: String, folder: bool, keys: bool },
    Colour,
    /// One of [`crate::signs::GROUPS`], chosen from their pictures. `usual`: the one that is shown without a choice.
    Icon { usual: String },
    /// A keyboard shortcut: pressed, not typed.
    Keys,
    /// Only text: what the rows above it lead to.
    Example,
}

fn row(o: &Opt) -> Row {
    let value = settings::peek(o.get);
    Row {
        id: o.id.into(),
        page: o.page.into(),
        section: o.section.into(),
        title: o.title.into(),
        help: o.help.into(),
        kind: match &o.kind {
            Kind::Switch => Shape::Switch,
            Kind::Choice(all) => Shape::Choice(all()),
            Kind::Number { min, max, step, unit, zero } => Shape::Number { min: *min, max: *max, step: *step, unit: unit.to_string(), zero: zero.to_string() },
            Kind::Text { hint, empty } => Shape::Text { hint: hint.to_string(), empty: empty.to_string() },
            Kind::Folder(hint) => Shape::File { hint: hint(), folder: true, keys: false },
            Kind::Colour => Shape::Colour,
            Kind::Example => Shape::Example,
        },
        changed: match o.id {
            "terminal-command" => settings::peek(crate::terminal::line_is_own),
            "wide-tabs" => settings::peek(|s| theme::wide_tabs(s) != theme::has_wide_tabs(s)),
            _ => !matches!(o.kind, Kind::Example) && value != default_of(o),
        },
        enabled: o.needs.is_none_or(|(id, v)| get(id).as_deref() == Some(v)),
        value,
    }
}

fn is_in(o: &Opt, front: FrontEnd) -> bool {
    // It has a row of its own, with keystore::controls().
    if o.id == "key-store" {
        return false;
    }
    // On Windows itself all names are such.
    let there = match front {
        FrontEnd::Desktop => o.only.is_none_or(|f| f == front) && !["front-end", "toolbar-icons"].contains(&o.id) && !(cfg!(target_os = "macos") && o.id == "menu-bar"),
        FrontEnd::Qt if o.id == "theme" => false,
        FrontEnd::Gtk if o.id == "menu-bar" => false,
        _ => o.only.is_none_or(|f| f == front),
    };
    there && !(cfg!(windows) && o.id == "safe-names")
}

/// The options of a page, in order.
pub fn rows(page: &str, front: FrontEnd) -> Vec<Row> {
    if page == "shortcuts" {
        return key_rows(front).collect();
    }
    let mut all: Vec<Row> = OPTIONS.iter().filter(|o| o.page == page && is_in(o, front)).map(row).collect();
    if front == FrontEnd::Qt && page == "appearance" {
        let at = all.iter().position(|r| r.section != "Theme").unwrap_or(all.len());
        all.splice(at..at, colour_rows());
        // The theme has it as its accent.
        all.retain(|r| r.id != "highlight" || r.enabled);
    }
    all
}

fn key_rows(front: FrontEnd) -> impl Iterator<Item = Row> {
    actions::ACTIONS.iter().filter(move |a| actions::is_in(front, a.id)).map(actions::row)
}

/// One option, to show it again after a change.
pub fn row_of(id: &str) -> Option<Row> {
    match id.strip_prefix(actions::OPTION) {
        Some(action) => actions::find(action).map(actions::row),
        None if id.starts_with(COLOUR) => colour_rows().find(|r| r.id == id),
        None => find(id).map(row),
    }
}

/// Every word of the search is in the option's name, help, section, page or choices.
pub fn search(text: &str, front: FrontEnd) -> Vec<Row> {
    let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let has = |hay: &str| {
        let hay = hay.to_lowercase();
        words.iter().all(|w| hay.contains(w.as_str()))
    };
    let mut found: Vec<Row> = OPTIONS.iter().filter(|o| !matches!(o.kind, Kind::Example) && is_in(o, front)).map(row).chain(key_rows(front)).chain(colour_rows().filter(|_| front == FrontEnd::Qt)).filter(|r| {
        let page = page_title(&r.page);
        let choices = match &r.kind {
            Shape::Choice(all) => all.iter().map(|(_, l)| l.as_str()).collect::<Vec<_>>().join(" "),
            _ => String::new(),
        };
        has(&format!("{} {} {} {page} {choices}", r.title, r.help, r.section))
    }).collect();
    // Names first: "terminal" is the option before those that mention one.
    found.sort_by_key(|r| !has(&r.title));
    // One group per section, in the order of its best hit.
    let sections: Vec<(String, String)> = found.iter().map(|r| (r.page.clone(), r.section.clone())).collect();
    found.sort_by_key(|r| sections.iter().position(|(p, s)| *p == r.page && *s == r.section));
    found
}

/// Pages that have something for the search besides their options.
pub fn search_pages(text: &str) -> Vec<&'static Page> {
    let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
    PAGES.iter().filter(|p| !words.is_empty() && !p.words.is_empty() && words.iter().all(|w| p.words.contains(w.as_str()) || p.title.to_lowercase().contains(w.as_str()))).collect()
}

pub fn page_title(id: &str) -> &'static str {
    PAGES.iter().find(|p| p.id == id).map_or("", |p| p.title)
}

// ---- options that a connection can have its own value for ---------------------------------------

/// The value for a server: its own (see sites.rs), or the one from the settings.
pub fn for_server(label: &str, id: &str) -> String {
    Some(crate::sites::value(label, id)).filter(|v| !v.is_empty()).or_else(|| get(id)).unwrap_or_default()
}

pub(crate) fn on_server(server: Option<&Server>, id: &str) -> bool {
    match server {
        Some(s) => for_server(&s.label(), id) == "true",
        None => get(id).as_deref() == Some("true"),
    }
}

/// Title, help and control of an option in a connection's form. The first
/// choice, or the hint, is the value from the settings.
pub(crate) fn for_one_server(id: &str) -> Option<(String, String, Shape)> {
    let o = find(id)?;
    if let Kind::Text { hint, .. } = &o.kind {
        let now = Some(settings::peek(o.get)).filter(|v| !v.is_empty()).unwrap_or(hint.to_string());
        return Some((o.title.into(), o.help.into(), Shape::Text { hint: now, empty: String::new() }));
    }
    let all = match &o.kind {
        Kind::Choice(all) => all(),
        _ => pairs(&[("true", "On"), ("false", "Off")]),
    };
    let now = settings::peek(o.get);
    let now = all.iter().find(|(v, _)| *v == now).map_or(now.as_str(), |(_, l)| l.as_str());
    let mut choices = vec![(String::new(), format!("Default ({now})"))];
    choices.extend(all.iter().cloned());
    Some((o.title.into(), o.help.into(), Shape::Choice(choices)))
}

pub(crate) fn possible(id: &str, value: &str) -> bool {
    find(id).is_some_and(|o| o.accept(value).is_some())
}

// ---- options that a folder can have its own value for (views.rs) ---------------------------------

pub(crate) const VIEW: [&str; 8] = ["view-mode", "sort", "sort-order", "folders-first", "group", "show-hidden", "folder-sizes", "density"];

fn general(v: &View) -> Settings {
    Settings { view: v.clone(), ..Settings::default() }
}

pub(crate) fn of_view(id: &str, v: &View) -> String {
    find(id).map(|o| (o.get)(&general(v))).unwrap_or_default()
}

/// False when it can't have this value.
pub(crate) fn set_view(id: &str, v: &mut View, value: &str) -> bool {
    let Some((o, value)) = find(id).and_then(|o| Some((o, o.accept(value)?))) else { return false };
    let mut s = general(v);
    (o.set)(&mut s, &value);
    *v = s.view;
    true
}

pub(crate) fn view_row(id: &str, now: &View, normal: &View) -> Option<Row> {
    let value = of_view(id, now);
    Some(Row { changed: value != of_view(id, normal), value, section: "File List".into(), ..row(find(id).filter(|o| VIEW.contains(&o.id))?) })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn tabs_as_the_theme_has_them() {
        in_a_file(|_| {
            let now = || {
                settings::forget();
                let r = row_of("wide-tabs").unwrap();
                (r.value == "true", r.changed)
            };
            assert_eq!(now(), (false, false));
            set("theme", "flat").unwrap();
            assert_eq!(now(), (true, false));
            set("wide-tabs", "false").unwrap();
            assert_eq!(now(), (false, true));
            reset("wide-tabs").unwrap();
            assert_eq!(now(), (true, false));
            // What was chosen is for all themes.
            set("theme", "light").unwrap();
            set("wide-tabs", "true").unwrap();
            assert_eq!(now(), (true, true));
            set("theme", "nord").unwrap();
            assert_eq!(now(), (true, true));
        });
    }

    pub(crate) fn in_a_file<T>(f: impl FnOnce(&std::path::Path) -> T) -> T {
        let _env = settings::TEST_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let dir = shellship_core::private::new_temp_dir("shellship-options").unwrap();
        // SAFETY: tests that set this variable hold TEST_ENV.
        unsafe { std::env::set_var("SHELLSHIP_SETTINGS", dir.join("settings.ini")) };
        settings::forget();
        let r = f(&dir);
        settings::forget();
        std::fs::remove_dir_all(&dir).unwrap();
        r
    }

    /// Another value that the option can have.
    fn other(o: &Opt) -> String {
        let now = default_of(o);
        match &o.kind {
            Kind::Switch => (now != "true").to_string(),
            Kind::Choice(all) => all().into_iter().map(|(v, _)| v).find(|v| *v != now).unwrap(),
            Kind::Number { min, max, .. } => if now == max.to_string() { min } else { max }.to_string(),
            Kind::Text { .. } => "some \\ text; {file}".into(),
            Kind::Folder(_) => String::new(),
            Kind::Colour => "#a0b1c2".into(),
            Kind::Example => String::new(),
        }
    }

    #[test]
    fn every_option_is_described_saved_and_reset() {
        in_a_file(|_| {
            for (i, o) in OPTIONS.iter().enumerate() {
                assert!(PAGES.iter().any(|p| p.id == o.page), "{}: page", o.id);
                assert!(!OPTIONS[..i].iter().any(|p| p.id == o.id || o.in_file() && p.file == o.file), "{} is there twice", o.id);
                assert!(!o.help.ends_with('.') && !o.title.ends_with(':'), "{}: style of the texts", o.id);
                if matches!(o.kind, Kind::Example) {
                    continue;
                }
                // It cannot be turned off.
                if o.id == "confirm-permanent" {
                    set(o.id, "false").unwrap();
                    assert!(row(o).value == "true" && !row(o).enabled);
                    continue;
                }
                assert!(o.accept(&default_of(o)).is_some(), "{}: its default is possible", o.id);
                // The key store writes to ~/.ssh.
                if o.id.starts_with("key-store") {
                    continue;
                }
                // Each terminal has its own line, and this computer may have none.
                if o.id == "terminal-command" {
                    set("terminal", "custom").unwrap();
                }
                assert!(!row(o).changed, "{}", o.id);
                let v = other(o);
                set(o.id, &v).unwrap();
                settings::forget();
                assert_eq!(get(o.id).as_deref(), Some(v.as_str()), "{} was read back", o.id);
                assert!(row(o).changed);
                reset(o.id).unwrap();
                settings::forget();
                let ready = if o.id == "terminal-command" { String::new() } else { default_of(o) };
                assert_eq!(get(o.id), Some(ready));
            }
            for (id, bad) in [("at-once", "many"), ("theme", "nice"), ("show-hidden", "yes"), ("highlight", "red"), ("nothing", "1")] {
                assert!(set(id, bad).is_err(), "{id}={bad}");
            }
            set("at-once", "500").unwrap();
            assert_eq!(get("at-once").unwrap(), "16");
        });
    }

    #[test]
    fn found_by_name_help_and_choice() {
        in_a_file(|_| {
            let ids = |t: &str| search(t, FrontEnd::Qt).into_iter().map(|r| r.id).collect::<Vec<_>>();
            assert_eq!(ids("terminal")[0], "terminal");
            assert!(ids("HIDDEN files").contains(&"show-hidden".to_string()));
            assert!(ids("1024").contains(&"binary-sizes".to_string()));
            assert!(ids("tar small").contains(&"tar-folders".to_string()));
            assert!(ids("list-text").is_empty() && ids("").is_empty() && ids("theme").iter().all(|i| i != "theme"));
            assert!(search("theme", FrontEnd::Gtk).iter().any(|r| r.id == "theme"));
            assert!(search("theme", FrontEnd::Desktop).iter().any(|r| r.id == "theme") && search("interface", FrontEnd::Desktop).iter().all(|r| r.id != "front-end"));
            assert!(search_pages("export").iter().any(|p| p.id == "general"));
        });
    }

    /// Give a server its own value.
    fn own(label: &str, id: &str, value: &str) {
        let mut d = crate::sites::Draft::load(Some(label));
        d.set(id, value);
        d.save(false).unwrap();
    }

    #[test]
    fn a_server_with_its_own_value() {
        in_a_file(|_| {
            assert_eq!(for_server("box", "ssh-engine"), "auto");
            own("box", "ssh-engine", "builtin");
            settings::forget();
            assert_eq!((for_server("box", "ssh-engine"), for_server("other", "ssh-engine")), ("builtin".into(), "auto".into()));
            own("box", "tar-folders", "false");
            set("tar-folders", "true").unwrap();
            assert_eq!(for_server("box", "tar-folders"), "false");
            assert!(matches!(for_one_server("tar-folders").unwrap().2, Shape::Choice(c) if c[0].1 == "Default (On)"));
            // Follows the settings again.
            own("box", "tar-folders", "");
            assert_eq!(for_server("box", "tar-folders"), "true");
        });
    }

    #[test]
    fn export_and_import() {
        in_a_file(|dir| {
            let file = dir.join("exported.ini");
            set("zebra", "true").unwrap();
            set("editor", "kate {file}").unwrap();
            own("box", "ssh-engine", "openssh");
            settings::update(Change::Session, |s| {
                s.recent = vec!["local|/private".into()];
                s.window_size = (900, 700);
            });
            settings::export(&file).unwrap();
            let text = std::fs::read_to_string(&file).unwrap();
            assert!(!text.contains("/private") && !text.contains("[window]"), "nothing about this window: {text}");
            // Another computer.
            for id in ["zebra", "editor"] {
                reset(id).unwrap();
            }
            own("box", "ssh-engine", "");
            settings::import(&file).unwrap();
            settings::forget();
            assert_eq!((get("zebra").unwrap(), get("editor").unwrap(), for_server("box", "ssh-engine")), ("true".into(), "kate {file}".into(), "openssh".into()));
            assert_eq!(settings::get().window_size, (900, 700));
            assert_eq!(settings::get().recent, ["local|/private"]);
            // The settings before the import are kept.
            assert!(std::fs::read_to_string(dir.join("settings.before-import.ini")).unwrap().contains("zebra=false"));
            std::fs::write(&file, "just text\n[other]\nprogram=1\n").unwrap();
            assert!(settings::import(&file).is_err());
            assert_eq!(get("zebra").unwrap(), "true");
        });
    }
}
