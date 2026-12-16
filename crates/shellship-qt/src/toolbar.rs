//! The C interface for the toolbar: its layout (shared with the GTK version),
//! label style and per-item labels, where it sits, whether it and the menu bar
//! show, and Customize Toolbar's drops.

use std::ffi::c_char;

use shellship_model::settings::{self, Change, ToolbarLayout, ToolbarStyle, Zone};
use shellship_model::toolbar::{Payload, apply_drop, parse_payload};

use crate::ffi::{arg, out};

/// The layout as lines: start, center, end (ids joined with ';'), style,
/// position, toolbar shown (1/0), menu bar shown (1/0).
#[unsafe(no_mangle)]
pub extern "C" fn shellship_toolbar() -> *mut c_char {
    let t = settings::get().toolbar;
    let b = |v: bool| if v { "1" } else { "0" };
    out([t.start.join(";"), t.center.join(";"), t.end.join(";"), t.style.id().into(), t.position.clone(), b(t.visible).into(), b(t.menu_bar).into()].join("\n"))
}

/// Whether item `id` shows its label (`action_label`: labelled under "Icons, Labels on Actions").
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

/// "style" (a ToolbarStyle id), "position" (top/bottom/left/right),
/// "visible" or "menu-bar" (true/false).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_toolbar_set(name: *const c_char, value: *const c_char) {
    let (name, value) = unsafe { (arg(name), arg(value)) };
    settings::update(Change::Toolbar, |s| {
        let t = &mut s.toolbar;
        match name.as_str() {
            "style" => t.style = ToolbarStyle::parse(&value),
            "position" if ["top", "bottom", "left", "right"].contains(&value.as_str()) => t.position = value.clone(),
            "visible" => t.visible = value == "true",
            "menu-bar" => t.menu_bar = value == "true",
            _ => {}
        }
    });
}

/// Customize Toolbar: drop `payload` ("tb:<zone>:<index>" or "add:<id>") at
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
    settings::update(Change::Toolbar, |s| {
        let keep = s.toolbar.clone();
        s.toolbar = ToolbarLayout { visible: keep.visible, position: keep.position, menu_bar: keep.menu_bar, ..ToolbarLayout::default() };
    });
}

/// The highlight colour swatches (as the GTK version's accent swatches): "name\t#rrggbb" per line.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_accents() -> *mut c_char {
    out(shellship_model::theme::ACCENTS.iter().map(|(n, h)| format!("{n}\t{h}")).collect::<Vec<_>>().join("\n"))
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
