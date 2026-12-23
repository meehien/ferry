//! Settings: pages at the side, a search over all of them, and the options as
//! shellship-model describes them. The colours, the columns, the toolbar and the
//! lists of commands are made here. Every change is active and saved at once.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use shellship_model::commands::{self, List};
use shellship_model::exec::spawn_local;
use shellship_model::options::{self, FrontEnd};
use shellship_model::settings::{self, Change, ColumnLayout, ToolbarLayout, Zone};
use shellship_model::theme;
use shellship_model::toolbar::{self, Payload};
use shellship_model::views;

use crate::app::{SHEETS, app};
use crate::menus::Item;
use crate::sheet::{At, Btn, Row, Sheet, Side, View, btn, sign};
use crate::sheets::ask::{Ask, ask, sure};

struct Window {
    page: Cell<usize>,
    search: RefCell<String>,
    problem: RefCell<String>,
}

/// `page`: the id of the page to begin with ("": the first one).
pub fn open(page: &str) {
    let page = options::PAGES.iter().position(|p| p.id == page).unwrap_or(0);
    super::show(Rc::new(Window { page: Cell::new(page), search: RefCell::default(), problem: RefCell::default() }), "side");
}

fn moves(first: bool, last: bool) -> [Btn; 2] {
    [sign("up", "up", "Move Up").when(!first), sign("down", "down", "Move Down").when(!last)]
}

// ---- colours ---------------------------------------------------------------------------------------

fn colours() -> Vec<Row> {
    let s = settings::get();
    let preset = theme::active_preset(&s);
    let now = theme::colors_of(&s, preset);
    let edits = s.colors.get(preset.id);
    let mut out = Vec::new();
    let mut last = "";
    for (key, label, group) in theme::KEYS {
        if *group != last {
            last = group;
            out.push(Row::heading(&if *key == "accent" { "Colors".into() } else { format!("{group} Colors") }));
        }
        let choices = if *key == "accent" {
            theme::ACCENTS.iter().map(|(n, c)| (c.to_string(), n.to_string())).collect()
        } else {
            theme::PRESETS.iter().map(|p| (theme::preset_color(p, key).hex(), p.name.to_string())).collect()
        };
        let mut r = Row::new("colour", &format!("colour:{key}"), label).value(now[key].hex()).choices(choices);
        r.changed = edits.is_some_and(|e| e.contains_key(*key));
        out.push(r);
    }
    out.push(Row::new("buttons", "colours", "").buttons(vec![btn("reset", "Reset All Colors").when(edits.is_some())]));
    out
}

/// None: the theme's own.
fn set_colour(key: &str, value: Option<&str>) -> Result<(), String> {
    let new = value.map(|v| theme::Rgb::parse(v.trim()).ok_or("Enter a color like #1e90ff")).transpose()?;
    settings::update(Change::Theme, |s| {
        let p = theme::active_preset(s);
        let edits = s.colors.entry(p.id.to_string()).or_default();
        match new.filter(|c| c.hex() != theme::preset_color(p, key).hex()) {
            Some(c) => drop(edits.insert(key.to_string(), c.hex())),
            None => drop(edits.remove(key)),
        }
        if edits.is_empty() {
            s.colors.remove(p.id);
        }
    });
    Ok(())
}

// ---- columns -----------------------------------------------------------------------------------------

fn columns() -> Vec<Row> {
    let c = settings::peek(|s| s.view.columns.clone());
    let mut out = Vec::new();
    for (remote, title) in [(false, "In Local Folders"), (true, "On Servers")] {
        out.push(Row::heading(title));
        let place = if remote { "server" } else { "local" };
        let shown: Vec<String> = c.full_order().into_iter().filter(|id| id != "name" && c.shows(id, remote)).collect();
        for (i, id) in shown.iter().enumerate() {
            let label = ColumnLayout::ALL.iter().find(|(k, _)| k == id).map_or(id.as_str(), |(_, t)| t);
            let mut b = moves(i == 0, i + 1 == shown.len()).to_vec();
            b.push(sign("hide", "close", "Hide"));
            out.push(Row::new("item", &format!("column:{place}:{id}"), label).buttons(b));
        }
        out.push(Row::new("buttons", &format!("columns:{place}"), "").buttons(vec![btn("add", "Add Column…").when(shown.len() + 1 < ColumnLayout::of(remote).count())]));
    }
    out.push(Row::new("buttons", "columns", "").buttons(vec![btn("reset", "Reset Columns").when(c != ColumnLayout::default())]));
    out
}

fn change_columns(f: impl FnOnce(&mut ColumnLayout)) {
    views::update(None, |v| f(&mut v.columns));
}

// ---- the toolbar ---------------------------------------------------------------------------------------

const ZONES: [(Zone, &str); 3] = [(Zone::Start, "Items at the Left"), (Zone::Center, "Items in the Middle"), (Zone::End, "Items at the Right")];

fn tools() -> Vec<Row> {
    let l = settings::peek(|s| s.toolbar.clone());
    let all = crate::bars::pieces();
    let mut out = Vec::new();
    for (zone, title) in ZONES {
        out.push(Row::heading(title));
        let ids = l.zone(zone);
        for (i, p) in ids.iter().enumerate().filter_map(|(i, id)| Some((i, all.iter().find(|p| p.id == *id)?))) {
            let mut b = moves(i == 0, i + 1 == ids.len()).to_vec();
            b.push(sign("more", "more", "More"));
            b.push(sign("hide", "close", "Remove from Toolbar"));
            let mut r = Row::new("item", &format!("tool:{}:{i}", zone.id()), &p.label).buttons(b);
            r.icon = p.icon;
            out.push(r);
        }
        out.push(Row::new("buttons", &format!("tools:{}", zone.id()), "").buttons(vec![btn("add", "Add Item…")]));
    }
    out.push(Row::new("buttons", "tools", "").buttons(vec![btn("reset", "Restore Default Items")]));
    out
}

fn change_tools(f: impl FnOnce(&mut ToolbarLayout)) {
    settings::update(Change::Toolbar, |s| f(&mut s.toolbar));
}

/// To put something on the toolbar that is not there.
fn new_tools(zone: Zone) -> Vec<Item> {
    let l = settings::peek(|s| s.toolbar.clone());
    let there = crate::bars::pieces().into_iter().filter(|p| toolbar::repeatable(&p.id) || !l.contains(&p.id));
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
    let mut m = Vec::new();
    if crate::bars::pieces().iter().any(|p| p.id == id && p.has_text) {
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
    let mut out = vec![Row::heading(title)];
    for (i, e) in all.iter().enumerate() {
        let mut b = vec![sign("edit", "edit", "Edit…")];
        b.extend(moves(i == 0, i + 1 == all.len()));
        b.push(sign("remove", "trash", "Delete"));
        let mut r = Row::new("item", &format!("command:{name}:{}", e.id), &e.title).value(crate::menus::keys(&e.shortcut)).buttons(b);
        r.detail.clone_from(&e.line);
        out.push(r);
    }
    out.push(Row::new("buttons", &format!("commands:{name}"), "").buttons(vec![btn("add", add)]));
    out
}

// ---- all settings ------------------------------------------------------------------------------------------

fn export() {
    crate::files::save_to("Export Settings", "shellship-settings.ini", |file| {
        settings::export(file)?;
        app().toast(&format!("Saved to {}", file.display()));
        Ok(())
    });
}

fn import() {
    spawn_local(async move {
        let Some(file) = crate::files::choose("Import Settings", false).await else { return };
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let text = "The file also sets the editor, the terminal and your own commands, which are programs that ShellShip starts. Import only a file you trust. The present settings are kept as settings.before-import.ini.";
        if sure(&format!("Replace all settings with those in “{name}”?"), text, btn("import", "Import").danger()).await {
            app().toast(&settings::import(&file).err().unwrap_or_else(|| "The settings were imported".into()));
            app().change(SHEETS);
        }
    });
}

// ---- the window ---------------------------------------------------------------------------------------------

fn page_rows(id: &str) -> Vec<Row> {
    let mut rows = Row::options(&options::rows(id, FrontEnd::Desktop));
    match id {
        "general" => {
            rows.push(Row::heading("All Settings"));
            rows.push(Row::new("buttons", "all", "").buttons(vec![btn("export", "Export…"), btn("import", "Import…")]).help("With favorites and connections, without passwords and keys"));
        }
        "appearance" => rows.extend(colours()),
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
    for r in options::search(text, FrontEnd::Desktop) {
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
        rows.push(Row::new("buttons", "pages", "").buttons(pages.iter().map(|p| btn(p.id, p.title).icon(crate::icons::of(p.icons.0))).collect()));
    }
    if rows.is_empty() {
        rows.push(Row::new("note", "", "").value(format!("Nothing found for “{}”", text.trim())));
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
                && ask(Ask::new(&title, &text, vec![btn("cancel", "Cancel"), btn("use", "Use Here").primary()])).await.is_none_or(|a| a.button != "use")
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

impl Sheet for Window {
    fn size(&self) -> &'static str {
        "settings"
    }

    fn view(&self) -> View {
        let search = self.search.borrow().clone();
        let page = &options::PAGES[self.page.get()];
        let looking = !search.trim().is_empty();
        let side = options::PAGES.iter().enumerate().map(|(i, p)| Side { title: p.title.into(), icon: crate::icons::of(p.icons.0).into(), on: i == self.page.get() && !looking, ..Side::default() });
        View {
            resets: true,
            title: "Settings".into(),
            side: Some(side.collect()),
            side_width: 28.0,
            side_find: Some(("Search settings".into(), search.clone())),
            heading: if looking { "Search".into() } else { page.title.into() },
            rows: if looking { found(&search) } else { page_rows(page.id) },
            bad: true,
            status: self.problem.borrow().clone(),
            right: vec![btn("close", "Close")],
            ..View::default()
        }
    }

    fn set(self: Rc<Self>, id: &str, value: &str) {
        if let Some(key) = id.strip_prefix("colour:") {
            return self.tell(set_colour(key, Some(value)));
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
            Some(key) => self.tell(set_colour(key, None)),
            None if options::row_of(id).is_some_and(|r| r.kind == options::Shape::Keys) => self.with_keys(id.into(), None),
            None => self.tell(options::reset(id)),
        }
    }

    fn press(self: Rc<Self>, id: &str, button: &str, at: At) {
        let menu = |m: Vec<Item>| app().menus.open(m, at, 0.0, 0.0);
        let parts: Vec<&str> = id.splitn(3, ':').collect();
        let zone = || Zone::parse(parts.get(1).copied().unwrap_or_default()).unwrap_or(Zone::Start);
        let step = if button == "up" { -1 } else { 1 };
        match (parts[0], button) {
            ("all", "export") => export(),
            ("all", _) => import(),
            ("pages", page) => {
                self.search.borrow_mut().clear();
                self.page.set(options::PAGES.iter().position(|p| p.id == page).unwrap_or(0));
            }
            ("colours", _) => settings::update(Change::Theme, |s| {
                let id = theme::active_preset(s).id;
                s.colors.remove(id);
            }),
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
            ("tools", "reset") => change_tools(|l| {
                let new = ToolbarLayout::default();
                (l.start, l.center, l.end, l.labels) = (new.start, new.center, new.end, new.labels);
            }),
            ("tools", _) => menu(new_tools(zone())),
            ("tool", what) if parts.len() == 3 => {
                let (z, at) = (zone(), parts[2].parse::<usize>().unwrap_or(0));
                match what {
                    "more" => menu(tool_menu(z, at)),
                    "hide" => change_tools(|l| toolbar::apply_drop(l, Payload::Placed(z, at), None)),
                    _ => change_tools(|l| {
                        let to = at.saturating_add_signed(step);
                        if to < l.zone(z).len() {
                            l.zone_mut(z).swap(at, to);
                        }
                    }),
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
                super::press(options::row_of(id), button, move |v| me.set(&own, v));
            }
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
