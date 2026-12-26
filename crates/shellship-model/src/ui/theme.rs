//! Themes and the colour editor's model.
//!
//! A theme is twelve editable colours. Every other colour the window uses
//! (popovers, chips, troughs, hover tints…) is derived from them in
//! [`variables`], so an edit to one colour keeps the whole window consistent.
//! The GTK front end writes the variables as CSS; a Qt one maps them to its
//! palette and style sheet.

use std::cell::Cell;
use std::collections::BTreeMap;

use crate::settings::{self, Change, Settings};

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Rgb(pub f32, pub f32, pub f32);

impl Rgb {
    pub fn parse(s: &str) -> Option<Rgb> {
        let h = s.trim().strip_prefix('#')?;
        if h.len() != 6 || !h.is_ascii() {
            return None;
        }
        let c = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok().map(|v| v as f32 / 255.0);
        Some(Rgb(c(0)?, c(2)?, c(4)?))
    }
    pub fn hex(self) -> String {
        let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        format!("#{:02x}{:02x}{:02x}", c(self.0), c(self.1), c(self.2))
    }
    /// `self` moved towards `other` by `t` (0 = self, 1 = other).
    pub fn mix(self, other: Rgb, t: f32) -> Rgb {
        Rgb(self.0 + (other.0 - self.0) * t, self.1 + (other.1 - self.1) * t, self.2 + (other.2 - self.2) * t)
    }
    pub fn alpha(self, percent: u32) -> String {
        let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        format!("rgb({} {} {} / {}%)", c(self.0), c(self.1), c(self.2), percent)
    }
    pub fn luminance(self) -> f32 {
        let l = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        0.2126 * l(self.0) + 0.7152 * l(self.1) + 0.0722 * l(self.2)
    }
}

const WHITE: Rgb = Rgb(1.0, 1.0, 1.0);
const BLACK: Rgb = Rgb(0.0, 0.0, 0.0);

/// Editable colours: key, label, group.
pub const KEYS: &[(&str, &str, &str)] = &[
    ("accent", "Accent and selection", "Accent"),
    ("window", "Window background", "Window"),
    ("toolbar", "Toolbar", "Window"),
    ("sidebar", "Sidebar", "Window"),
    ("text", "Text", "Window"),
    ("secondary", "Secondary text", "Window"),
    ("list", "Background", "File List"),
    ("alternate", "Alternate rows", "File List"),
    ("inactive-selection", "Selection in the other pane", "File List"),
    ("bars", "Path bar and column headers", "File List"),
    ("lines", "Separator lines", "File List"),
    ("folder", "Folder icons", "File List"),
];

pub struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    pub dark: bool,
    /// Values for every key in `KEYS`, in the same order.
    pub colors: [&'static str; 12],
}

pub const PRESETS: &[Preset] = &[
    // Neutral greys after macOS dark mode, as ForkLift draws them.
    Preset { id: "shellship-dark", name: "ShellShip Dark", dark: true, colors: ["#0058d0", "#282828", "#323232", "#2a2a2a", "#dedede", "#9b9b9b", "#1e1e1e", "#262626", "#464646", "#262626", "#141414", "#4a9bec"] },
    // One grey for the whole window, only lines between its parts.
    Preset { id: "flat", name: "Flat", dark: true, colors: ["#0a6cf0", "#2a2829", "#2a2829", "#2a2829", "#e0dfdf", "#9c9a9b", "#2a2829", "#302e2f", "#494647", "#2a2829", "#3c393a", "#08a6eb"] },
    // Near-black, for OLED panels and dim rooms.
    Preset { id: "midnight", name: "Midnight", dark: true, colors: ["#0a64d8", "#181818", "#202020", "#1a1a1a", "#e2e2e2", "#8f8f8f", "#0e0e0e", "#141414", "#383838", "#151515", "#000000", "#4a9bec"] },
    // Light, after macOS light mode.
    Preset { id: "light", name: "Light", dark: false, colors: ["#0064e1", "#ececec", "#e4e4e4", "#e9e9e9", "#1f1f1f", "#6b6b6b", "#ffffff", "#f4f5f5", "#d9d9d9", "#f6f6f6", "#d2d2d2", "#3f8bd8"] },
    // Cool blue-grey, for those who like it.
    Preset { id: "nord", name: "Nord", dark: true, colors: ["#5e81ac", "#2e3440", "#3b4252", "#2f3542", "#e5e9f0", "#a3adbd", "#272c36", "#2c313c", "#4c566a", "#2b303b", "#1e222a", "#88c0d0"] },
];

/// Accent swatches in the preferences, after the macOS set.
pub const ACCENTS: &[(&str, &str)] = &[
    ("Blue", "#0058d0"),
    ("Purple", "#8a46c2"),
    ("Pink", "#d0427f"),
    ("Red", "#d23c3c"),
    ("Orange", "#df7116"),
    ("Yellow", "#d4a106"),
    ("Green", "#3a9a3a"),
    ("Graphite", "#707070"),
];

pub fn preset(id: &str) -> &'static Preset {
    PRESETS.iter().find(|p| p.id == id).unwrap_or(&PRESETS[0])
}

/// The preset in use: "system" follows the desktop's dark/light preference. Qt has its own choice, which can also be
/// no theme at all ([`for_qt`]).
pub fn active_preset(s: &Settings) -> &'static Preset {
    if QT.with(Cell::get) {
        return preset(&s.qt_theme);
    }
    if s.theme == "system" {
        let dark = system_prefers_dark();
        return preset(if dark { "shellship-dark" } else { "light" });
    }
    preset(&s.theme)
}

/// The theme has tabs that share the whole width of their pane. In one grey a tab that is only as wide as its name seems
/// to float.
pub(crate) fn has_wide_tabs(s: &Settings) -> bool {
    active_preset(s).id == "flat"
}

/// The tabs share the whole width: what the user chose, or else as the theme has it.
#[must_use]
pub fn wide_tabs(s: &Settings) -> bool {
    s.wide_tabs.unwrap_or_else(|| has_wide_tabs(s))
}

/// This is the Qt front end.
pub fn for_qt() {
    QT.with(|q| q.set(true));
}

/// Change a colour of the theme in use. None: the theme's own.
pub fn edit(key: &str, value: Option<&str>) -> Result<(), String> {
    let new = value.map(|v| Rgb::parse(v).ok_or("Enter a color like #1e90ff")).transpose()?;
    if !KEYS.iter().any(|(k, _, _)| *k == key) {
        return Err(format!("Unknown color “{key}”"));
    }
    settings::update(Change::Theme, |s| {
        let p = active_preset(s);
        let edits = s.colors.entry(p.id.to_string()).or_default();
        match new.filter(|c| c.hex() != preset_color(p, key).hex()) {
            Some(c) => drop(edits.insert(key.to_string(), c.hex())),
            None => drop(edits.remove(key)),
        }
        if edits.is_empty() {
            s.colors.remove(p.id);
        }
    });
    Ok(())
}

/// Colours to choose from for `key`, with their names: the accents, or what each theme has.
pub fn choices(key: &str) -> Vec<(String, String)> {
    if key == "accent" {
        let mut all: Vec<(String, String)> = ACCENTS.iter().map(|(n, c)| ((*c).into(), (*n).into())).collect();
        let own = settings::peek(active_preset);
        let hex = preset_color(own, key).hex();
        if !all.iter().any(|(c, _)| *c == hex) {
            all.insert(0, (hex, own.name.into()));
        }
        return all;
    }
    PRESETS.iter().map(|p| (preset_color(p, key).hex(), p.name.into())).collect()
}

/// All colours of the theme in use are its own again.
pub fn reset_colors() {
    settings::update(Change::Theme, |s| {
        let id = active_preset(s).id;
        s.colors.remove(id);
    });
}

thread_local! {
    static QT: Cell<bool> = const { Cell::new(false) };
    static SYSTEM_DARK: Cell<bool> = const { Cell::new(true) };
}

/// The desktop's dark/light preference, as the front end reads it. Used by
/// the "system" theme.
pub fn set_system_dark(dark: bool) {
    SYSTEM_DARK.with(|d| d.set(dark));
}

fn system_prefers_dark() -> bool {
    SYSTEM_DARK.with(Cell::get)
}

/// The effective colours: the preset with the user's edits on top.
pub fn palette(s: &Settings) -> (bool, BTreeMap<&'static str, Rgb>) {
    let p = active_preset(s);
    (p.dark, colors_of(s, p))
}

/// A preset's colours with the user's edits to it.
pub fn colors_of(s: &Settings, p: &Preset) -> BTreeMap<&'static str, Rgb> {
    let edits = s.colors.get(p.id);
    let mut map = BTreeMap::new();
    for (i, (key, _, _)) in KEYS.iter().enumerate() {
        let base = Rgb::parse(p.colors[i]).expect("preset colours are valid");
        let value = edits.and_then(|e| e.get(*key)).and_then(|v| Rgb::parse(v)).unwrap_or(base);
        map.insert(*key, value);
    }
    map
}

/// The preset's own value for a key.
pub fn preset_color(p: &Preset, key: &str) -> Rgb {
    let i = KEYS.iter().position(|(k, _, _)| *k == key).expect("known key");
    Rgb::parse(p.colors[i]).expect("preset colours are valid")
}

/// The theme's colour roles, by name, as CSS colour values ("#rrggbb" or
/// "rgb(r g b / a%)"): the effective palette plus everything derived from it.
/// Names follow libadwaita's variables (--window-bg-color…) and ShellShip's own
/// (--shellship-…).
pub fn variables(s: &Settings) -> Vec<(&'static str, String)> {
    let (dark, c) = palette(s);
    let k = |key: &str| c[key];
    let (window, toolbar, sidebar, text, secondary) = (k("window"), k("toolbar"), k("sidebar"), k("text"), k("secondary"));
    let (list, alternate, inactive, bars, lines, accent) = (k("list"), k("alternate"), k("inactive-selection"), k("bars"), k("lines"), k("accent"));

    // Text on the accent: white unless the accent is very light.
    let accent_fg = if accent.luminance() > 0.5 { Rgb(0.1, 0.1, 0.1) } else { WHITE };
    // The accent as a foreground colour (links, progress, focus) must read on the window.
    let accent_text = if dark { accent.mix(WHITE, 0.3) } else { accent.mix(BLACK, 0.1) };

    let mut v: Vec<(&str, String)> = vec![
        ("--window-bg-color", window.hex()),
        ("--window-fg-color", text.hex()),
        ("--view-bg-color", list.hex()),
        ("--view-fg-color", text.hex()),
        ("--headerbar-bg-color", toolbar.hex()),
        ("--headerbar-fg-color", text.mix(toolbar, 0.04).hex()),
        ("--headerbar-backdrop-color", toolbar.mix(window, 0.5).hex()),
        ("--headerbar-border-color", lines.hex()),
        ("--headerbar-shade-color", BLACK.alpha(if dark { 45 } else { 12 })),
        ("--sidebar-bg-color", sidebar.hex()),
        ("--sidebar-fg-color", text.mix(sidebar, 0.06).hex()),
        ("--sidebar-backdrop-color", sidebar.hex()),
        ("--popover-bg-color", window.mix(text, 0.025).hex()),
        ("--popover-fg-color", text.hex()),
        ("--dialog-bg-color", window.mix(text, 0.02).hex()),
        ("--dialog-fg-color", text.hex()),
        ("--card-bg-color", window.mix(text, if dark { 0.035 } else { 0.0 }).mix(WHITE, if dark { 0.0 } else { 0.6 }).hex()),
        ("--card-fg-color", text.hex()),
        ("--accent-bg-color", accent.hex()),
        ("--accent-color", accent_text.hex()),
        ("--accent-fg-color", accent_fg.hex()),
        ("--border-color", window.mix(text, 0.1).hex()),
        ("--shellship-zebra", if s.zebra { alternate.hex() } else { list.hex() }),
        ("--shellship-secondary", secondary.hex()),
        ("--shellship-faint", secondary.mix(window, 0.35).hex()),
        ("--shellship-pane-header", window.mix(toolbar, 0.3).hex()),
        ("--shellship-bar", bars.hex()),
        ("--shellship-line", lines.hex()),
        ("--shellship-column-line", list.mix(lines, 0.5).hex()),
        ("--shellship-inactive-selection", inactive.hex()),
        ("--shellship-inactive-selection-fg", text.hex()),
        ("--shellship-icon", text.mix(window, 0.25).hex()),
        ("--shellship-hover", text.alpha(4)),
        ("--shellship-tint", text.alpha(6)),
        ("--shellship-tint-strong", text.alpha(10)),
        ("--shellship-tab-selected", window.mix(text, if dark { 0.08 } else { 0.12 }).hex()),
        ("--shellship-chip", window.mix(text, if dark { 0.1 } else { 0.12 }).hex()),
        ("--shellship-chip-fg", text.mix(window, 0.1).hex()),
        ("--shellship-panel", window.mix(list, 0.5).hex()),
        ("--shellship-activity", window.mix(toolbar, 0.3).hex()),
        ("--shellship-trough", list.mix(text, if dark { 0.13 } else { 0.1 }).hex()),
        ("--shellship-paused", secondary.hex()),
    ];
    v.push(("--shellship-selected-meta", accent_fg.alpha(85)));

    v
}

/// The folder icon in a theme's folder colour: None for the shipped colour,
/// else the name and folder of a recoloured copy written to the cache.
pub fn folder_icon_file(colour: Rgb) -> Option<(String, std::path::PathBuf)> {
    let default = Rgb::parse(PRESETS[0].colors[11]).unwrap();
    if colour == default {
        return None;
    }
    let hex = colour.hex();
    let name = format!("shellship-folder-{}", &hex[1..]);
    let dir = crate::util::cache_dir().join("shellship").join("icons");
    let file = dir.join(format!("{name}.svg"));
    if !file.exists() {
        let _ = std::fs::create_dir_all(&dir);
        std::fs::write(&file, folder_svg(colour)).ok()?;
    }
    Some((name, dir))
}

/// ShellShip's folder icon (data/icons/.../shellship-folder.svg) in another colour.
pub fn folder_svg(c: Rgb) -> String {
    let back_top = c.mix(WHITE, 0.12).hex();
    let back_bottom = c.mix(BLACK, 0.1).hex();
    let front_top = c.mix(WHITE, 0.52).hex();
    let front_bottom = c.mix(WHITE, 0.26).hex();
    let edge = c.mix(WHITE, 0.78).hex();
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" viewBox="0 0 32 32">
  <defs>
    <linearGradient id="b" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{back_top}"/><stop offset="1" stop-color="{back_bottom}"/></linearGradient>
    <linearGradient id="f" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{front_top}"/><stop offset="1" stop-color="{front_bottom}"/></linearGradient>
  </defs>
  <path d="M3 7.5A2 2 0 0 1 5 5.5h7.2l2.6 2.5H27a2 2 0 0 1 2 2V25a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" fill="url(#b)"/>
  <path d="M3 11.5a2 2 0 0 1 2-2h22a2 2 0 0 1 2 2V25a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" fill="url(#f)"/>
  <path d="M3.6 10.4h24.8" stroke="{edge}" stroke-width="1" opacity=".7"/>
</svg>
"##
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_are_complete_and_valid() {
        for p in PRESETS {
            for c in p.colors {
                assert!(Rgb::parse(c).is_some(), "{} {c}", p.id);
            }
        }
        for (_, c) in ACCENTS {
            assert!(Rgb::parse(c).is_some());
        }
    }

    #[test]
    fn rgb_round_trip_and_mix() {
        assert_eq!(Rgb::parse("#1e1e1e").unwrap().hex(), "#1e1e1e");
        assert_eq!(Rgb::parse("#000000").unwrap().mix(WHITE, 0.5).hex(), "#808080");
        assert!(Rgb::parse("1e1e1e").is_none());
        assert!(Rgb::parse("#1e1e1").is_none());
    }

    #[test]
    fn edits_override_the_preset() {
        let mut s = Settings::default();
        s.colors.entry("shellship-dark".into()).or_default().insert("list".into(), "#102030".into());
        let v: BTreeMap<_, _> = variables(&s).into_iter().collect();
        assert_eq!(v["--view-bg-color"], "#102030");
        assert_eq!(v["--window-bg-color"], "#282828");
        s.zebra = false;
        assert!(variables(&s).contains(&("--shellship-zebra", "#102030".to_string())));
    }
}
