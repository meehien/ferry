//! Themes in GTK: the colours of shellship-ui written as CSS variables into a provider above `style.css`, which uses only
//! variables; a class for each colour that a tab, a sign or a tag has; libadwaita's colour scheme; the picture of a folder.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::fmt::Write as _;

use gtk::gdk;
use shellship_ui::draw::{Colour, Theme};
use shellship_ui::look;

/// The least height of a row in the lists of the windows, in pixels.
const ROWS: i32 = 27;

thread_local! {
    static PROVIDER: gtk::CssProvider = added(1);
    static COLOURS: gtk::CssProvider = added(1);
    static THEME: RefCell<Option<Theme>> = const { RefCell::new(None) };
    /// The colours that have a class.
    static SEEN: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) };
    static ROW: Cell<i32> = const { Cell::new(0) };
    static FOLDER: RefCell<String> = const { RefCell::new(String::new()) };
}

fn added(above: u32) -> gtk::CssProvider {
    let p = gtk::CssProvider::new();
    gtk::style_context_add_provider_for_display(&display(), &p, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + above);
    p
}

fn display() -> gdk::Display {
    gdk::Display::default().expect("a display")
}

pub fn rgba(c: Colour) -> gdk::RGBA {
    let part = |v: u8| f32::from(v) / 255.0;
    gdk::RGBA::new(part(c.r), part(c.g), part(c.b), part(c.a))
}

pub fn hex(c: &gdk::RGBA) -> String {
    let v = |v: f32| (v * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", v(c.red()), v(c.green()), v(c.blue()))
}

/// The class of what has this colour.
pub fn tint(c: Colour) -> String {
    let hex = format!("{:02x}{:02x}{:02x}", c.r, c.g, c.b);
    let id = class(&hex);
    if SEEN.with_borrow_mut(|s| s.insert(hex)) {
        colours();
    }
    id
}

fn class(hex: &str) -> String {
    format!("tint-{hex}")
}

/// Takes the class of a colour away from what is drawn again.
pub fn plain(w: &impl gtk::prelude::IsA<gtk::Widget>) {
    use gtk::prelude::WidgetExt;
    w.css_classes().iter().filter(|c| c.starts_with("tint-")).for_each(|c| w.remove_css_class(c));
}

fn colours() {
    let css = THEME.with_borrow(|t| t.as_ref().map(|t| SEEN.with_borrow(|s| of_colours(t, s))));
    if let Some(css) = css {
        COLOURS.with(|p| p.load_from_string(&css));
    }
}

/// The colours of the tabs, as chosen in Settings. In the pane that is used the line of the tab in front begins after the bar.
fn of_colours(t: &Theme, colours: &BTreeSet<String>) -> String {
    let mut text = String::new();
    let out = &mut text;
    let full = |colour: &str| format!("linear-gradient({colour}, {colour})");
    let line = full("var(--accent-bg-color)");
    for hex in colours {
        let (id, colour) = (class(hex), format!("#{hex}"));
        let colour = colour.as_str();
        let _ = writeln!(out, ".{id}, .{id}.item-icon {{ color: {colour}; }}\n.tag-dot.{id}, .swatch.{id} {{ background-color: {colour}; }}");
        let mix = |with: &str, part: u32, base: &str| format!("color-mix(in srgb, {with} {part}%, var({base}))");
        let mine = |tint: u32, plain: u32| if t.tab_tint { mix(colour, tint, "--shellship-pane-header") } else { mix("var(--window-fg-color)", plain, "--shellship-pane-header") };
        let front = if t.tab_tint { mix(colour, 24, "--shellship-tab-selected") } else { "var(--shellship-tab-selected)".into() };
        for (state, inside) in [("", mine(14, 4)), (":hover", mine(20, 8)), (":selected", front.clone())] {
            let tab = format!("tabbar tab.{id}{state}");
            let _ = if t.tab_bar {
                writeln!(out, ".shellship-pane {tab} {{ padding-left: 11px; background-color: {inside}; background-image: {}; background-size: 4px 100%; background-position: left; background-repeat: no-repeat; }}", full(colour))
            } else {
                // One shape in another. GTK leaves out the corners at the left of a border and of an inset shadow here.
                writeln!(out, ".shellship-pane {tab} {{ border: 1px solid transparent; min-height: 26px; padding: 0 4px 0 6px; background-origin: border-box; background-image: {}, {}; background-clip: padding-box, border-box; }}", full(&inside), full(colour))
            };
        }
        let tab = format!(".shellship-pane.active tabbar tab.{id}:selected");
        let _ = if t.tab_bar {
            writeln!(out, "{tab} {{ background-image: {line}, {}; background-size: calc(100% - 16px) 2px, 4px 100%; background-position: 10px 2px, 0 0; }}", full(colour))
        } else {
            writeln!(out, "{tab} {{ background-image: {line}, {}, {}; background-size: calc(100% - 12px) 2px, auto, auto; background-position: center 2px, 0 0, 0 0; background-repeat: no-repeat; background-clip: border-box, padding-box, border-box; }}", full(&front), full(colour))
        };
    }
    text
}

/// The picture of a folder in the present theme.
pub fn folder_icon() -> String {
    FOLDER.with_borrow(Clone::clone)
}

/// The height of a row, which is an option of the lists.
pub fn row_height(h: f32) {
    if ROW.replace(h as i32) != h as i32 {
        write();
    }
}

fn write() {
    let mut out = String::from(":root {\n");
    for (name, value) in look::variables() {
        let _ = writeln!(out, "    {name}: {value};");
    }
    let _ = writeln!(out, "}}\ncolumnview > listview > row {{ min-height: {}px; }}\n.shellship-pane columnview > listview > row {{ min-height: {}px; }}", ROWS, ROW.get());
    let list = THEME.with_borrow(|t| t.as_ref().map_or(1.0, |t| t.list_text));
    let _ = writeln!(out, "columnview:not(.large) {{ font-size: {:.2}em; }}", list * 0.95);
    PROVIDER.with(|p| p.load_from_string(&out));
}

/// The colour scheme, the variables and the picture of folders.
pub fn apply(t: &Theme) {
    let (system, dark) = (adw::ColorScheme::Default, if t.dark { adw::ColorScheme::ForceDark } else { adw::ColorScheme::ForceLight });
    let scheme = if look::follows_system() { system } else { dark };
    if adw::StyleManager::default().color_scheme() != scheme {
        adw::StyleManager::default().set_color_scheme(scheme);
    }
    THEME.set(Some(t.clone()));
    write();
    colours();
    FOLDER.set(folder());
}

/// Tell shellship-ui about the desktop's dark and light, which can be seen while no scheme is forced.
pub fn follow_system() {
    let now = |m: &adw::StyleManager| {
        if m.color_scheme() == adw::ColorScheme::Default {
            shellship_ui::set_dark(m.is_dark());
        }
    };
    let m = adw::StyleManager::default();
    now(&m);
    m.connect_dark_notify(now);
    m.connect_color_scheme_notify(now);
}

/// The picture that comes with the program, or a copy in the colour of the user.
fn folder() -> String {
    let Some((name, dir)) = look::folder_icon() else { return "shellship-folder".into() };
    let theme = gtk::IconTheme::for_display(&display());
    let path = theme.search_path();
    if path.contains(&dir) {
        // Set again, so that the theme finds the new file.
        theme.set_search_path(&path.iter().map(|p| p.as_path()).collect::<Vec<_>>());
    } else {
        theme.add_search_path(&dir);
    }
    name
}
