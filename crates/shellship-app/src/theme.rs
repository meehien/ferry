//! Themes and the colour editor's model.
//!
//! A theme is twelve editable colours. Every other colour in the style sheet
//! (popovers, chips, troughs, hover tints…) is derived from them, so an edit
//! to one colour keeps the whole window consistent. The result is written as
//! CSS variables into a provider above `style.css`, which uses only variables.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt::Write as _;

use gtk::{gdk, glib};

use crate::settings::{self, Settings};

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
    pub fn to_rgba(self) -> gdk::RGBA {
        gdk::RGBA::new(self.0, self.1, self.2, 1.0)
    }
    pub fn from_rgba(c: &gdk::RGBA) -> Rgb {
        Rgb(c.red(), c.green(), c.blue())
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
    ("list", "Background", "File list"),
    ("alternate", "Alternate rows", "File list"),
    ("inactive-selection", "Selection in the other pane", "File list"),
    ("bars", "Path bar and column headers", "File list"),
    ("lines", "Separator lines", "File list"),
    ("folder", "Folder icons", "File list"),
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

/// The preset in use: "system" follows the desktop's dark/light preference.
pub fn active_preset(s: &Settings) -> &'static Preset {
    if s.theme == "system" {
        let dark = system_prefers_dark();
        return preset(if dark { "shellship-dark" } else { "light" });
    }
    preset(&s.theme)
}

fn system_prefers_dark() -> bool {
    // While following the system our ColorScheme is Default, so `dark` is the desktop's.
    adw::StyleManager::default().is_dark()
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

/// The theme as CSS: variables for style.css, plus the list options.
pub fn css(s: &Settings) -> String {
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

    let mut out = String::from(":root {\n");
    for (name, value) in &v {
        let _ = writeln!(out, "    {name}: {value};");
    }
    out.push_str("}\n");
    let _ = writeln!(out, "columnview > listview > row {{ min-height: {}px; }}", s.density.row_height());
    let _ = writeln!(out, "columnview {{ font-size: {:.2}em; }}", s.list_text as f32 / 100.0);
    out
}

thread_local! {
    static PROVIDER: RefCell<Option<gtk::CssProvider>> = const { RefCell::new(None) };
    static FOLDER_ICON: RefCell<String> = RefCell::new("shellship-folder".into());
}

/// Icon name for folders in the current theme.
pub fn folder_icon() -> String {
    FOLDER_ICON.with(|f| f.borrow().clone())
}

/// Apply the current settings: colour scheme, CSS variables, folder icon.
pub fn apply() {
    let s = settings::get();
    let sm = adw::StyleManager::default();
    sm.set_color_scheme(match s.theme.as_str() {
        "system" => adw::ColorScheme::Default,
        _ if active_preset(&s).dark => adw::ColorScheme::ForceDark,
        _ => adw::ColorScheme::ForceLight,
    });
    let display = gdk::Display::default().expect("a display");
    let css = css(&s);
    PROVIDER.with(|p| {
        let mut p = p.borrow_mut();
        let provider = p.get_or_insert_with(|| {
            let provider = gtk::CssProvider::new();
            gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1);
            provider
        });
        provider.load_from_string(&css);
    });
    let (_, c) = palette(&s);
    let name = folder_icon_for(c["folder"], &display);
    FOLDER_ICON.with(|f| *f.borrow_mut() = name);
}

/// Follow the desktop's dark/light switch while the theme is "system".
pub fn watch_system() {
    adw::StyleManager::default().connect_dark_notify(|_| {
        if settings::get().theme == "system" {
            apply();
        }
    });
}

/// The shipped folder icon, or a recoloured copy for an edited folder colour.
fn folder_icon_for(colour: Rgb, display: &gdk::Display) -> String {
    let default = Rgb::parse(PRESETS[0].colors[11]).unwrap();
    if colour == default {
        return "shellship-folder".into();
    }
    let hex = colour.hex();
    let name = format!("shellship-folder-{}", &hex[1..]);
    let dir = glib::user_cache_dir().join("shellship").join("icons");
    let file = dir.join(format!("{name}.svg"));
    if !file.exists() {
        let _ = std::fs::create_dir_all(&dir);
        if std::fs::write(&file, folder_svg(colour)).is_err() {
            return "shellship-folder".into();
        }
    }
    let theme = gtk::IconTheme::for_display(display);
    let path = theme.search_path();
    if path.iter().any(|p| p == &dir) {
        // Re-set the path so the theme rescans and finds the new file.
        theme.set_search_path(&path.iter().map(|p| p.as_path()).collect::<Vec<_>>());
    } else {
        theme.add_search_path(&dir);
    }
    name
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
        let out = css(&s);
        assert!(out.contains("--view-bg-color: #102030;"));
        assert!(out.contains("--window-bg-color: #282828;"));
        s.zebra = false;
        assert!(css(&s).contains("--shellship-zebra: #102030;"));
    }
}
