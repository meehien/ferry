//! Settings: pages at the side, a search over all of them, and the options as
//! shellship-model describes them. The colours, the columns and the lists of
//! commands are made here. Every change is active and saved at once.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use shellship_model::commands::{self, List};
use shellship_model::exec::spawn_local;
use shellship_model::options;
use shellship_model::settings::{self, ColumnLayout};
use shellship_model::theme;
use shellship_model::views;

use crate::app::{SHEETS, app};
use crate::draw::{Colour, Look};
use crate::{Front, for_gtk, front, qt};
use crate::menu::Item;
use crate::system::system;
use crate::sheet::{At, Btn, Row, RowKind, Sheet, Side, Tick, View, btn, sign};
use crate::sheets::ask::{Ask, ask, sure};
use crate::sheets::lists::Lists;

struct Window {
    page: Cell<usize>,
    search: RefCell<String>,
    problem: RefCell<String>,
    lists: Lists,
}

/// `page`: the id of the page to begin with ("": the first one).
pub fn open(page: &str) {
    thread_local! { static LAST: RefCell<Weak<Window>> = const { RefCell::new(Weak::new()) }; }
    let at = options::PAGES.iter().position(|p| p.id == page);
    if let Some(w) = LAST.with_borrow(Weak::upgrade).filter(|_| app().sheets.raise("settings")) {
        if let Some(at) = at {
            w.search.borrow_mut().clear();
            w.page.set(at);
        }
        return app().change(SHEETS);
    }
    let w = Rc::new(Window { page: Cell::new(at.unwrap_or(0)), search: RefCell::default(), problem: RefCell::default(), lists: Lists::default() });
    LAST.set(Rc::downgrade(&w));
    super::show(w, "side");
}

fn moves(first: bool, last: bool) -> [Btn; 2] {
    [sign("up", "up", "Move Up").when(!first), sign("down", "down", "Move Down").when(!last)]
}

/// The title of rows that can be put into another order.
pub(super) fn begin(title: &str, among: &str) -> Row {
    Row { id: "begin:".to_string() + among, ..Row::heading(title) }.among(among)
}

/// The steps from place `at` to the one where a row was dropped, among `count`; `to`: the place of that one, None: the end or the beginning.
fn steps(at: usize, to: Option<usize>, behind: bool, count: usize) -> isize {
    let gap = match to {
        Some(n) => n + usize::from(behind),
        None if behind => 0,
        None => count,
    };
    (gap - usize::from(gap > at)) as isize - at as isize
}

// ---- colours ---------------------------------------------------------------------------------------

fn colours() -> Vec<Row> {
    let s = settings::get();
    let preset = theme::active_preset(&s);
    let now = theme::colors_of(&s, preset);
    let edits = s.colors.get(preset.id);
    let gtk = front() == Front::Gtk;
    let reset = Row::new(RowKind::Buttons, "colours", "").buttons(vec![btn("reset", "Reset All Colors").pictured("edit-undo").when(edits.is_some() || qt())]);
    // The colours themselves are among the options of Qt's version; those of the desktop are not ours to change.
    if qt() {
        return if s.qt_theme == "desktop" { Vec::new() } else { vec![reset] };
    }
    let mut out = Vec::new();
    let mut last = "";
    for (key, label, group) in theme::KEYS {
        let hex = now[key].hex();
        let accent = *key == "accent";
        let mut r = Row::new(RowKind::Colour, &format!("colour:{key}"), label).value(&*hex);
        if *group != last {
            // GTK: the colours are those of the theme that is named below the first title, with the way back beside it.
            let first = last == "Accent";
            last = group;
            out.push(Row::heading(&match (accent, gtk) {
                (true, true) => String::new(),
                (true, false) => "Colors".into(),
                (false, true) => format!("{group} colors"),
                (false, false) => format!("{group} Colors"),
            }));
            if let Some(h) = out.last_mut().filter(|_| gtk && first) {
                h.detail = preset.name.into();
                out.push(Row::new(RowKind::Buttons, "colours", "").buttons(vec![btn("reset", "Reset All")]));
            }
        }
        if gtk && accent {
            r.title = "Accent color".into();
            r.hint = if r.buttons.iter().any(|b| b.on) { "Custom color" } else { "Custom color (in use)" }.into();
            r.buttons = theme::choices(key).into_iter().map(|(c, name)| Btn { on: c == hex, ..sign(&c, "", &name) }).collect();
        } else {
            r.choices = theme::choices(key);
        }
        r.changed = edits.is_some_and(|e| e.contains_key(*key));
        out.push(r);
    }
    if !gtk {
        out.push(reset);
    }
    out
}

/// GTK: the themes are pictures, and the accent colour comes right after them.
fn appearance(mut rows: Vec<Row>) -> Vec<Row> {
    let s = settings::get();
    let look = |id: &str| {
        let all = theme::colors_of(&s, theme::preset(id));
        let c = |key: &str| {
            let v = |v: f32| (v * 255.0).round() as u8;
            let c = all[key];
            Colour { r: v(c.0), g: v(c.1), b: v(c.2), a: 255 }
        };
        Look {
            accent: c("accent"),
            window: c("window"),
            toolbar: c("toolbar"),
            text: c("text"),
            secondary: c("secondary"),
            list: c("list"),
            alternate: c("alternate"),
            inactive_selection: c("inactive-selection"),
            bars: c("bars"),
            lines: c("lines"),
            folder: c("folder"),
        }
    };
    if let Some(r) = rows.iter_mut().find(|r| r.id == "theme") {
        r.looks = r.choices.iter().map(|(id, _)| if id == "system" { vec![look("shellship-dark"), look("light")] } else { vec![look(id)] }).collect();
    }
    let mut colours = colours();
    let rest = colours.split_off(2);
    rows.splice(2..2, colours);
    rows.extend(rest);
    rows
}

// ---- columns -----------------------------------------------------------------------------------------

fn columns() -> Vec<Row> {
    let c = settings::peek(|s| s.view.columns.clone());
    if front() == Front::Gtk {
        return columns_in_order(&c);
    }
    let mut out = Vec::new();
    for (remote, title) in [(false, "In Local Folders"), (true, "On Servers")] {
        let place = if remote { "server" } else { "local" };
        out.push(begin(title, &format!("columns:{place}")));
        let shown = shown_columns(&c, remote);
        for (i, id) in shown.iter().enumerate() {
            let mut b = moves(i == 0, i + 1 == shown.len()).to_vec();
            b.push(sign("hide", "close", "Hide"));
            out.push(Row::new(RowKind::Item, &format!("column:{place}:{id}"), column_name(id)).buttons(b).among(format!("columns:{place}")));
        }
        out.push(Row::new(RowKind::Buttons, &format!("columns:{place}"), "").among(format!("columns:{place}")).buttons(vec![btn("add", "Add Column…").when(shown.len() + 1 < ColumnLayout::of(remote).count())]));
    }
    out.push(Row::new(RowKind::Buttons, "columns", "").buttons(vec![btn("reset", "Reset Columns").when(c != ColumnLayout::default())]));
    out
}

/// GTK: all in one list, with boxes to tick for both kinds of folders.
fn columns_in_order(c: &ColumnLayout) -> Vec<Row> {
    let order = c.full_order();
    let mut out = vec![Row::heading("List View Columns"), Row::new(RowKind::Buttons, "columns", "").buttons(vec![btn("reset", "Reset")])];
    out.extend(order.iter().enumerate().map(|(i, id)| {
        let box_of = |label: &str, remote| Tick { label: label.into(), on: c.shows(id, remote), part: false, tip: String::new(), enabled: id != "name" };
        let mut r = Row::new(RowKind::Item, &format!("column:all:{id}"), column_name(id));
        r.cells = vec![box_of("Local", false), box_of("Servers", true)];
        r.buttons(vec![sign("up", "up", "Move left").when(i > 0), sign("down", "down", "Move right").when(i + 1 < order.len())])
    }));
    out
}

fn column_name(id: &str) -> &str {
    ColumnLayout::ALL.iter().find(|(k, _)| *k == id).map_or(id, |(_, t)| t)
}

fn shown_columns(c: &ColumnLayout, remote: bool) -> Vec<String> {
    c.full_order().into_iter().filter(|id| id != "name" && c.shows(id, remote)).collect()
}

pub(super) fn change_columns(f: impl FnOnce(&mut ColumnLayout)) {
    views::update(None, |v| f(&mut v.columns));
}

// ---- lists of commands -----------------------------------------------------------------------------------

fn command_list(list: List) -> Vec<Row> {
    let (name, title, add) = match list {
        List::Commands => ("commands", "Your Commands", "Add Command…"),
        List::Editors => ("editors", "Editors for File Types", "Add Editor…"),
    };
    let all = commands::all(list);
    let among = format!("commands:{name}");
    let gtk = front() == Front::Gtk;
    let mut out = vec![begin(title, &among)];
    for (i, e) in all.iter().enumerate() {
        // GTK: the row itself opens the form.
        let mut b = vec![if gtk { sign("open", "", "") } else { sign("edit", "edit", "Edit…") }];
        b.extend(moves(i == 0, i + 1 == all.len()));
        b.push(sign("remove", "trash", "Delete"));
        let mut r = Row::new(RowKind::Item, &format!("command:{name}:{}", e.id), &e.title).buttons(b).among(&*among);
        if !gtk {
            r.value = crate::menu::keys(&e.shortcut);
        }
        r.detail = if gtk && !e.shortcut.is_empty() { format!("{}  ·  {}", e.line, e.shortcut) } else { e.line.clone() };
        out.push(r);
    }
    // GTK: a sign beside the title, and a word where nothing is below it.
    if gtk && all.is_empty() {
        out.push(Row::new(RowKind::Item, "", "None yet"));
    }
    let add = if gtk { sign("add", "add", add.trim_end_matches('…')) } else { btn("add", add) };
    out.push(Row::new(RowKind::Buttons, &among, "").among(&*among).buttons(vec![add]));
    out
}

// ---- all settings ------------------------------------------------------------------------------------------

/// The files with settings.
const OURS: (&str, &str) = ("ShellShip settings", "ini");

fn export() {
    let file = system().save_kind("Export Settings", "shellship-settings.ini", OURS);
    let write = |file: &std::path::Path| {
        settings::export(file)?;
        // Qt says only what went wrong.
        if !qt() {
            app().toast(&format!("Saved to {}", file.display()));
        }
        Ok(())
    };
    crate::files::save_in(file, write, crate::files::not_saved);
}

/// `me`: it begins again.
fn import(me: Rc<Window>) {
    spawn_local(async move {
        let Some(file) = system().choose_kind("Import Settings", OURS).await else { return };
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let text = "The file also sets the editor, the terminal and your own commands, which are programs that ShellShip starts. Import only a file you trust. The present settings are kept as settings.before-import.ini.";
        let mut question = format!("Replace all settings with those in “{name}”?");
        let mut text = text.to_string();
        // GTK has a short title, and says all in the text.
        if front() == Front::Gtk {
            question = "Import Settings?".into();
            text = format!("All settings are replaced with those in “{name}”. {text}");
        }
        if sure(("Import Settings", "warning"), &question, &text, btn("import", "Import").danger()).await {
            match settings::import(&file) {
                Err(e) => app().toast(&e),
                // All rows have other values now: GTK makes them anew, Qt begins with the first page.
                Ok(()) => match front() {
                    Front::Gtk => {
                        app().sheets.close_top();
                        open("");
                    }
                    Front::Qt => me.page.set(0),
                    Front::Desktop => app().toast("The settings were imported"),
                },
            }
            app().change(SHEETS);
        }
    });
}

// ---- the window ---------------------------------------------------------------------------------------------

fn page_rows(id: &str, lists: &Lists) -> Vec<Row> {
    let mut rows = Row::options(&options::rows(id, front()));
    match id {
        "general" => {
            rows.push(Row::heading("All Settings"));
            rows.push(Row::new(RowKind::Buttons, "all", "").buttons(vec![btn("export", "Export…").pictured("document-export"), btn("import", "Import…").pictured("document-import")]).help("With favorites and connections, without passwords and keys"));
        }
        "appearance" if front() == Front::Gtk => return appearance(rows),
        "appearance" => rows.extend(colours()),
        // Below the heading.
        "keys" => drop(rows.splice(1..1, super::keys::store_rows())),
        // Qt has tables with buttons for these lists, which stand on pages of their own.
        "columns" if qt() => rows = lists.columns(),
        "editing" if qt() => rows.push(lists.commands(List::Editors)),
        "commands" if qt() => rows.push(lists.commands(List::Commands)),
        "columns" => rows.extend(columns()),
        // Qt has them above the options.
        "toolbar" if qt() => drop(rows.splice(..0, super::toolbar::rows())),
        "toolbar" => {
            // GTK has them all in one picture of the toolbar.
            rows.extend(for_gtk(Some(Row::heading("Items")), None));
            rows.extend(super::toolbar::rows());
        }
        "editing" => rows.extend(command_list(List::Editors)),
        "commands" => rows.extend(command_list(List::Commands)),
        _ => {}
    }
    rows
}

fn found(text: &str) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut last = String::new();
    for r in options::search(text, front()) {
        let section = if r.section.is_empty() { options::page_title(&r.page).to_string() } else { format!("{} › {}", options::page_title(&r.page), r.section) };
        if section != last {
            rows.push(Row::heading(&section));
            last = section;
        }
        rows.push(Row::option(&r));
    }
    let pages = options::search_pages(text);
    if !pages.is_empty() {
        rows.push(Row::heading("Pages"));
        let mut all: Vec<_> = pages.iter().map(|p| btn(p.id, p.title).icon(&page_icon(p))).collect();
        // Qt's version has them below each other.
        let line = if qt() { 1 } else { all.len() };
        while !all.is_empty() {
            rows.push(Row::new(RowKind::Buttons, "pages", "").buttons(all.drain(..line).collect()));
        }
    }
    if rows.is_empty() && front() == Front::Gtk {
        rows.push(Row { detail: format!("No setting has “{}”", text.trim()), ..Row::heading("Nothing found") });
    } else if rows.is_empty() {
        rows.push(Row::new(RowKind::Note, "", &format!("Nothing found for “{}”", text.trim())));
    }
    rows
}

impl Window {
    fn tell(&self, r: Result<(), String>) {
        self.problem.replace(r.err().unwrap_or_default());
        app().change(SHEETS);
    }

    /// Something else has the keys (None: the default ones): ask first.
    fn with_keys(self: Rc<Self>, id: String, keys: Option<String>) {
        spawn_local(async move {
            if let Some((title, text)) = options::takes_from(&id, keys.as_deref())
                // GTK: Return gives it, without the colour.
                && ask(Ask::new(&title, &text, vec![btn("cancel", "Cancel"), for_gtk(btn("use", "Use Here").usual(), btn("use", "Use Here").primary())]).within("Keyboard Shortcut", "question").short()).await.is_none_or(|a| a.button != "use")
            {
                return;
            }
            self.tell(match &keys {
                Some(k) => options::set(&id, k),
                None => options::reset(&id),
            });
        });
    }
}

fn page_icon(p: &options::Page) -> String {
    // Qt has the pictures of its desktop.
    crate::look::of(if qt() { p.icons.1 } else { p.icons.0 }).into()
}

impl Sheet for Window {
    fn size(&self) -> &'static str {
        "settings"
    }
    /// What is set can be seen in the main window at the same time.
    fn beside(&self) -> bool {
        true
    }

    fn view(&self) -> View {
        let search = self.search.borrow().clone();
        let page = &options::PAGES[self.page.get()];
        let looking = !search.trim().is_empty();
        let side = options::PAGES.iter().enumerate().map(|(i, p)| Side { title: p.title.into(), icon: page_icon(p), on: i == self.page.get() && !looking, ..Side::blank() });
        View {
            resets: true,
            title: "Settings".into(),
            side: Some(side.collect()),
            // In letters; those of Qt's lists stand closer.
            side_width: if qt() { 26.0 } else { 28.0 },
            side_find: Some(("Search settings".into(), search.clone())),
            // Qt's version says it only at the side.
            heading: if qt() { String::new() } else if looking { "Search".into() } else { page.title.into() },
            rows: if looking { found(&search) } else { page_rows(page.id, &self.lists) },
            // Qt has the two lists beside each other.
            halves: qt() && !looking && page.id == "columns",
            bad: true,
            status: self.problem.borrow().clone(),
            right: vec![btn("close", "Close")],
            ..View::default()
        }
    }

    fn set(self: Rc<Self>, id: &str, value: &str) {
        if let Some(key) = id.strip_prefix("colour:") {
            return self.tell(theme::edit(key, Some(value)));
        }
        let Some(row) = options::row_of(id) else { return };
        if row.kind == options::Shape::Keys {
            return self.with_keys(id.into(), Some(value.into()));
        }
        if row.value != value {
            // An empty field is the default.
            let empty = value.trim().is_empty() && matches!(row.kind, options::Shape::Text { .. } | options::Shape::Number { .. });
            self.tell(if empty { options::reset(id) } else { options::set(id, value) });
        }
    }
    fn reset(self: Rc<Self>, id: &str) {
        match id.strip_prefix("colour:") {
            Some(key) => self.tell(theme::edit(key, None)),
            None if options::row_of(id).is_some_and(|r| r.kind == options::Shape::Keys) => self.with_keys(id.into(), None),
            None => self.tell(options::reset(id)),
        }
    }

    fn press(self: Rc<Self>, id: &str, button: &str, at: At) {
        if self.lists.press(id, button) {
            return app().change(SHEETS);
        }
        let menu = |m: Vec<Item>| crate::menu::open(m, at, 0.0, 0.0);
        let parts: Vec<&str> = id.splitn(3, ':').collect();
        let step = if button == "up" { -1 } else { 1 };
        match (parts[0], button) {
            ("all", "export") => export(),
            ("all", _) => import(self.clone()),
            ("pages", page) => {
                self.search.borrow_mut().clear();
                self.page.set(options::PAGES.iter().position(|p| p.id == page).unwrap_or(0));
            }
            ("colours", _) => theme::reset_colors(),
            ("store", what) => super::keys::change_store(what),
            ("columns", "reset") => change_columns(|c| *c = ColumnLayout::default()),
            ("columns", _) => {
                let remote = parts[1] == "server";
                let c = settings::peek(|s| s.view.columns.clone());
                let hidden = ColumnLayout::of(remote).filter(|(id, _)| *id != "name" && !c.shows(id, remote));
                menu(hidden.map(|(id, label)| Item::new(*label, move || change_columns(|c| c.set_shown(id, remote, true)))).collect());
            }
            ("column", what) if parts.len() == 3 => {
                let (remote, id) = (parts[1] == "server", parts[2]);
                change_columns(|c| match what {
                    "hide" => c.set_shown(id, remote, false),
                    _ if parts[1] != "all" => c.move_shown(id, remote, step),
                    "up" | "down" => {
                        let mut order = c.full_order();
                        let at = order.iter().position(|o| o == id);
                        if let Some((at, to)) = at.and_then(|n| Some((n, n.checked_add_signed(step).filter(|to| *to < order.len())?))) {
                            order.swap(at, to);
                            c.order = order;
                        }
                    }
                    // One of its boxes.
                    n => c.set_shown(id, n == "1", !c.shows(id, n == "1")),
                });
            }
            ("tools" | "tool" | "new", _) => super::toolbar::press(&parts, button, at),
            ("commands", _) => super::command::open(List::parse(parts[1]), None),
            ("command", what) if parts.len() == 3 => {
                let (list, id) = (List::parse(parts[1]), parts[2]);
                match what {
                    "edit" | "open" => super::command::open(list, Some(id)),
                    "remove" => commands::remove(list, id),
                    _ => commands::shift(list, id, step),
                }
            }
            _ => {
                let (me, own) = (self.clone(), id.to_string());
                super::press(options::row_of(id), button, at, move |v| me.clone().set(&own, v));
            }
        }
        app().change(SHEETS);
    }

    fn moved(self: Rc<Self>, row: &str, to: &str, behind: bool) {
        // "begin:" and the others of the list are its ends.
        let (from, to): (Vec<&str>, Vec<&str>) = (row.splitn(3, ':').collect(), to.trim_start_matches("begin:").splitn(3, ':').collect());
        let [kind, place, id] = from[..] else { return };
        let there = to.get(2).copied();
        match kind {
            "tool" | "new" => super::toolbar::moved(&from, &to, behind),
            "column" => change_columns(|c| {
                let (remote, all) = (place == "server", shown_columns(c, place == "server"));
                let of = |id: &str| all.iter().position(|x| x == id);
                if let Some(at) = of(id) {
                    c.move_shown(id, remote, steps(at, there.and_then(of), behind, all.len()));
                }
            }),
            "command" => {
                let list = List::parse(place);
                let all = commands::all(list);
                let of = |id: &str| all.iter().position(|e| e.id == id);
                if let Some(at) = of(id) {
                    commands::shift(list, id, steps(at, there.and_then(of), behind, all.len()));
                }
            }
            _ => {}
        }
        app().change(SHEETS);
    }

    fn side(self: Rc<Self>, n: usize) {
        if n < options::PAGES.len() {
            self.page.set(n);
            self.search.borrow_mut().clear();
            self.tell(Ok(()));
        }
    }
    fn side_find(self: Rc<Self>, text: &str) {
        self.search.replace(text.into());
        self.tell(Ok(()));
    }
    fn button(self: Rc<Self>, _id: &str, _at: At) {
        app().sheets.close_this(&self);
    }
}

#[cfg(test)]
mod tests {
    use super::steps;

    #[test]
    fn a_row_goes_where_it_is_dropped() {
        let to = |at: usize, to, behind| {
            let mut v = vec!['a', 'b', 'c', 'd'];
            let c = v.remove(at);
            v.insert(at.saturating_add_signed(steps(at, to, behind, 4)), c);
            v.into_iter().collect::<String>()
        };
        assert_eq!(to(0, Some(2), false), "bacd");
        assert_eq!(to(0, Some(2), true), "bcad");
        assert_eq!(to(3, Some(1), false), "adbc");
        assert_eq!(to(3, Some(1), true), "abdc");
        assert_eq!(to(1, Some(1), true), "abcd");
        assert_eq!(to(2, None, true), "cabd");
        assert_eq!(to(1, None, false), "acdb");
    }
}
