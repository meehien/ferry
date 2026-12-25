//! What the user does, given to the parts that it is for. The interface has one
//! callback for each thing (`ui/act.slint`); keys are sorted out here.

use std::rc::Rc;

use shellship_model::settings;
use shellship_model::shortcut::Shortcut;
use shellship_model::vfs::Location;
use slint::ComponentHandle;
use slint::platform::Key;

use crate::app::{PANES, SHEETS, app};
use crate::menus::Item;
use crate::models::colour;
use crate::sheet::{Open, Sheet};
use crate::{act, bars, files, icons, top, ui};

/// Further than any list goes.
const FAR: isize = 1 << 40;

/// What the interface calls. The tests want to know that all of it is used (`heard.rs`).
macro_rules! on {
    ($act:expr, $name:ident, |$($p:ident),*| $do:expr) => {
        $act.$name(|$($p),*| {
            crate::heard::note(|| stringify!($name).trim_start_matches("on_").replace('_', "-"));
            $do
        })
    };
    ($act:expr, $name:ident, || $do:expr) => {
        on!($act, $name, | | $do)
    };
}

pub fn connect(ui: &ui::AppWindow) {
    let icons = ui.global::<ui::Icons>();
    icons.on_get(|name, folder, side| icons::get(&name, folder, side));
    icons.on_plain(|name| icons::plain(&name));

    let a = ui.global::<ui::Act>();
    on!(a, on_run, |id| act::run(&id));
    on!(a, on_toast, || app().end_toast(None));
    on!(a, on_key_first, |text, ctrl, alt, shift, meta| key_first(&text, Held { ctrl, alt, shift, meta }));
    on!(a, on_key, |text, ctrl, alt, shift, meta| key(&text, Held { ctrl, alt, shift, meta }));
    panes(&a);
    around(&a);
    menus(&a);
    sheets(&a);
}

fn n(i: i32) -> usize {
    usize::try_from(i).unwrap_or(0)
}

/// The user is in this pane now, and its list has the keyboard.
fn touch(p: i32) {
    app().activate(n(p));
    app().focus();
}

// ---- the panes -----------------------------------------------------------------------------------

fn panes(a: &ui::Act) {
    on!(a, on_touch, |p| touch(p));
    on!(a, on_tab, |p, i| {
        touch(p);
        app().pane().select(n(i));
    });
    on!(a, on_tab_close, |p, i| {
        app().activate(n(p));
        app().pane().close(n(i));
    });
    on!(a, on_tab_menu, |p, i, x, y| {
        touch(p);
        app().pane().select(n(i));
        app().menus.open(act::entries(shellship_model::actions::tab_menu()), (x, y), 0.0, 0.0);
    });
    on!(a, on_tab_moved, |p, from, to| app().panes()[n(p)].move_tab(n(from), n(to)));
    on!(a, on_tab_drag, |p, i, x, y| files::tab_dragged(n(p), n(i), x, y));
    on!(a, on_tab_drop, |p, i, x, y| files::tab_dropped(n(p), n(i), x, y));
    on!(a, on_tab_add, |p, x, y| {
        touch(p);
        app().menus.open(bars::new_tab_menu(), (x, y), 0.0, 0.0);
    });
    on!(a, on_crumb, |p, i| {
        touch(p);
        let t = app().tab();
        if let Some((_, to)) = t.loc().crumbs().into_iter().nth(n(i)) {
            t.browser.navigate(to);
        }
    });
    on!(a, on_path_edit, |p, on| {
        app().activate(n(p));
        app().tab().editing.set(on);
        app().change(PANES);
    });
    on!(a, on_path_go, |p, text| {
        touch(p);
        let t = app().tab();
        t.editing.set(false);
        app().change(PANES);
        match typed_path(&t.loc(), &text) {
            Some(to) => app().go(to, false),
            None => app().toast(&format!("Can't go to “{text}”")),
        }
    });
    on!(a, on_filter, |p, text| app().panes()[n(p)].tab().filter(&text));
    on!(a, on_filter_close, |p, keep| {
        touch(p);
        let t = app().tab();
        if !keep {
            t.end_filter();
        } else if t.chosen().is_empty() {
            t.step(1, false);
        }
    });
    on!(a, on_retry, |p| app().panes()[n(p)].tab().browser.reload_now());

    on!(a, on_head, |p, id| {
        touch(p);
        let t = app().tab();
        let down = {
            let v = t.view.borrow();
            v.sort == id.as_str() && !v.descending
        };
        t.sort_by(&id, down);
    });
    on!(a, on_head_menu, |p, id, x, y| {
        touch(p);
        act::head_menu(&id, (x, y));
    });
    on!(a, on_head_width, |p, at, by, end| app().panes()[n(p)].widen(n(at), by, end));
    on!(a, on_head_moved, |p, id, x| app().panes()[n(p)].move_column(&id, x));
    on!(a, on_pane_size, |p, w, h| app().panes()[n(p)].resized(w, h));

    on!(a, on_press, |p, row, ctrl, shift| {
        touch(p);
        app().tab().pressed(usize::try_from(row).ok(), ctrl, shift);
    });
    on!(a, on_release, |p, row, ctrl, shift| app().panes()[n(p)].tab().released(n(row), ctrl, shift));
    on!(a, on_open, |p, row| {
        touch(p);
        files::open_row(n(row));
    });
    on!(a, on_menu, |p, row, x, y| {
        touch(p);
        let t = app().tab();
        let file = usize::try_from(row).ok().filter(|r| t.entry(*r).is_some_and(|e| !e.is_parent_row()));
        // One that is not selected yet is selected; beside the files nothing is.
        if file.is_none_or(|r| t.entry(r).is_some_and(|e| t.chosen().iter().all(|c| c.name != e.name))) {
            t.pressed(file, false, false);
        }
        act::context_menu(file.is_some(), (x, y));
    });
    on!(a, on_side_row, |p, after, i, twice| {
        touch(p);
        if !twice {
            app().tab().open_beside(after, n(i));
        }
    });
    on!(a, on_drag, |p, row, x, y, shift| files::dragged(n(p), row, x, y, shift));
    on!(a, on_drop, |x, y, shift| files::dropped(x, y, shift));
    on!(a, on_back, |p| {
        touch(p);
        app().tab().browser.back();
    });
    on!(a, on_forward, |p| {
        touch(p);
        app().tab().browser.forward();
    });
}

/// Where a typed path leads: a whole one, "~", an address like sftp://…, or one from this folder on.
fn typed_path(here: &Location, text: &str) -> Option<Location> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if text.contains("://") {
        return Location::from_uri(text);
    }
    let home = if here.server().is_some() { here.at("") } else { Location::home() };
    if here.is_full(text) {
        return Some(here.at(here.without_end(text)));
    }
    let (from, rest) = if text == "~" { (home, "") } else if here.is_in_home(text) { (home, &text[2..]) } else { (here.clone(), text) };
    let local = here.server().is_none();
    let parts = rest.split(|c| c == '/' || cfg!(windows) && local && c == '\\').filter(|p| !p.is_empty() && *p != ".");
    Some(parts.fold(from, |at, p| if p == ".." { at.parent().unwrap_or(at) } else { at.join(p) }))
}

// ---- toolbar, sidebar, panel -------------------------------------------------------------------------

fn around(a: &ui::Act) {
    on!(a, on_tool, |id, x, y| bars::tool_pressed(&id, x, y));
    on!(a, on_narrow, |text| app().tab().filter(&text));
    on!(a, on_search, |text| bars::search(&text));
    on!(a, on_search_leave, || app().focus());
    on!(a, on_bar_menu, |on, x, y| bars::bar_menu(&on, x, y));
    on!(a, on_status_menu, |x, y| app().menus.open(vec![act::item("show-status-bar")], (x, y), 0.0, 0.0));
    on!(a, on_tools_rest, |from, x, y| bars::rest_menu(n(from), x, y));
    on!(a, on_window_drag, || top::drag());
    on!(a, on_window_zoom, || top::zoom());
    on!(a, on_window_button, |n| top::button(n));
    on!(a, on_crumbs, |p, x, y| {
        touch(p);
        let t = app().tab();
        // The nearest first.
        let up = t.loc().crumbs().into_iter().rev().skip(1).map(|(name, to)| {
            let t = t.clone();
            Item::new(name, move || t.browser.navigate(to.clone()))
        });
        app().menus.open(up.collect(), (x, y), 0.0, 0.0);
    });
    on!(a, on_place, |i, new_tab| {
        app().bars.place(n(i), new_tab);
        app().focus();
    });
    on!(a, on_place_menu, |i, x, y| app().bars.place_menu(n(i), (x, y)));
    on!(a, on_sidebar_width, |by, begin| app().sidebar_width(by, begin));
    on!(a, on_split, |by, begin| app().split(by, begin));
    on!(a, on_split_reset, || app().split_reset());
    on!(a, on_panel_height, |by, begin| app().panel_height(by, begin));
    on!(a, on_panel, |i| app().bottom.select(n(i)));
    on!(a, on_panel_close, |i| app().bottom.close_output(n(i)));
    on!(a, on_panel_button, |id, x, y| app().bottom.button(&id, (x, y)));
    on!(a, on_job, |i, id, x, y| app().bottom.job(n(i), &id, (x, y)));
}

fn menus(a: &ui::Act) {
    on!(a, on_menu_title, |n, x, y, again| bars::title(n, x, y, again));
    on!(a, on_menu_hover, |level, i, x, y| app().menus.hover(n(level), n(i), (x, y)));
    on!(a, on_menu_pick, |level, i| app().menus.pick(n(level), n(i)));
    on!(a, on_menu_button, |level, i, what| app().menus.press(n(level), n(i), &what));
    on!(a, on_menu_close, || app().menus.close());
    on!(a, on_menu_place, |level, x, y, w| app().menus.placed(n(level), x, y, w));
}

// ---- windows ---------------------------------------------------------------------------------------------

/// Do something with the window on top.
fn top(f: impl FnOnce(&Rc<Open>, Rc<dyn Sheet>)) {
    if let Some(o) = app().sheets.top() {
        f(&o, o.sheet.clone());
        app().change(SHEETS);
    }
}

fn sheets(a: &ui::Act) {
    on!(a, on_row, |sheet, id, value| {
        if let Some(o) = app().sheets.with_id(&sheet) {
            o.sheet.clone().set(&id, &value);
            app().change(SHEETS);
        }
    });
    on!(a, on_row_typed, |id, value| top(|_, s| s.typed(&id, &value)));
    on!(a, on_row_default, |id| top(|_, s| s.reset(&id)));
    on!(a, on_row_choose, |id, x, y, w| {
        top(|o, s| {
            let (all, now) = o.choices_of(&id);
            let dots = all.iter().all(|(v, _)| v.starts_with('#'));
            let item = |(value, label): (String, String)| {
                let (on, dot) = (label == now || value == now, colour(&value));
                let (s, id) = (s.clone(), id.clone());
                let i = Item::new(label, move || {
                    s.clone().set(&id, &value);
                    app().change(SHEETS);
                })
                .radio(on);
                if dots { i.dot(dot) } else { i }
            };
            app().menus.open(all.into_iter().map(item).collect(), (x, y), 34.0, w);
        });
    });
    on!(a, on_row_button, |id, button, x, y| {
        top(|o, s| {
            if button == "keys" {
                let on = o.recording.borrow().as_deref() == Some(id.as_str());
                o.recording.replace((!on).then(|| id.to_string()));
                // Away from the field that has the keyboard, so that going back there is noticed.
                app().focus();
            } else {
                s.press(&id, &button, (x, y));
            }
        });
    });

    on!(a, on_row_moved, |row, to, behind| top(|_, s| s.moved(&row, &to, behind)));
    on!(a, on_side, |i| top(|_, s| s.side(n(i))));
    on!(a, on_side_open, |i| top(|_, s| s.side_open(n(i))));
    on!(a, on_side_find, |text| top(|_, s| s.side_find(&text)));
    on!(a, on_side_menu, |i, x, y| top(|_, s| app().menus.open(s.side_menu(n(i)), (x, y), 0.0, 0.0)));

    // Who goes into a field does not want to give a shortcut any more.
    on!(a, on_field, || {
        if let Some(o) = app().sheets.top()
            && o.recording.take().is_some()
        {
            app().change(SHEETS);
        }
    });
    on!(a, on_find, |text| top(|_, s| s.find(&text)));
    on!(a, on_line, |i, ctrl, shift| top(|o, _| o.pressed(n(i), ctrl, shift)));
    on!(a, on_line_open, |i| top(|o, s| open_line(o, s, n(i))));
    on!(a, on_line_check, |i| {
        top(|o, s| {
            // A click on the box of one that is selected is for all of them.
            let all = o.chosen();
            if all.contains(&n(i)) { s.check(&all) } else { s.check(&[n(i)]) }
        });
    });
    on!(a, on_line_menu, |i, x, y| top(|o, _| app().menus.open(o.menu(i), (x, y), 0.0, 0.0)));

    on!(a, on_button, |id, x, y| top(|_, s| s.button(&id, (x, y))));
    on!(a, on_close, || app().sheets.close_top());
    on!(a, on_enter, || top(enter));
}

fn open_line(o: &Rc<Open>, s: Rc<dyn Sheet>, i: usize) {
    if !o.is_title(i) {
        s.open(i);
    }
}

/// Return: the button in colour, or the line that is selected.
fn enter(o: &Rc<Open>, s: Rc<dyn Sheet>) {
    if let Some(b) = o.default_button() {
        s.button(&b, middle());
    } else if let Some(i) = o.chosen().first() {
        open_line(o, s, *i);
    }
}

/// For a menu that is opened with a key.
fn middle() -> (f32, f32) {
    let (w, h) = app().room();
    (w / 2.0, h / 2.0)
}

// ---- keys --------------------------------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Held {
    ctrl: bool,
    alt: bool,
    shift: bool,
    meta: bool,
}

impl Held {
    fn none(self) -> bool {
        !(self.ctrl || self.alt || self.meta)
    }
    fn write(self, key: &str) -> String {
        [(self.meta, "Meta+"), (self.ctrl, "Ctrl+"), (self.alt, "Alt+"), (self.shift, "Shift+")].iter().filter(|(on, _)| *on).map(|(_, t)| *t).collect::<String>() + key
    }
}

/// The names of shellship-model's shortcuts. None: only a modifier, or nothing that is known.
fn name(text: &str) -> Option<String> {
    const NAMES: &[(Key, &str)] = &[
        (Key::Escape, "Escape"),
        (Key::Return, "Return"),
        (Key::Tab, "Tab"),
        (Key::Backtab, "Backtab"),
        (Key::Backspace, "Backspace"),
        (Key::Delete, "Del"),
        (Key::Insert, "Insert"),
        (Key::Home, "Home"),
        (Key::End, "End"),
        (Key::PageUp, "PgUp"),
        (Key::PageDown, "PgDown"),
        (Key::UpArrow, "Up"),
        (Key::DownArrow, "Down"),
        (Key::LeftArrow, "Left"),
        (Key::RightArrow, "Right"),
        (Key::Space, "Space"),
        (Key::Menu, "Menu"),
        (Key::Pause, "Pause"),
    ];
    let mut chars = text.chars();
    let c = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    if let Some((_, name)) = NAMES.iter().find(|(k, _)| char::from(*k) == c) {
        return Some((*name).into());
    }
    let f = u32::from(c).wrapping_sub(u32::from(char::from(Key::F1)));
    if f < 24 {
        return Some(format!("F{}", f + 1));
    }
    // What is left of the keys without a character is in a private range.
    (!c.is_control() && !('\u{e000}'..='\u{f8ff}').contains(&c)).then(|| c.to_string())
}

/// Menus, a shortcut that is being recorded, and the arrow keys of a search come before a text field.
fn key_first(text: &str, held: Held) -> bool {
    let a = app();
    let name = name(text);
    if a.menus.is_open() {
        if let Some(k) = name {
            a.menus.key(&k);
        }
        return true;
    }
    let Some(o) = a.sheets.top() else { return false };
    let recording = o.recording.borrow().clone();
    if let Some(row) = recording {
        match name.as_deref() {
            None => {}
            Some("Escape") if held.none() => a.sheets.close_top(),
            Some(k) => {
                o.recording.replace(None);
                let none = k == "Backspace" && held.none();
                let keys = written(k, held).map_or_else(|| held.write(k), |s| s.to_string());
                o.sheet.clone().set(&row, if none { "" } else { &keys });
                a.change(SHEETS);
            }
        }
        return true;
    }
    if o.has_find() && o.has_table() && held.none() {
        match name.as_deref() {
            Some("Up") => o.step(-1, false),
            Some("Down") => o.step(1, false),
            Some("PgUp") => o.step(-10, false),
            Some("PgDown") => o.step(10, false),
            _ => return false,
        }
        return true;
    }
    false
}

/// The keys as a shortcut. A sign like "?" has its Shift in it.
fn written(key: &str, held: Held) -> Option<Shortcut> {
    let sign = key.chars().count() == 1 && !key.chars().all(char::is_alphanumeric);
    Shortcut::any(&Held { shift: held.shift && !sign, ..held }.write(key)).ok()
}

fn key(text: &str, held: Held) -> bool {
    let Some(name) = name(text) else { return false };
    if let Some(o) = app().sheets.top() {
        return sheet_key(&o, &name, held);
    }
    list_key(&name, held)
}

fn sheet_key(o: &Rc<Open>, key: &str, held: Held) -> bool {
    let s = o.sheet.clone();
    if s.clone().key(&held.write(key)) {
        app().change(SHEETS);
        return true;
    }
    match key {
        "Escape" => app().sheets.close_top(),
        "Return" if held.none() => top(enter),
        _ if !o.has_table() => return false,
        "Up" => o.step(-1, held.shift),
        "Down" => o.step(1, held.shift),
        "PgUp" => o.step(-10, held.shift),
        "PgDown" => o.step(10, held.shift),
        "Home" => o.step(-FAR, held.shift),
        "End" => o.step(FAR, held.shift),
        "Space" => s.check(&o.chosen()),
        "a" | "A" if held.ctrl => o.select_all(),
        "Menu" => app().menus.open(o.menu(-1), middle(), 0.0, 0.0),
        "F10" if held.shift => app().menus.open(o.menu(-1), middle(), 0.0, 0.0),
        _ => return false,
    }
    app().change(SHEETS);
    true
}

fn list_key(key: &str, held: Held) -> bool {
    let a = app();
    let t = a.tab();
    if key == "Space" && held.none() && t.toggle_current() {
        return true;
    }
    if let Some(id) = written(key, held).and_then(|s| act::with_shortcut(&s)) {
        act::run(&id);
        return true;
    }
    if !held.none() {
        return false;
    }
    let mode = t.view.borrow().mode.clone();
    let line = if mode == "icons" { a.pane().per_line() } else { 1 };
    match key {
        "Up" => t.step(-line, held.shift),
        "Down" => t.step(line, held.shift),
        "Left" if mode == "icons" => t.step(-1, held.shift),
        "Right" if mode == "icons" => t.step(1, held.shift),
        "Left" if mode == "columns" => t.browser.up(),
        "Right" if mode == "columns" => {
            if t.entry(t.current()).is_some_and(|e| e.is_dir) {
                files::open_selected();
            }
        }
        "PgUp" => t.step(-a.pane().page() * line, held.shift),
        "PgDown" => t.step(a.pane().page() * line, held.shift),
        "Home" => t.step(-FAR, held.shift),
        "End" => t.step(FAR, held.shift),
        "Tab" | "Backtab" => a.activate(1 - a.active()),
        "Escape" if t.filtering.get() || !t.narrow.borrow().text.is_empty() => t.end_filter(),
        "Escape" => a.end_toast(None),
        "Menu" => list_menu(),
        "F10" if held.shift => list_menu(),
        "F10" => {
            if a.mac() {
                return false;
            }
            if settings::peek(|s| s.toolbar.menu_bar) {
                a.bar_menu.set(0);
                a.change(crate::app::MENUS);
            } else {
                bars::tool_pressed("menu", 8.0, 40.0);
            }
        }
        k => {
            let mut chars = k.chars();
            let (Some(c), None) = (chars.next(), chars.next()) else { return false };
            if settings::peek(|s| s.typing == "filter") {
                let text = format!("{}{c}", t.narrow.borrow().text);
                t.filtering.set(true);
                t.filter(&text);
            } else {
                t.typed(c);
            }
        }
    }
    true
}

/// The menu of the right button, from the keyboard.
fn list_menu() {
    let a = app();
    let n = a.active();
    let (x, y) = (a.ui.get_area_x(), a.ui.get_area_y());
    let (w, h, share) = (a.ui.get_area_width(), a.ui.get_area_height(), a.ui.get_share());
    let (x, y) = match settings::peek(|s| s.panes.clone()).as_str() {
        "side" if n == 1 => (x + w * share, y),
        "stacked" if n == 1 => (x, y + h * share),
        _ => (x, y),
    };
    act::context_menu(!a.tab().chosen().is_empty(), (x + 40.0, y + 100.0));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_have_the_names_of_the_model() {
        let of = |k: Key| name(&slint::SharedString::from(k));
        assert_eq!(of(Key::F1).as_deref(), Some("F1"));
        assert_eq!(of(Key::F24).as_deref(), Some("F24"));
        assert_eq!(of(Key::Space).as_deref(), Some("Space"));
        assert_eq!(of(Key::Control), None);
        assert_eq!(of(Key::Shift), None);
        assert_eq!(name("a").as_deref(), Some("a"));
        let held = Held { ctrl: true, alt: false, shift: true, meta: false };
        assert_eq!(written("?", held).map(|s| s.to_string()).as_deref(), Some("Ctrl+?"));
        assert_eq!(written("b", held).map(|s| s.to_string()).as_deref(), Some("Ctrl+Shift+B"));
        assert_eq!(written("Del", Held { ctrl: false, ..held }).map(|s| s.to_string()).as_deref(), Some("Shift+Del"));
    }

    #[test]
    fn typed_paths() {
        let here = Location::from_uri("sftp://web/srv/www").unwrap();
        let to = |t: &str| typed_path(&here, t).map(|l| l.path_string());
        assert_eq!(to("/etc/").as_deref(), Some("/etc"));
        assert_eq!(to("a/b").as_deref(), Some("/srv/www/a/b"));
        assert_eq!(to("../x").as_deref(), Some("/srv/x"));
        assert_eq!(to(" "), None);
        assert_eq!(typed_path(&here, "sftp://db/var").unwrap().server().unwrap().host, "db");
        assert_eq!(typed_path(&here, "~").unwrap(), here.at(""));
    }
}
