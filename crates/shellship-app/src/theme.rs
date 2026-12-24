//! Themes in GTK: shellship_model::theme's colour roles written as CSS variables
//! into a provider above `style.css`, which uses only variables; libadwaita's
//! colour scheme; the folder icon.

use std::cell::RefCell;
use std::fmt::Write as _;

use gtk::gdk;

use crate::settings::{self, Settings};

pub use shellship_model::theme::*;

/// GTK colours for the colour editor.
pub trait RgbaExt {
    fn to_rgba(self) -> gdk::RGBA;
}

impl RgbaExt for Rgb {
    fn to_rgba(self) -> gdk::RGBA {
        gdk::RGBA::new(self.0, self.1, self.2, 1.0)
    }
}

pub fn from_rgba(c: &gdk::RGBA) -> Rgb {
    Rgb(c.red(), c.green(), c.blue())
}

/// The theme as CSS: variables for style.css, plus the list options.
pub fn css(s: &Settings) -> String {
    let mut out = String::from(":root {\n");
    for (name, value) in variables(s) {
        let _ = writeln!(out, "    {name}: {value};");
    }
    out.push_str("}\n");
    for d in settings::Density::ALL {
        let _ = writeln!(out, ".{} columnview > listview > row {{ min-height: {}px; }}", d.css_class(), d.row_height());
    }
    let _ = writeln!(out, "columnview {{ font-size: {:.2}em; }}", s.list_text as f32 * 0.95 / 100.0);
    tab_colours(&mut out);
    out
}

/// The colours of the tabs, as chosen in Settings. In the pane that is used the line of the tab in front begins after the bar.
fn tab_colours(out: &mut String) {
    let style = shellship_model::tablook::style();
    let full = |colour: &str| format!("linear-gradient({colour}, {colour})");
    let line = full("var(--accent-bg-color)");
    for (id, _, colour) in shellship_model::tablook::COLOURS {
        let _ = writeln!(out, ".tint-{id}, .tint-{id}.item-icon {{ color: {colour}; }}");
        let mix = |with: &str, part: u32, base: &str| format!("color-mix(in srgb, {with} {part}%, var({base}))");
        let mine = |tint: u32, plain: u32| if style.tint { mix(colour, tint, "--shellship-pane-header") } else { mix("var(--window-fg-color)", plain, "--shellship-pane-header") };
        let front = if style.tint { mix(colour, 24, "--shellship-tab-selected") } else { "var(--shellship-tab-selected)".into() };
        for (state, inside) in [("", mine(14, 4)), (":hover", mine(20, 8)), (":selected", front.clone())] {
            let tab = format!("tabbar tab.tab-{id}{state}");
            let _ = if style.bar {
                writeln!(out, ".shellship-pane {tab} {{ padding-left: 11px; background-color: {inside}; background-image: {}; background-size: 4px 100%; background-position: left; background-repeat: no-repeat; }}", full(colour))
            } else {
                // One shape in another. GTK leaves out the corners at the left of a border and of an inset shadow here.
                writeln!(out, ".shellship-pane {tab} {{ border: 1px solid transparent; min-height: 26px; padding: 0 4px 0 6px; background-origin: border-box; background-image: {}, {}; background-clip: padding-box, border-box; }}", full(&inside), full(colour))
            };
        }
        let tab = format!(".shellship-pane.active tabbar tab.tab-{id}:selected");
        let _ = if style.bar {
            writeln!(out, "{tab} {{ background-image: {line}, {}; background-size: calc(100% - 16px) 2px, 4px 100%; background-position: 10px 2px, 0 0; }}", full(colour))
        } else {
            writeln!(out, "{tab} {{ background-image: {line}, {}, {}; background-size: calc(100% - 12px) 2px, auto, auto; background-position: center 2px, 0 0, 0 0; background-repeat: no-repeat; background-clip: border-box, padding-box, border-box; }}", full(&front), full(colour))
        };
    }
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
    // While following the system our ColorScheme is Default, so `dark` is the desktop's.
    set_system_dark(sm.is_dark());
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
    let Some((name, dir)) = folder_icon_file(colour) else { return "shellship-folder".into() };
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
