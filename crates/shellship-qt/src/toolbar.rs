//! The C interface for the toolbar: its layout (shared with the GTK version),
//! label style and per-item labels, where it sits, whether it and the menu bar
//! show, and the drops of the toolbar's settings.

use std::ffi::c_char;

use shellship_model::options::show_bars;
use shellship_model::settings::{self, Change, Zone};
use shellship_model::theme::{self, Rgb};
use shellship_model::toolbar::{self, Kind, MenuLine, Payload, apply_drop, parse_payload};
use shellship_model::icons;

use crate::ffi::{arg, out};
use crate::options::{FIELD, ROW};

/// The layout as lines: start, center, end (ids joined with ';'), style,
/// position, toolbar shown (1/0), menu bar shown (1/0), the bars are the title bar (1/0).
#[unsafe(no_mangle)]
pub extern "C" fn shellship_toolbar() -> *mut c_char {
    let t = settings::get().toolbar;
    let b = |v: bool| if v { "1" } else { "0" };
    out([t.start.join(";"), t.center.join(";"), t.end.join(";"), t.style.id().into(), t.position.clone(), b(t.visible).into(), b(t.menu_bar).into(), b(t.blend).into()].join("\n"))
}

/// Whether item `id` shows its label (`action_label`: labelled under "Icons, Text on Main Buttons").
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_toolbar_shows_label(id: *const c_char, action_label: bool) -> bool {
    settings::get().toolbar.shows_label(&unsafe { arg(id) }, action_label)
}

/// Show (1), hide (0) or reset to the style (-1) item `id`'s label.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_toolbar_set_label(id: *const c_char, shown: i32) {
    let id = unsafe { arg(id) };
    settings::update(Change::Toolbar, |s| {
        if shown < 0 {
            s.toolbar.labels.remove(&id);
        } else {
            s.toolbar.labels.insert(id, shown == 1);
        }
    });
}

/// "visible" or "menu-bar" (true/false).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_toolbar_set(name: *const c_char, value: *const c_char) {
    let (name, value) = unsafe { (arg(name), arg(value)) };
    settings::update(Change::Toolbar, |s| match name.as_str() {
        "visible" => show_bars(s, Some(value == "true"), None),
        "menu-bar" => show_bars(s, None, Some(value == "true")),
        _ => {}
    });
}

/// The toolbar's settings: drop `payload` ("tb:<zone>:<index>" or "add:<id>") at
/// `index` in `zone` ("start", "center", "end"), or remove it (zone empty).
/// False if nothing changed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_toolbar_drop(payload: *const c_char, zone: *const c_char, index: u32) -> bool {
    let (payload, zone) = unsafe { (arg(payload), arg(zone)) };
    let Some(p) = parse_payload(&payload, |_| true) else { return false };
    let target = Zone::parse(&zone).map(|z| (z, index as usize));
    if target.is_none() && !matches!(p, Payload::Placed(..)) {
        return false;
    }
    let before = settings::get().toolbar;
    let mut after = before.clone();
    apply_drop(&mut after, p, target);
    if after == before {
        return false;
    }
    settings::update(Change::Toolbar, |s| s.toolbar = after);
    true
}

/// Restore Defaults: the default items, style and labels; where the toolbar
/// sits and whether the bars show are kept.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_toolbar_reset() {
    settings::update(Change::Toolbar, |s| s.toolbar = s.toolbar.with_usual_items());
}

/// The items (toolbar.rs of shellship-model): id, label, icon, tip, kind, action, main button.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_toolbar_items() -> *mut c_char {
    let line = |i: toolbar::Item| {
        let kind = match i.kind {
            Kind::Action | Kind::Toggle => "action",
            Kind::BackForward => "back-forward",
            Kind::Views => "views",
            Kind::Favorites => "favorites",
            Kind::Connections => "connections",
            Kind::Search => "search",
            Kind::Space => "space",
            Kind::Flexible => "flexible",
            Kind::Separator => "separator",
        };
        [i.id.as_str(), &i.label, i.icon, &i.tip, kind, &i.action, if i.main { "1" } else { "0" }].join(FIELD)
    };
    out(toolbar::items().into_iter().map(line).collect::<Vec<_>>().join(ROW))
}

/// The menu of the item at `place` ("end:2", or empty): rows of do (id, label, and 1 or 0 for one of a choice),
/// action (id), sub (label) up to its end, and line.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_toolbar_menu(place: *const c_char) -> *mut c_char {
    fn add(menu: Vec<MenuLine>, rows: &mut Vec<String>) {
        for l in menu {
            match l {
                MenuLine::Do { id, label, on } => rows.push(["do", &id, &label, on.map_or("", |on| if on { "1" } else { "0" })].join(FIELD)),
                MenuLine::Action(id) => rows.push(["action", id].join(FIELD)),
                MenuLine::Sub(label, inside) => {
                    rows.push(["sub", label].join(FIELD));
                    add(inside, rows);
                    rows.push("end".into());
                }
                MenuLine::Line => rows.push("line".into()),
            }
        }
    }
    let mut rows = Vec::new();
    add(toolbar::menu(toolbar::parse_place(&unsafe { arg(place) })), &mut rows);
    out(rows.join(ROW))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_toolbar_act(place: *const c_char, id: *const c_char) {
    toolbar::act(toolbar::parse_place(&unsafe { arg(place) }), &unsafe { arg(id) });
}

/// The colours of the theme, those that are derived from them too: "name\t#rrggbb" per line. Empty: the desktop's.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_theme() -> *mut c_char {
    theme::for_qt();
    let s = settings::get();
    if s.qt_theme == "desktop" {
        return out(String::new());
    }
    let own = theme::palette(&s).1.into_iter().map(|(k, c)| (k, c.hex()));
    out(own.chain(theme::variables(&s)).map(|(k, c)| format!("{k}\t{c}")).collect::<Vec<_>>().join("\n"))
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_theme_reset() {
    theme::reset_colors();
}

/// Colours to choose from for an option: "name\t#rrggbb" per line.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_colour_choices(id: *const c_char) -> *mut c_char {
    let id = unsafe { arg(id) };
    let all = theme::choices(id.strip_prefix("colour:").unwrap_or("accent"));
    out(all.iter().map(|(hex, name)| format!("{name}\t{hex}")).collect::<Vec<_>>().join("\n"))
}

/// An icon of icons.rs as SVG.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_icon_svg(name: *const c_char, colour: *const c_char) -> *mut c_char {
    let (name, colour) = unsafe { (arg(name), arg(colour)) };
    out(icons::svg(&name, &colour).unwrap_or_default())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_folder_svg(colour: *const c_char) -> *mut c_char {
    out(Rgb::parse(&unsafe { arg(colour) }).map(theme::folder_svg).unwrap_or_default())
}

/// What About ShellShip says: name, version, what it is, copyright, address, licence; one per line.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_about() -> *mut c_char {
    use shellship_model::about;
    out([about::NAME, about::VERSION, about::WHAT, about::COPYRIGHT, about::HOME, about::home(), about::LICENSE].join("\n"))
}

/// The main window as last closed: size and maximized state into the
/// pointers, Qt's saveGeometry() record (base64, may be empty) as the result.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_window(width: *mut i32, height: *mut i32, maximized: *mut bool) -> *mut c_char {
    let s = settings::get();
    unsafe {
        *width = s.window_size.0;
        *height = s.window_size.1;
        *maximized = s.window_maximized;
    }
    out(s.qt_geometry)
}

/// Remember the main window (on closing): its normal size, whether it is
/// maximized, and Qt's saveGeometry() record as base64.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_save_window(width: i32, height: i32, maximized: bool, geometry: *const c_char) {
    let geometry = unsafe { arg(geometry) };
    settings::update(Change::Session, |s| {
        s.window_size = (width.clamp(400, 10000), height.clamp(300, 10000));
        s.window_maximized = maximized;
        s.qt_geometry = geometry;
    });
}
