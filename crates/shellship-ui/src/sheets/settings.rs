//! Settings: pages at the side, a search over all of them, and the options as
//! shellship-model describes them. The colours, the columns, the toolbar and the
//! lists of commands are made here. Every change is active and saved at once.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use shellship_model::commands::{self, List};
use shellship_model::exec::spawn_local;
use shellship_model::options;
use shellship_model::settings::{self, Change, ColumnLayout, ToolbarLayout, Zone};
use shellship_model::theme;
use shellship_model::toolbar::{self, Payload};
use shellship_model::views;

use crate::app::{SHEETS, app};
use crate::front;
use crate::menu::Item;
use crate::system::system;
use crate::sheet::{At, Btn, Row, RowKind, Sheet, Side, View, btn, sign};
use crate::sheets::ask::{Ask, ask, failed, sure};
use crate::sheets::lists::{self, Lists};

struct Window {
    page: Cell<usize>,
    search: RefCell<String>,
    problem: RefCell<String>,
    lists: Lists,
}

/// `page`: the id of the page to begin with ("": the first one).
pub fn open(page: &str) {
    let page = options::PAGES.iter().position(|p| p.id == page).unwrap_or(0);
    super::show(Rc::new(Window { page: Cell::new(page), search: RefCell::default(), problem: RefCell::default(), lists: Lists::default() }), "side");
}

fn moves(first: bool, last: bool) -> [Btn; 2] {
    [sign("up", "up", "Move Up").when(!first), sign("down", "down", "Move Down").when(!last)]
}

/// The title of rows that can be put into another order.
fn begin(title: &str, among: &str) -> Row {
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
    let reset = Row::new(RowKind::Buttons, "colours", "").buttons(vec![btn("reset", "Reset All Colors").pictured("edit-undo").when(edits.is_some() || crate::qt())]);
    // The colours themselves are among the options of Qt's version; those of the desktop are not ours to change.
    if crate::qt() {
        return if s.qt_theme == "desktop" { Vec::new() } else { vec![reset] };
    }
    let mut out = Vec::new();
    let mut last = "";
    for (key, label, group) in theme::KEYS {
        if *group != last {
            last = group;
            out.push(Row::heading(&if *key == "accent" { "Colors".into() } else { format!("{group} Colors") }));
        }
        let mut r = Row::new(RowKind::Colour, &format!("colour:{key}"), label).value(now[key].hex()).choices(theme::choices(key));
        r.changed = edits.is_some_and(|e| e.contains_key(*key));
        out.push(r);
    }
    out.push(reset);
    out
}

// ---- columns -----------------------------------------------------------------------------------------

fn columns() -> Vec<Row> {
    let c = settings::peek(|s| s.view.columns.clone());
    let mut out = Vec::new();
    for (remote, title) in [(false, "In Local Folders"), (true, "On Servers")] {
        let place = if remote { "server" } else { "local" };
        out.push(begin(title, &format!("columns:{place}")));
        let shown = shown_columns(&c, remote);
        for (i, id) in shown.iter().enumerate() {
            let label = ColumnLayout::ALL.iter().find(|(k, _)| k == id).map_or(id.as_str(), |(_, t)| t);
            let mut b = moves(i == 0, i + 1 == shown.len()).to_vec();
            b.push(sign("hide", "close", "Hide"));
            out.push(Row::new(RowKind::Item, &format!("column:{place}:{id}"), label).buttons(b).among(format!("columns:{place}")));
        }
        out.push(Row::new(RowKind::Buttons, &format!("columns:{place}"), "").among(format!("columns:{place}")).buttons(vec![btn("add", "Add Column…").when(shown.len() + 1 < ColumnLayout::of(remote).count())]));
    }
    out.push(Row::new(RowKind::Buttons, "columns", "").buttons(vec![btn("reset", "Reset Columns").when(c != ColumnLayout::default())]));
    out
}

fn shown_columns(c: &ColumnLayout, remote: bool) -> Vec<String> {
    c.full_order().into_iter().filter(|id| id != "name" && c.shows(id, remote)).collect()
}

pub(super) fn change_columns(f: impl FnOnce(&mut ColumnLayout)) {
    views::update(None, |v| f(&mut v.columns));
}

// ---- the toolbar ---------------------------------------------------------------------------------------

const ZONES: [(Zone, &str); 3] = [(Zone::Start, "Items at the Left"), (Zone::Center, "Items in the Middle"), (Zone::End, "Items at the Right")];

fn tools() -> Vec<Row> {
    let l = settings::peek(|s| s.toolbar.clone());
    let all = toolbar::items();
    let mut out = Vec::new();
    for (zone, title) in ZONES {
        out.push(Row { id: format!("begin:tools:{}", zone.id()), ..begin(title, "tools") });
        let ids = l.zone(zone);
        for (i, p) in ids.iter().enumerate().filter_map(|(i, id)| Some((i, all.iter().find(|p| p.id == *id)?))) {
            let b = vec![sign("more", "more", "More"), sign("hide", "close", "Remove from Toolbar")];
            let mut r = Row::new(RowKind::Item, &format!("tool:{}:{i}", zone.id()), &p.label).buttons(b).among("tools");
            r.icon = p.icon.into();
            out.push(r);
        }
        out.push(Row::new(RowKind::Buttons, &format!("tools:{}", zone.id()), "").among("tools").buttons(vec![btn("add", "Add Item…")]));
    }
    out.push(Row::new(RowKind::Buttons, "tools", "").buttons(vec![btn("reset", "Restore Default Items")]));
    out
}

/// The items of the toolbar are read from the settings too, so `f` runs before those change.
pub(super) fn change_tools(f: impl FnOnce(&mut ToolbarLayout)) {
    let mut tools = settings::peek(|s| s.toolbar.clone());
    f(&mut tools);
    settings::update(Change::Toolbar, |s| s.toolbar = tools);
}

/// To put something on the toolbar that is not there.
fn new_tools(zone: Zone) -> Vec<Item> {
    let l = settings::peek(|s| s.toolbar.clone());
    let there = toolbar::items().into_iter().filter(|p| toolbar::repeatable(&p.id) || !l.contains(&p.id));
    there
        .map(|p| {
            let id = p.id.clone();
            Item::new(p.label, move || change_tools(|l| toolbar::apply_drop(l, Payload::New(id.clone()), Some((zone, usize::MAX)))))
        })
        .collect()
}

fn tool_menu(zone: Zone, at: usize) -> Vec<Item> {
    let l = settings::peek(|s| s.toolbar.clone());
    let Some(id) = l.zone(zone).get(at).cloned() else { return Vec::new() };
    let mut m: Vec<Item> = [("Move Up", at.checked_sub(1)), ("Move Down", Some(at + 1).filter(|n| *n < l.zone(zone).len()))]
        .into_iter()
        .map(|(label, to)| Item::new(label, move || change_tools(|l| if let Some(to) = to { l.zone_mut(zone).swap(at, to) })).when(to.is_some()))
        .collect();
    m.push(Item::line());
    if toolbar::items().iter().any(|p| p.id == id && p.has_text()) {
        let now = l.labels.get(&id).copied();
        for (label, to) in [("Text as Set for the Whole Toolbar", None), ("Show Text", Some(true)), ("Hide Text", Some(false))] {
            let id = id.clone();
            let set = move || {
                change_tools(|l| match to {
                    Some(on) => drop(l.labels.insert(id.clone(), on)),
                    None => drop(l.labels.remove(&id)),
                });
            };
            m.push(Item::new(label, set).radio(now == to));
        }
        m.push(Item::line());
    }
    for (to, label) in [(Zone::Start, "Move to the Left"), (Zone::Center, "Move to the Middle"), (Zone::End, "Move to the Right")] {
        if to != zone {
            m.push(Item::new(label, move || change_tools(|l| toolbar::apply_drop(l, Payload::Placed(zone, at), Some((to, usize::MAX))))));
        }
    }
    m
}

// ---- lists of commands -----------------------------------------------------------------------------------

fn command_list(list: List) -> Vec<Row> {
    let (name, title, add) = match list {
        List::Commands => ("commands", "Your Commands", "Add Command…"),
        List::Editors => ("editors", "Editors for File Types", "Add Editor…"),
    };
    let all = commands::all(list);
    let among = format!("commands:{name}");
    let mut out = vec![begin(title, &among)];
    for (i, e) in all.iter().enumerate() {
        let mut b = vec![sign("edit", "edit", "Edit…")];
        b.extend(moves(i == 0, i + 1 == all.len()));
        b.push(sign("remove", "trash", "Delete"));
        let mut r = Row::new(RowKind::Item, &format!("command:{name}:{}", e.id), &e.title).value(crate::menu::keys(&e.shortcut)).buttons(b).among(&*among);
        r.detail.clone_from(&e.line);
        out.push(r);
    }
    out.push(Row::new(RowKind::Buttons, &among, "").among(&*among).buttons(vec![btn("add", add)]));
    out
}

// ---- all settings ------------------------------------------------------------------------------------------

fn export() {
    crate::files::save_to("Export Settings", "shellship-settings.ini", |file| {
        settings::export(file)?;
        if !crate::qt() {
            app().toast(&format!("Saved to {}", file.display()));
        }
        Ok(())
    });
}

/// `me`: it begins again.
fn import(me: Rc<Window>) {
    spawn_local(async move {
        let Some(file) = system().choose("Import Settings", false, None).await else { return };
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let text = "The file also sets the editor, the terminal and your own commands, which are programs that ShellShip starts. Import only a file you trust. The present settings are kept as settings.before-import.ini.";
        if sure(("Import Settings", "warning"), &format!("Replace all settings with those in “{name}”?"), text, btn("import", "Import").danger()).await {
            match settings::import(&file) {
                Err(e) => failed("Import Settings", &e),
                Ok(()) if crate::qt() => me.page.set(0),
                Ok(()) => app().toast("The settings were imported"),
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
        "appearance" => rows.extend(colours()),
        // Below the heading.
        "keys" => drop(rows.splice(1..1, super::keys::store_rows())),
        "columns" if crate::qt() => rows = lists.columns(),
        "toolbar" if crate::qt() => drop(rows.splice(..0, lists::tools())),
        "editing" if crate::qt() => rows.push(lists.commands(List::Editors)),
        "commands" if crate::qt() => rows.push(lists.commands(List::Commands)),
        "columns" => rows.extend(columns()),
        "toolbar" => rows.extend(tools()),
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
        let line = if crate::qt() { 1 } else { all.len() };
        while !all.is_empty() {
            rows.push(Row::new(RowKind::Buttons, "pages", "").buttons(all.drain(..line).collect()));
        }
    }
    if rows.is_empty() {
        rows.push(Row::new(RowKind::Note, "", "").value(format!("Nothing found for “{}”", text.trim())));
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
                && ask(Ask::new(&title, &text, vec![btn("cancel", "Cancel"), btn("use", "Use Here").primary()]).within("Keyboard Shortcut", "question").short()).await.is_none_or(|a| a.button != "use")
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
    crate::look::of(if crate::qt() { p.icons.1 } else { p.icons.0 }).into()
}

impl Sheet for Window {
    fn size(&self) -> &'static str {
        "settings"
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
            side_width: if crate::qt() { 26.0 } else { 28.0 },
            side_find: Some(("Search settings".into(), search.clone())),
            // Qt's version says it only at the side.
            heading: if crate::qt() { String::new() } else if looking { "Search".into() } else { page.title.into() },
            rows: if looking { found(&search) } else { page_rows(page.id, &self.lists) },
            halves: crate::qt() && !looking && page.id == "columns",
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
        if self.lists.press(id, button, at) {
            return app().change(SHEETS);
        }
        let menu = |m: Vec<Item>| crate::menu::open(m, at, 0.0, 0.0);
        let parts: Vec<&str> = id.splitn(3, ':').collect();
        let zone = || Zone::parse(parts.get(1).copied().unwrap_or_default()).unwrap_or(Zone::Start);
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
                change_columns(|c| if what == "hide" { c.set_shown(id, remote, false) } else { c.move_shown(id, remote, step) });
            }
            ("tools", "reset") => change_tools(|l| *l = l.with_usual_items()),
            ("tools", _) => menu(new_tools(zone())),
            ("tool", what) if parts.len() == 3 => {
                let (z, at) = (zone(), parts[2].parse::<usize>().unwrap_or(0));
                match what {
                    "more" => menu(tool_menu(z, at)),
                    _ => change_tools(|l| toolbar::apply_drop(l, Payload::Placed(z, at), None)),
                }
            }
            ("commands", _) => super::command::open(List::parse(parts[1]), None),
            ("command", what) if parts.len() == 3 => {
                let (list, id) = (List::parse(parts[1]), parts[2]);
                match what {
                    "edit" => super::command::open(list, Some(id)),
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
        if lists::moved(row, to) {
            return app().change(SHEETS);
        }
        // "begin:" and the others of the list are its ends.
        let (from, to): (Vec<&str>, Vec<&str>) = (row.splitn(3, ':').collect(), to.trim_start_matches("begin:").splitn(3, ':').collect());
        let [kind, place, id] = from[..] else { return };
        let there = to.get(2).copied();
        match kind {
            "tool" => {
                let (Some(z), Some(into)) = (Zone::parse(place), to.get(1).and_then(|z| Zone::parse(z))) else { return };
                let at = match there.and_then(|n| n.parse::<usize>().ok()) {
                    Some(n) => n + usize::from(behind),
                    None if behind => 0,
                    None => usize::MAX,
                };
                change_tools(|l| toolbar::apply_drop(l, Payload::Placed(z, id.parse().unwrap_or(usize::MAX)), Some((into, at))));
            }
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
