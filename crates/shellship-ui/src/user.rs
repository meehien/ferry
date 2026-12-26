//! What the user can do: one function for each thing, and a version of the program calls nothing else. `at` is a place in
//! the window in pixels, `p` a pane (0 or 1), and rows, lines and tabs are counted from 0.

use std::rc::Rc;

use shellship_model::{actions, settings};
use shellship_model::shortcut::Shortcut;
use shellship_model::vfs::Location;

use crate::app::{PANES, SHEETS, SIDE, app};
use crate::draw::{Colour, Panes, ViewMode};
use crate::menu::{self, Item};
use crate::sheet::{Open, Sheet};
use crate::{Front, act, bars, files};

/// Further than any list goes.
const FAR: isize = 1 << 40;

type At = (f32, f32);

/// The tests want to know that all of these are used (`heard.rs`).
macro_rules! user {
    ($($(#[$doc:meta])* fn $name:ident($($p:ident: $kind:ty),* $(,)?) $(-> $gives:ty)? $do:block)*) => {$(
        $(#[$doc])*
        pub fn $name($($p: $kind),*) $(-> $gives)? {
            crate::heard::note(|| stringify!($name).replace('_', "-"));
            $do
        }
    )*};
}

/// The user is in this pane now, and its list has the keyboard.
fn enter_pane(p: usize) {
    app().activate(p);
    app().focus();
}

/// The right button, and a press beside the files or on something of the pane. GTK: the keyboard goes only where GTK takes it.
fn point_at_pane(p: usize) {
    if crate::front() == Front::Gtk { app().activate(p) } else { enter_pane(p) }
}

// ---- the panes -----------------------------------------------------------------------------------

user! {
    /// An action by its name, as in the settings of the keys.
    fn run(id: &str) {
        act::run(id);
    }

    /// The pane was pressed anywhere.
    fn touch(p: usize) {
        point_at_pane(p);
    }

    /// The toolkit gave the keyboard to something in this pane.
    fn focused(p: usize) {
        app().activate(p);
    }

    fn tab(p: usize, i: usize) {
        enter_pane(p);
        app().pane().select(i);
    }

    fn tab_close(p: usize, i: usize) {
        app().activate(p);
        app().pane().close(i);
    }

    fn tab_menu(p: usize, i: usize, at: At) {
        enter_pane(p);
        app().pane().select(i);
        menu::open(act::entries(shellship_model::actions::tab_menu()), at, 0.0, 0.0);
    }

    fn tab_moved(p: usize, from: usize, to: usize) {
        app().panes()[p].move_tab(from, to);
    }

    /// A tab is on its way to the other pane.
    fn tab_drag(p: usize, i: usize, at: At) {
        files::tab_dragged(p, i, at.0, at.1);
    }

    /// True: the other pane has it now.
    fn tab_drop(p: usize, i: usize, at: At) -> bool {
        files::tab_dropped(p, i, at.0, at.1)
    }

    /// The "+" beside the tabs.
    fn tab_add(p: usize, at: At) {
        point_at_pane(p);
        menu::open(bars::new_tab_menu(), at, 0.0, 0.0);
    }

    /// A part of the path.
    fn crumb(p: usize, i: usize) {
        enter_pane(p);
        let t = app().tab();
        if let Some((_, to)) = t.loc().crumbs().into_iter().nth(i) {
            t.browser.navigate(to);
        }
    }

    /// The menu of the folders above this one.
    fn crumbs(p: usize, at: At) {
        enter_pane(p);
        let t = app().tab();
        // The nearest first.
        let up = t.loc().crumbs().into_iter().rev().skip(1).map(|(name, to)| {
            let t = t.clone();
            Item::new(name, move || t.browser.navigate(to.clone()))
        });
        menu::open(up.collect(), at, 0.0, 0.0);
    }

    /// The path becomes a field, or ends to be one.
    fn path_edit(p: usize, on: bool) {
        app().activate(p);
        app().tab().editing.set(on);
        app().change(PANES);
    }

    fn path_go(p: usize, text: &str) {
        enter_pane(p);
        let t = app().tab();
        t.editing.set(false);
        app().change(PANES);
        match typed_path(&t.loc(), text) {
            Some(to) => app().go(to, false),
            None => app().toast(&format!("Can't go to “{text}”")),
        }
    }

    fn filter(p: usize, text: &str) {
        app().panes()[p].tab().filter(text);
    }

    /// Leave the field of the filter; the list stays narrowed with `keep`.
    fn filter_close(p: usize, keep: bool) {
        enter_pane(p);
        let t = app().tab();
        if !keep {
            t.end_filter();
        } else if crate::front() == Front::Gtk {
            // GTK: the first one that is found, always.
            t.first();
        } else if t.chosen().is_empty() {
            t.step(1, false);
        }
    }

    fn retry(p: usize) {
        app().panes()[p].tab().browser.reload_now();
    }

    /// One of `Pane::ways` out of a folder that can't be shown.
    fn way(p: usize, id: &str) {
        enter_pane(p);
        crate::failed::press(&app().tab(), id);
    }

    /// The title of a column.
    fn head(p: usize, id: &str) {
        enter_pane(p);
        let t = app().tab();
        let down = {
            let v = t.view.borrow();
            v.sort == id && !v.descending
        };
        t.sort_by(id, down);
    }

    fn head_menu(p: usize, id: &str, at: At) {
        point_at_pane(p);
        act::head_menu(id, at);
    }

    /// The line before column `column` was dragged by so much since the button was pressed; `end`: it was let go.
    fn head_width(p: usize, column: usize, by: f32, end: bool) {
        app().panes()[p].widen(column, by, end);
    }

    /// The line before column `column` was pressed twice: the column on its left becomes as wide as its longest text.
    fn head_fit(p: usize, column: usize) {
        app().panes()[p].fit(column);
    }

    /// The title of a column was dropped at `x` of the row of titles.
    fn head_moved(p: usize, id: &str, x: f32) {
        app().panes()[p].move_column(id, x);
    }

    /// The pane is as wide as this, and its list so high.
    fn pane_size(p: usize, width: f32, height: f32) {
        app().panes()[p].resized(width, height);
    }

    /// None: the empty place below the list.
    fn press(p: usize, row: Option<usize>, ctrl: bool, shift: bool) {
        if row.is_some() { enter_pane(p) } else { point_at_pane(p) }
        app().tab().pressed(row, ctrl, shift);
    }

    /// These rows are selected now and no others: a frame that was drawn around them, or what a screen reader selects.
    fn choose(p: usize, rows: &[usize]) {
        app().panes()[p].tab().choose(rows);
    }

    fn release(p: usize, row: usize, ctrl: bool, shift: bool) {
        app().panes()[p].tab().released(row, ctrl, shift);
    }

    /// A double click.
    fn open(p: usize, row: usize) {
        enter_pane(p);
        files::open_row(row);
    }

    /// The right button. None: the empty place below the list.
    fn menu(p: usize, row: Option<usize>, at: At) {
        point_at_pane(p);
        let t = app().tab();
        let file = row.filter(|r| t.entry(*r).is_some_and(|e| !e.is_parent_row()));
        // One that is not selected yet is selected; beside the files nothing is.
        if file.is_none_or(|r| t.entry(r).is_some_and(|e| t.chosen().iter().all(|c| c.name != e.name))) {
            t.pressed(file, false, false);
        }
        act::context_menu(file.is_some(), at);
    }

    /// The menu that a key asks for.
    fn keys_menu(p: usize, at: At) {
        enter_pane(p);
        act::context_menu(!app().tab().chosen().is_empty(), at);
    }

    /// A row of a folder beside this one, in the view of columns. `column`: which of `Pane::before`; None: `Pane::after`.
    fn side_row(p: usize, column: Option<usize>, row: usize, twice: bool) {
        enter_pane(p);
        if !twice {
            app().tab().open_beside(column, row);
        }
    }

    /// The pointer moves with the button held, on the window. It was pressed on `row`.
    fn drag(p: usize, row: Option<usize>, at: At, shift: bool) {
        files::dragged(p, row, at.0, at.1, shift);
    }

    /// The same where the toolkit drags: `row` is on its way until this returns.
    fn lift(p: usize, row: usize) {
        files::lift(p, row);
    }

    fn drop(at: At, shift: bool) {
        files::dropped(at.0, at.1, shift);
    }

    /// Files of another program were dropped on the window. With Shift they are moved.
    fn drop_files(all: &[std::path::PathBuf], at: At, shift: bool) {
        files::dropped_files(all, at.0, at.1, shift);
    }

    fn back(p: usize) {
        enter_pane(p);
        app().tab().browser.back();
    }

    fn forward(p: usize) {
        enter_pane(p);
        app().tab().browser.forward();
    }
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

user! {
    /// A button of the toolbar; `at`: below it.
    fn tool(id: &str, at: At) {
        bars::tool_pressed(id, at.0, at.1);
    }

    /// The search field: the list in front is narrowed to this.
    fn narrow(text: &str) {
        app().tab().filter(text);
    }

    /// Return in the search field: with everything below the folder.
    fn search(text: &str) {
        bars::search(text);
    }

    /// Back to the files.
    fn search_leave() {
        app().focus();
    }

    /// The menu to edit the toolbar. `place`: `Tool::place` of the button under the pointer, or "".
    fn bar_menu(place: &str, at: At) {
        bars::bar_menu(place, at.0, at.1);
    }

    fn status_menu(at: At) {
        menu::open(vec![act::item("show-status-bar")], at, 0.0, 0.0);
    }

    /// The buttons that have no room, from number `from`.
    fn tools_rest(from: usize, at: At) {
        bars::rest_menu(from, at.0, at.1);
    }

    /// A line of the sidebar.
    fn place(i: usize, new_tab: bool) {
        app().bars.place(i, new_tab);
        // Qt's sidebar has the keyboard after a click, as all lists of its desktop.
        if !crate::qt() {
            app().focus();
        }
    }

    fn place_menu(i: usize, at: At) {
        app().bars.place_menu(i, at);
    }

    /// The edge of the sidebar was pressed (`begin`), or dragged by so much since then. The same for the next ones.
    fn sidebar_width(by: f32, begin: bool) {
        app().sidebar_width(by, begin);
    }

    /// The divider of the panes.
    fn split(by: f32, begin: bool) {
        app().split(by, begin);
    }

    fn split_reset() {
        app().split_reset();
    }

    fn panel_height(by: f32, begin: bool) {
        app().panel_height(by, begin);
    }

    /// A title of the panel at the bottom.
    fn panel(i: usize) {
        app().bottom.select(i);
    }

    fn panel_close(i: usize) {
        app().bottom.close_output(i);
    }

    fn panel_button(id: &str, at: At) {
        app().bottom.button(id, at);
    }

    /// What happens when all transfers are done: the nth of the choices.
    fn then(n: usize) {
        app().bottom.then(n);
    }

    /// A button of a transfer.
    fn job(i: usize, id: &str, at: At) {
        app().bottom.job(i, id, at);
    }

    /// The short message was pressed.
    fn toast() {
        app().end_toast(None);
    }

    /// The window is to be closed: ask first, if something runs.
    fn quit() {
        crate::sheets::small::quit();
    }
}

// ---- windows inside the window ---------------------------------------------------------------------------

/// Do something with the window on top.
fn top(f: impl FnOnce(&Rc<Open>, Rc<dyn Sheet>)) {
    if let Some(o) = app().sheets.top() {
        f(&o, o.sheet.clone());
        app().change(SHEETS);
    }
}

user! {
    /// The value of a row was changed: chosen, switched, or typed and left. That can come when another window is already
    /// on top, so it says which one it is for.
    fn row(sheet: &str, id: &str, value: &str) {
        if let Some(o) = app().sheets.with_id(sheet) {
            o.sheet.clone().set(id, value);
            app().change(SHEETS);
        }
    }

    /// This window has the keyboard now, or the main one (""), where they are windows of their own.
    fn front(sheet: &str) {
        app().sheets.activate(sheet);
    }

    /// It is being typed.
    fn row_typed(id: &str, value: &str) {
        top(|_, s| s.typed(id, value));
    }

    /// Choice `n` of a row, from a list that the toolkit shows.
    fn row_pick(id: &str, n: usize) {
        top(|o, s| {
            if let Some((value, _)) = o.choices_of(id).0.get(n) {
                s.set(id, value);
            }
        });
    }

    /// Back to the default.
    fn row_default(id: &str) {
        top(|_, s| s.reset(id));
    }

    /// The list of its choices, below a field that is so wide.
    fn row_choose(id: &str, at: At, width: f32) {
        top(|o, s| {
            let (all, now) = o.choices_of(id);
            let dots = all.iter().all(|(v, _)| v.starts_with('#'));
            let item = |(value, label): (String, String)| {
                let (on, dot) = (label == now || value == now, Colour::parse(&value));
                let (s, id) = (s.clone(), id.to_string());
                let i = Item::new(label, move || {
                    s.clone().set(&id, &value);
                    app().change(SHEETS);
                })
                .radio(on);
                match dot {
                    Some(dot) if dots => i.dot(dot),
                    _ => i,
                }
            };
            menu::open(all.into_iter().map(item).collect(), at, 34.0, width);
        });
    }

    /// A button of a row, or "keys" for its field of a shortcut.
    fn row_button(id: &str, button: &str, at: At) {
        top(|o, s| {
            if button == "keys" {
                let on = o.recording.borrow().as_deref() == Some(id);
                o.recording.replace((!on).then(|| id.to_string()));
                // Away from the field that has the keyboard, so that going back there is noticed.
                app().focus();
            } else {
                s.press(id, button, at);
            }
        });
    }

    /// To the place of another row, or behind it.
    fn row_moved(row: &str, to: &str, behind: bool) {
        top(|_, s| s.moved(row, to, behind));
    }

    /// A line of the list at the side.
    fn side(i: usize) {
        top(|_, s| s.side(i));
    }

    fn side_open(i: usize) {
        top(|_, s| s.side_open(i));
    }

    fn side_find(text: &str) {
        top(|_, s| s.side_find(text));
    }

    fn side_menu(i: usize, at: At) {
        top(|_, s| menu::open(s.side_menu(i), at, 0.0, 0.0));
    }

    /// A field has the keyboard now: who goes there does not want to give a shortcut any more.
    fn field() {
        if let Some(o) = app().sheets.top()
            && o.recording.take().is_some()
        {
            app().change(SHEETS);
        }
    }

    fn find(text: &str) {
        top(|_, s| s.find(text));
    }

    fn line(i: usize, ctrl: bool, shift: bool) {
        top(|o, _| o.pressed(i, ctrl, shift));
    }

    fn line_open(i: usize) {
        top(|o, s| open_line(o, s, i));
    }

    /// Its box.
    fn line_check(i: usize) {
        top(|o, s| {
            // A click on the box of one that is selected is for all of them.
            let all = o.chosen();
            if all.contains(&i) { s.check(&all) } else { s.check(&[i]) }
        });
    }

    /// None: below the lines.
    fn line_menu(i: Option<usize>, at: At) {
        top(|o, _| menu::open(o.menu(i), at, 0.0, 0.0));
    }

    /// A button of the window.
    fn button(id: &str, at: At) {
        top(|_, s| s.button(id, at));
    }

    fn close() {
        app().sheets.close_top();
    }

    /// Return in a field.
    fn enter() {
        top(press_default);
    }
}

fn open_line(o: &Rc<Open>, s: Rc<dyn Sheet>, i: usize) {
    if !o.is_title(i) {
        s.open(i);
    }
}

/// Return: the button in colour, or the line that is selected.
fn press_default(o: &Rc<Open>, s: Rc<dyn Sheet>) {
    if let Some(b) = o.default_button() {
        s.button(&b, middle());
    } else if let Some(i) = o.chosen().first() {
        open_line(o, s, *i);
    }
}

/// For a menu that is opened with a key.
fn middle() -> At {
    let (w, h) = app().screen().room();
    (w / 2.0, h / 2.0)
}

// ---- keys --------------------------------------------------------------------------------------------------

/// What is held while a key is pressed. On macOS `ctrl` is Command and `meta` is Control.
#[derive(Clone, Copy, Debug, Default)]
pub struct Held {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
}

impl Held {
    fn none(self) -> bool {
        !(self.ctrl || self.alt || self.meta)
    }
    fn write(self, key: &str) -> String {
        [(self.meta, "Meta+"), (self.ctrl, "Ctrl+"), (self.alt, "Alt+"), (self.shift, "Shift+")].iter().filter(|(on, _)| *on).map(|(_, t)| *t).collect::<String>() + key
    }
}

user! {
    /// Before anything that has the keyboard: a shortcut that is being recorded, and the arrow keys of a search. True: it
    /// is taken. `key` is a letter or sign, or Escape, Return, Tab, Backtab, Backspace, Del, Insert, Home, End, PgUp,
    /// PgDown, Up, Down, Left, Right, Space, Menu, Pause or F1 to F24. None: only what is held, or an unknown one.
    fn key_first(key: Option<&str>, held: Held) -> bool {
        let a = app();
        let Some(o) = a.sheets.top() else { return false };
        let recording = o.recording.borrow().clone();
        if let Some(row) = recording {
            match key {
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
            match key {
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

    /// After anything that has the keyboard. True: it is taken.
    fn key(key: Option<&str>, held: Held) -> bool {
        let Some(key) = key else { return false };
        match app().sheets.top() {
            Some(o) => sheet_key(&o, key, held),
            None => list_key(key, held),
        }
    }

    /// The same where the keyboard is on something beside the files that moves it by the arrow keys and Tab itself.
    fn key_beside(key: Option<&str>, held: Held) -> bool {
        let Some(key) = key else { return false };
        match app().sheets.top() {
            Some(o) => sheet_key(&o, key, held),
            None => match key {
                "Escape" | "F10" | "Menu" => list_key(key, held),
                _ => shortcut(key, held),
            },
        }
    }
}

/// The keys as a shortcut. A sign like "?" has its Shift in it.
fn written(key: &str, held: Held) -> Option<Shortcut> {
    let sign = key.chars().count() == 1 && !key.chars().all(char::is_alphanumeric);
    Shortcut::any(&Held { shift: held.shift && !sign, ..held }.write(key)).ok()
}

fn sheet_key(o: &Rc<Open>, key: &str, held: Held) -> bool {
    let s = o.sheet.clone();
    if s.clone().key(&held.write(key)) {
        app().change(SHEETS);
        return true;
    }
    match key {
        "Escape" => app().sheets.close_top(),
        // The window is what this key closes there.
        _ if o.is_own() && written(key, held).is_some_and(|k| actions::keys("close-tab").contains(&k.to_string())) => app().sheets.close_top(),
        "Return" if held.none() => top(press_default),
        _ if !o.has_table() => return false,
        "Up" => o.step(-1, held.shift),
        "Down" => o.step(1, held.shift),
        "PgUp" => o.step(-10, held.shift),
        "PgDown" => o.step(10, held.shift),
        "Home" => o.step(-FAR, held.shift),
        "End" => o.step(FAR, held.shift),
        "Space" => s.check(&o.chosen()),
        "a" | "A" if held.ctrl => o.select_all(),
        "Menu" => menu::open(o.menu(None), middle(), 0.0, 0.0),
        "F10" if held.shift => menu::open(o.menu(None), middle(), 0.0, 0.0),
        _ => return false,
    }
    app().change(SHEETS);
    true
}

fn shortcut(key: &str, held: Held) -> bool {
    let id = written(key, held).and_then(|s| act::with_shortcut(&s));
    id.iter().for_each(|id| act::run(id));
    id.is_some()
}

fn list_key(key: &str, held: Held) -> bool {
    let a = app();
    let t = a.tab();
    if key == "Space" && held.none() && t.toggle_current() {
        return true;
    }
    if shortcut(key, held) {
        return true;
    }
    let mode = ViewMode::of(&t.view.borrow().mode);
    let line = if mode == ViewMode::Icons { a.pane().per_line() } else { 1 };
    if !held.none() {
        // GTK: with Control the keyboard moves alone (and Control+Space selects there).
        let by = match key {
            "Up" => -line,
            "Down" => line,
            "Left" if mode == ViewMode::Icons => -1,
            "Right" if mode == ViewMode::Icons => 1,
            "PgUp" => -a.pane().page() * line,
            "PgDown" => a.pane().page() * line,
            "Home" => -FAR,
            "End" => FAR,
            _ => return false,
        };
        let alone = crate::front() == Front::Gtk && held.ctrl && !(held.alt || held.meta || held.shift);
        if alone {
            t.walk(by);
        }
        return alone;
    }
    match key {
        "Up" => t.step(-line, held.shift),
        "Down" => t.step(line, held.shift),
        "Left" if mode == ViewMode::Icons => t.step(-1, held.shift),
        "Right" if mode == ViewMode::Icons => t.step(1, held.shift),
        // GTK leaves these keys to the window.
        "Left" | "Right" if mode == ViewMode::Columns && crate::front() == Front::Gtk => return false,
        "Left" if mode == ViewMode::Columns => t.browser.up(),
        "Right" if mode == ViewMode::Columns => {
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
        "Escape" if t.narrow.borrow().tag.is_some() => {
            t.set_tag(None);
            a.change(SIDE);
        }
        "Escape" => a.end_toast(None),
        "Menu" => list_menu(),
        "F10" if held.shift => list_menu(),
        "F10" => {
            if a.screen().is_mac() {
                return false;
            }
            if crate::act::menu_bar() {
                a.screen().open_menu_bar();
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
    let (x, y, w, h) = a.screen().area();
    let (x, y) = match Panes::now() {
        Panes::Side if a.active() == 1 => (x + w * a.share(), y),
        Panes::Stacked if a.active() == 1 => (x, y + h * a.share()),
        _ => (x, y),
    };
    act::context_menu(!a.tab().chosen().is_empty(), (x + 40.0, y + 100.0));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_from_keys() {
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
