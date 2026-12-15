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
            end: v(&["favorites", "connect", "terminal", "edit", "sync"]),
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
        }
    }
}

fn path() -> PathBuf {
    if let Ok(p) = std::env::var("SHELLSHIP_SETTINGS") {
        return p.into();
    }
    glib::user_config_dir().join("shellship").join("settings.ini")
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
        // SAFETY: tests in this module run in one thread and only read this variable here.
        unsafe { std::env::set_var("SHELLSHIP_SETTINGS", &file) };
        let mut s = Settings::default();
        s.theme = "midnight".into();
        s.density = Density::Compact;
        s.zebra = false;
        s.colors.entry("midnight".into()).or_default().insert("folder".into(), "#e0761b".into());
        s.toolbar.end = vec!["terminal".into(), "space".into(), "terminal".into()];
        s.toolbar.style = ToolbarStyle::IconsOnly;
        s.save();
        let t = Settings::load();
        assert_eq!(t.theme, "midnight");
        assert_eq!(t.density, Density::Compact);
        assert!(!t.zebra);
        assert_eq!(t.colors["midnight"]["folder"], "#e0761b");
        assert_eq!(t.toolbar.end, s.toolbar.end);
        assert_eq!(t.toolbar.start, s.toolbar.start);
        assert_eq!(t.toolbar.style, ToolbarStyle::IconsOnly);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
