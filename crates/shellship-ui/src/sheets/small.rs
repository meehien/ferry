//! The windows that need little: Quick Open, the preview, the options of a
//! folder's view, workspaces, shortcuts, a favorite, errors and others.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use shellship_model::copying;
use shellship_model::exec::spawn_local;
use shellship_model::fmt;
use shellship_model::jobs;
use shellship_model::preview as reader;
use shellship_model::quickopen::{self, Cand, Target};
use shellship_model::serverinfo;
use shellship_model::settings::{self, Change, Workspace};
use shellship_model::vfs::{FileEntry, Location, Server};
use shellship_model::views;

use crate::app::{PANES, SHEETS, SIDE, app};
use crate::draw::Form;
use crate::{Front, desktop, for_gtk, front, qt};
use crate::menu::Item;
use crate::system::system;
use crate::sheet::{At, Btn, Line, Row, RowKind, Sheet, View, btn, col, sign};
use crate::sheets::ask::{Ask, Field, ask, sure};

fn redraw() {
    app().change(SHEETS);
}

fn close(s: &Rc<impl Sheet + 'static>) {
    app().sheets.close_this(s);
}

// ---- Quick Open ------------------------------------------------------------------------------------

struct QuickOpen {
    all: Vec<Cand>,
    found: RefCell<Vec<Cand>>,
    text: RefCell<String>,
    current: Cell<usize>,
}

pub fn quick_open(text: &str) {
    let a = app();
    // The active pane comes first.
    let gtk = front() == Front::Gtk;
    let there = |t: &crate::list::Tab| match gtk {
        // What its lists show, in their order.
        true => (0..t.count()).filter_map(|n| t.entry(n)).filter(|e| !e.is_parent_row()).collect(),
        false => t.browser.entries().to_vec(),
    };
    let panes: Vec<_> = [a.tab(), a.other().tab()].iter().map(|t| (t.loc(), there(t))).collect();
    let all = quickopen::candidates(&panes, |e| crate::list::icon_of(e, None));
    let q = Rc::new(QuickOpen { all, found: RefCell::default(), text: RefCell::default(), current: Cell::new(0) });
    q.fill(text);
    let o = super::show(q, "find");
    o.select([0]);
}

impl QuickOpen {
    fn fill(&self, text: &str) {
        self.text.replace(text.into());
        self.found.replace(quickopen::rank(text, &self.all, 60).into_iter().cloned().collect());
        self.current.set(0);
    }
}

impl Sheet for QuickOpen {
    fn size(&self) -> &'static str {
        "quick-open"
    }
    fn view(&self) -> View {
        let count = self.found.borrow().len();
        View {
            title: "Quick Open".into(),
            // Qt marks a hint for a field with dots.
            find: Some((if qt() { "Folder, file, favorite or server…" } else { "Folder, file, favorite or server" }.into(), self.text.borrow().clone())),
            columns: vec![col("", 1.0)],
            count,
            tall: true,
            // Qt's is only the field and the list.
            right: if qt() { Vec::new() } else { vec![btn("close", "Close"), btn("open", "Open").primary().when(count > 0)] },
            ..View::default()
        }
    }
    fn line(&self, n: usize) -> Line {
        let all = self.found.borrow();
        all.get(n).map(|c| Line { cells: vec![c.title.clone()], detail: c.detail.clone(), icon: crate::look::of(&c.icon).into(), ..Line::blank() }).unwrap_or_else(Line::blank)
    }
    fn find(self: Rc<Self>, text: &str) {
        self.fill(text);
        if let Some(o) = app().sheets.of(&self) {
            o.select([0]);
        }
    }
    fn selected(self: Rc<Self>, lines: &[usize]) {
        self.current.set(lines.first().copied().unwrap_or(0));
    }
    fn open(self: Rc<Self>, n: usize) {
        let Some(c) = self.found.borrow().get(n).cloned() else { return };
        close(&self);
        let t = app().tab();
        match c.target {
            Target::Pair(id) => app().go_to(&id, false),
            Target::Folder(l) => t.browser.navigate(l),
            Target::File(dir, name) => t.browser.navigate_selecting(dir, &name),
        }
    }
    fn button(self: Rc<Self>, id: &str, _at: At) {
        if id == "open" { self.clone().open(self.current.get()) } else { close(&self) }
    }
}

// ---- Select by Pattern -----------------------------------------------------------------------------

struct QuickSelect {
    pattern: RefCell<String>,
    how: RefCell<String>,
}

const HOW: [(&str, &str); 3] = [("only", "Select only these"), ("add", "Add to selection"), ("remove", "Remove from selection")];
const HOW_QT: [(&str, &str); 3] = [HOW[0], ("add", "Add to the selection"), ("remove", "Remove from the selection")];

pub fn quick_select() {
    super::show(Rc::new(QuickSelect { pattern: RefCell::default(), how: RefCell::new("only".into()) }), "pattern");
}

impl QuickSelect {
    fn matching(&self) -> Vec<String> {
        let p = self.pattern.borrow();
        if p.trim().is_empty() { Vec::new() } else { app().tab().all_names().into_iter().filter(|n| quickopen::matches(&p, n)).collect() }
    }
}

impl Sheet for QuickSelect {
    fn size(&self) -> &'static str {
        "answer"
    }
    fn view(&self) -> View {
        let p = self.pattern.borrow().clone();
        let n = self.matching().len();
        let how = self.how.borrow().clone();
        // A form as the others have it, with their words.
        if qt() {
            return View {
                title: "Select by Pattern".into(),
                form: Some(Form::Fields),
                rows: vec![
                    Row::new(RowKind::Text, "pattern", "Pattern").hint("e.g. *.php *.js, README*").value(p.as_str()),
                    Row::new(RowKind::Choice, "how", "Selection").choices(HOW_QT.map(|(v, l)| (v.into(), l.into())).to_vec()).value(how),
                ],
                status: if p.is_empty() { String::new() } else { format!("{n} item{}", if n == 1 { " matches" } else { "s match" }) },
                right: vec![btn("close", "Cancel"), btn("select", "Select").primary()],
                ..View::default()
            };
        }
        // GTK: the question says enough.
        let name = |t: &'static str| for_gtk("", t);
        View {
            title: "Select by Pattern".into(),
            rows: vec![
                Row::new(RowKind::Line, "pattern", name("Pattern")).hint("*.php *.js, README*").value(p.as_str()),
                Row::new(RowKind::Choice, "how", name("What happens")).choices(HOW.map(|(v, l)| (v.into(), l.into())).to_vec()).value(how),
            ],
            // GTK: it keeps its line, so that nothing moves.
            status: if front() == Front::Gtk && p.trim().is_empty() { " ".into() } else { format!("{n} match{}", if n == 1 { "" } else { "es" }) },
            right: vec![btn("close", "Cancel"), btn("select", "Select").primary().when(!p.trim().is_empty())],
            ..View::default()
        }
    }
    fn set(self: Rc<Self>, id: &str, value: &str) {
        if id == "how" { &self.how } else { &self.pattern }.replace(value.into());
        redraw();
    }
    fn typed(self: Rc<Self>, id: &str, value: &str) {
        self.set(id, value);
    }
    fn button(self: Rc<Self>, id: &str, _at: At) {
        if id == "select" {
            let (t, found) = (app().tab(), self.matching());
            let now = || t.chosen().into_iter().map(|e| e.name);
            let n = found.len();
            let names: Vec<String> = match self.how.borrow().as_str() {
                "add" => now().chain(found).collect(),
                "remove" => now().filter(|x| !found.contains(x)).collect(),
                _ => found,
            };
            t.set_chosen(names);
            app().toast(&format!("{n} item{} matched “{}”", if n == 1 { "" } else { "s" }, self.pattern.borrow()));
        }
        close(&self);
    }
}

// ---- the options of a folder's view ----------------------------------------------------------------

struct ViewOptions(RefCell<views::Form>);

pub fn view_options() {
    super::show(Rc::new(ViewOptions(RefCell::new(app().tab().form()))), "");
}

impl Sheet for ViewOptions {
    fn size(&self) -> &'static str {
        "view"
    }
    fn view(&self) -> View {
        let f = self.0.borrow();
        let mut left: Vec<Btn> = f.back().map(|t| btn("back", &t).pictured("edit-undo")).into_iter().collect();
        let mut right = vec![btn("close", "Close")];
        // Qt's stands where nothing is that closes the window.
        if qt() { &mut left } else { &mut right }.insert(0, btn("all", "Apply to All Folders…").pictured("edit-select-all"));
        // GTK and Qt: each row can go back to its default.
        View { title: "View Options".into(), rows: Row::options(&f.rows()), resets: !desktop(), left, right, ..View::default() }
    }
    fn set(self: Rc<Self>, id: &str, value: &str) {
        self.0.borrow_mut().set(id, value);
        redraw();
    }
    fn press(self: Rc<Self>, id: &str, button: &str, at: At) {
        let (row, me, id) = (self.0.borrow().row_of(id), self.clone(), id.to_string());
        super::press(row, button, at, move |v| me.clone().set(&id, v));
    }
    fn button(self: Rc<Self>, id: &str, _at: At) {
        match id {
            "back" => {
                self.0.borrow().go_back();
                redraw();
            }
            "all" => spawn_local(async move {
                let (title, text) = self.0.borrow().question();
                if sure(("View Options", "question"), &title, &text, btn("apply", "Apply to All").danger()).await {
                    self.0.borrow().apply_to_all();
                    redraw();
                }
            }),
            _ => close(&self),
        }
    }
}

// ---- workspaces ------------------------------------------------------------------------------------

struct Workspaces(Cell<Option<usize>>, RefCell<String>);

pub fn workspaces() {
    let o = super::show(Rc::new(Workspaces(Cell::default(), RefCell::default())), "name");
    o.select([0]);
}

fn all_workspaces() -> Vec<Workspace> {
    settings::peek(|s| s.workspaces.clone())
}

/// The present tabs, in the place of one with the same name.
fn save_workspace(name: &str) {
    let a = app();
    let w = Workspace { name: name.into(), panes: a.panes().iter().map(|p| p.stored()).collect(), active: a.active() as u32 };
    settings::update(Change::Session, |s| {
        s.workspaces.retain(|w| w.name != name);
        s.workspaces.push(w);
    });
    redraw();
}

impl Sheet for Workspaces {
    fn size(&self) -> &'static str {
        "workspaces"
    }
    fn view(&self) -> View {
        let count = all_workspaces().len();
        // GTK has rows with their buttons, as settings, and a field for the new one.
        if front() == Front::Gtk {
            let mut rows = vec![Row::heading("Workspaces")];
            rows.extend((0..count).map(|n| {
                let l = self.line(n);
                let mut r = Row::new(RowKind::Item, &n.to_string(), &l.cells[0]).buttons(vec![sign("delete", "trash", "Delete"), sign("open", "forward", "")]);
                r.detail = l.detail;
                r
            }));
            if count == 0 {
                rows.push(Row::new(RowKind::Item, "none", "No workspaces yet"));
            }
            rows.extend([Row::heading("Save the Current Tabs"), Row::new(RowKind::Text, "name", "Name").value(self.1.borrow().as_str()).buttons(vec![btn("save", "Save")])]);
            return View { title: "Workspaces".into(), rows, ..View::default() };
        }
        let one = self.0.get().is_some_and(|n| n < count);
        View {
            title: "Workspaces".into(),
            columns: vec![col("", 1.0)],
            count,
            tall: true,
            empty: "No workspaces yet".into(),
            // Qt says it in the list alone, and the names of its buttons are short.
            status: if count == 0 && !qt() { "No workspaces yet".into() } else { String::new() },
            left: vec![btn("save", "Save Current Tabs…").pictured("document-save"), btn("delete", if qt() { "Delete" } else { "Delete…" }).when(one).pictured("edit-delete")],
            right: vec![btn("close", "Close"), btn("open", "Open").primary().when(one).pictured("document-open")],
            ..View::default()
        }
    }
    fn line(&self, n: usize) -> Line {
        let Some(w) = all_workspaces().into_iter().nth(n) else { return Line::blank() };
        if qt() {
            // Its lines have one height.
            return Line { cells: vec![w.name], icon: "project-development".into(), ..Line::blank() };
        }
        let tabs = w.panes.iter().flat_map(|(t, _)| t);
        let count = tabs.clone().count();
        let some: Vec<String> = tabs.filter_map(|t| shellship_model::tablook::location(t)).map(|l| l.display()).take(4).collect();
        // GTK does not count one tab in another way.
        Line { cells: vec![w.name], detail: format!("{count} tab{}: {}", if count == 1 && front() != Front::Gtk { "" } else { "s" }, some.join(", ")), icon: "view-columns".into(), ..Line::blank() }
    }
    fn selected(self: Rc<Self>, lines: &[usize]) {
        self.0.set(lines.first().copied());
    }
    fn open(self: Rc<Self>, n: usize) {
        let Some(w) = all_workspaces().into_iter().nth(n) else { return };
        close(&self);
        let a = app();
        for (pane, (tabs, selected)) in a.panes().iter().zip(&w.panes) {
            pane.restore(tabs, *selected as usize);
        }
        a.activate(w.active.min(1) as usize);
        a.change(PANES | SIDE);
        a.toast(&format!("Opened workspace “{}”", w.name));
    }
    fn set(self: Rc<Self>, _id: &str, value: &str) {
        self.1.replace(value.into());
    }
    fn press(self: Rc<Self>, id: &str, button: &str, at: At) {
        if button == "save" {
            let name = self.1.take();
            if !name.trim().is_empty() {
                save_workspace(name.trim());
            }
            return redraw();
        }
        self.0.set(id.parse().ok());
        self.button(button, at);
    }
    fn button(self: Rc<Self>, id: &str, _at: At) {
        match (id, self.0.get()) {
            ("open", Some(n)) => self.open(n),
            ("save", _) => spawn_local(async move {
                // Qt's windows have a name, and its fields one of their own.
                let (title, text) = if qt() { ("Save Workspace", "Name:") } else { ("Save Current Tabs", "") };
                let mut q = Ask::new(title, text, vec![btn("cancel", "Cancel"), btn("save", "Save").primary()]);
                q.field = Some(Field { check: Some(Box::new(|t| (None, !t.trim().is_empty()))), ..Field::default() });
                let Some(answer) = ask(q).await.filter(|a| a.button == "save") else { return };
                save_workspace(answer.text.trim());
            }),
            ("delete", Some(n)) => spawn_local(async move {
                let Some(name) = all_workspaces().into_iter().nth(n).map(|w| w.name) else { return };
                let question = format!("Delete the workspace “{name}”?");
                // Qt asks in a window with a name.
                let sure = if qt() { !settings::peek(|s| s.confirm_remove) || sure(("Delete Workspace", "question"), &question, "", btn("delete", "Delete").danger().or_yes()).await } else { super::connection::may_remove(&name, "").await };
                if sure {
                    settings::update(Change::Session, |s| s.workspaces.retain(|w| w.name != name));
                    redraw();
                }
            }),
            _ => close(&self),
        }
    }
}

// ---- lists to read -----------------------------------------------------------------------------------

/// A table with sections that nothing can be done with, but reading and copying.
struct Facts {
    title: String,
    size: &'static str,
    lines: RefCell<Vec<Line>>,
    busy: Cell<bool>,
    text: RefCell<String>,
    problem: RefCell<String>,
    /// A further button and what it does, after closing.
    button: Option<(&'static str, fn())>,
}

fn facts(title: String, size: &'static str) -> Facts {
    Facts { title, size, lines: RefCell::default(), busy: Cell::new(false), text: RefCell::default(), problem: RefCell::default(), button: None }
}

fn section(title: &str) -> Line {
    Line { cells: vec![title.into(), String::new()], header: true, ..Line::blank() }
}

impl Facts {
    fn fields(&self, kind: RowKind) -> Vec<Row> {
        let row = |l: &Line| if l.header { Row::heading(&l.cells[0]) } else { Row::new(kind, "", &l.cells[0]).value(l.cells[1].as_str()) };
        self.lines.borrow().iter().map(row).collect()
    }

    fn view_qt(&self, copy: bool) -> View {
        let close = btn("close", "Close");
        if let Some((label, _)) = self.button {
            return View {
                title: self.title.clone(),
                columns: vec![col("Action", 1.0), col("Keys", 1.0)],
                count: self.lines.borrow().len(),
                left: vec![btn("more", label).pictured("configure")],
                right: vec![close],
                ..View::default()
            };
        }
        View {
            title: self.title.clone(),
            form: Some(Form::Fields),
            rows: self.fields(RowKind::Value),
            empty: if self.busy.get() { "Asking the server…".into() } else { self.problem.borrow().clone() },
            left: vec![btn("copy", "Copy All").pictured("edit-copy").when(copy)],
            right: vec![close],
            ..View::default()
        }
    }
}

impl Sheet for Facts {
    fn size(&self) -> &'static str {
        self.size
    }
    fn view(&self) -> View {
        let copy = !self.text.borrow().is_empty();
        // The shortcuts are a table with names above it, a server's facts are fields.
        if qt() {
            return self.view_qt(copy);
        }
        // GTK: groups of rows, and a page that says what went wrong.
        let rows = front() == Front::Gtk;
        let kind = if self.size == "shortcuts" { RowKind::Item } else { RowKind::Value };
        let problem = self.problem.borrow().clone();
        let failed = rows && !problem.is_empty();
        View {
            title: self.title.clone(),
            rows: if rows { self.fields(kind) } else { Vec::new() },
            columns: if rows { Vec::new() } else { vec![col("", 1.0), col("", if self.size == "shortcuts" { 0.6 } else { 2.0 })] },
            count: if rows { 0 } else { self.lines.borrow().len() },
            busy: self.busy.get(),
            heading: if failed { "Can’t Connect".into() } else { String::new() },
            icon: if failed { "network-offline-symbolic" } else { "" }.into(),
            text: failed.then(|| problem.clone()),
            status: if failed || problem.is_empty() { String::new() } else { format!("Can’t connect: {problem}") },
            bad: true,
            left: (copy || rows && self.size == "server").then(|| sign("copy", "copy", "Copy All").when(copy)).into_iter().chain(self.button.map(|(label, _)| btn("more", label))).collect(),
            right: vec![btn("close", "Close").primary()],
            ..View::default()
        }
    }
    fn line(&self, n: usize) -> Line {
        self.lines.borrow().get(n).cloned().unwrap_or_else(Line::blank)
    }
    fn menu(self: Rc<Self>, lines: &[usize]) -> Vec<Item> {
        let Some(text) = lines.first().and_then(|n| self.line(*n).cells.get(1).cloned()) else { return Vec::new() };
        vec![Item::new("Copy", move || crate::files::copy_text(&text))]
    }
    fn button(self: Rc<Self>, id: &str, _at: At) {
        match (id, self.button) {
            ("copy", _) => {
                crate::files::copy_text(&self.text.borrow());
                app().toast("Copied");
            }
            ("more", Some((_, f))) => {
                close(&self);
                f();
            }
            _ => close(&self),
        }
    }
}

pub fn server(server: &Server) {
    let f = Rc::new(facts(format!("Information about {}", shellship_model::sites::title(server)), "server"));
    f.busy.set(true);
    super::show(f.clone(), "");
    let server = server.clone();
    spawn_local(async move {
        match serverinfo::gather(&server).await {
            Ok(rows) => {
                let mut last = "";
                for r in &rows {
                    if r.section != last {
                        last = r.section;
                        f.lines.borrow_mut().push(section(last));
                    }
                    f.lines.borrow_mut().push(Line { cells: vec![r.title.into(), r.value.clone()], tip: r.value.clone(), ..Line::blank() });
                }
                f.text.replace(serverinfo::as_text(&rows));
            }
            Err(e) => {
                f.problem.replace(e);
            }
        }
        f.busy.set(false);
        redraw();
    });
}

pub fn shortcuts() {
    let mut f = facts("Keyboard Shortcuts".into(), "shortcuts");
    f.button = Some(("Change…", || super::settings::open("shortcuts")));
    for (title, all) in shellship_model::actions::shortcuts() {
        f.lines.borrow_mut().push(section(title));
        f.lines.borrow_mut().extend(all.into_iter().map(|(label, keys)| Line { cells: vec![label, crate::menu::keys(&keys)], ..Line::blank() }));
    }
    super::show(Rc::new(f), "");
}

// ---- texts and pictures --------------------------------------------------------------------------------

#[derive(Clone, Default)]
struct Text {
    title: String,
    heading: String,
    text: Option<String>,
    mono: bool,
    icon: String,
    picture: Option<PathBuf>,
    empty: String,
    status: String,
    left: Vec<Btn>,
    right: Vec<Btn>,
}

struct Page {
    size: &'static str,
    now: RefCell<Text>,
}

impl Page {
    fn show(size: &'static str, text: Text) -> Rc<Page> {
        let p = Rc::new(Page { size, now: RefCell::new(text) });
        super::show(p.clone(), "");
        p
    }
}

impl Sheet for Page {
    fn size(&self) -> &'static str {
        self.size
    }
    fn view(&self) -> View {
        let Text { title, heading, text, mono, icon, picture, empty, status, left, right } = self.now.borrow().clone();
        View { title, heading, text, mono, icon, picture, empty, status, left, right, ..View::default() }
    }
    fn button(self: Rc<Self>, id: &str, _at: At) {
        match (id, &self.now.borrow().text) {
            ("copy", Some(t)) => crate::files::copy_text(t),
            _ => close(&self),
        }
    }
    /// Space closes the preview again, as in Finder.
    fn key(self: Rc<Self>, keys: &str) -> bool {
        let mine = keys == "Space" && self.size == "preview";
        if mine {
            close(&self);
        }
        mine
    }
}

pub fn errors(all: &[String]) {
    let title = if all.len() == 1 { "1 Error".into() } else { format!("{} Errors", all.len()) };
    // Qt shows it as a text that can be selected.
    let left = if qt() { Vec::new() } else { vec![sign("copy", "copy", "Copy All")] };
    Page::show("errors", Text { title, text: Some(all.join("\n")), mono: !qt(), left, right: vec![btn("close", "Close").primary()], ..Text::default() });
}

/// What there is to see of a file.
fn read(name: &str, file: &Path, t: &mut Text) -> bool {
    if reader::is_image(name) {
        t.picture = Some(file.to_path_buf()).filter(|f| app().screen().can_draw(f));
    }
    if t.picture.is_none()
        && let Some((mut text, cut)) = reader::text_of(file)
    {
        if cut {
            text.push_str("\n… (showing the first 512 KB)");
        }
        (t.text, t.mono) = (Some(text), true);
    }
    t.picture.is_some() || t.text.is_some()
}

/// Qt's window is there at once, with the name above the content, and no button: Space and Escape close it.
fn preview_at_once(dir: &Location, e: FileEntry) {
    let size = fmt::human_size(e.size);
    let first = Text { title: e.name.clone(), heading: e.name.clone(), status: format!("{} · {size}", dir.display()), empty: "Loading…".into(), ..Text::default() };
    let p = Page::show("preview", first);
    let from = dir.join(&e.name);
    spawn_local(async move {
        let found = reader::fetch(&from, e.size).await;
        {
            let mut t = p.now.borrow_mut();
            t.empty.clear();
            match found {
                Err(why) => t.empty = why,
                Ok(f) if read(&e.name, &f, &mut t) => {}
                Ok(_) => (t.icon, t.empty) = (crate::list::icon_of(&e, None), format!("{}\n{size} · no preview for this kind of file", e.name)),
            }
        }
        redraw();
    });
}

pub fn preview() {
    let t = app().tab();
    let Some(e) = t.chosen().into_iter().find(|e| !e.is_dir) else { return app().toast("Select a file to preview") };
    let dir = t.loc();
    if qt() {
        // Its window opens at once and fills later; the others wait for the file.
        return preview_at_once(&dir, e);
    }
    spawn_local(async move {
        let file = match reader::fetch(&dir.join(&e.name), e.size).await {
            Ok(f) => f,
            Err(why) => return app().toast(&format!("Can't preview: {why}")),
        };
        let mut t = Text { title: e.name.clone(), status: format!("{} · {}", dir.display(), fmt::human_size(e.size)), right: vec![btn("close", "Close").primary()], ..Text::default() };
        let mut size = if read(&e.name, &file, &mut t) { "preview" } else { "answer" };
        // GTK shows it as a page of its preview.
        if size == "answer" && front() == Front::Gtk {
            (t.icon, t.heading, t.text) = (crate::list::icon_of(&e, None), e.name.clone(), Some(format!("{} · no preview for this kind of file", fmt::human_size(e.size))));
            size = "preview";
        } else if size == "answer" {
            (t.icon, t.text) = (crate::list::icon_of(&e, None), Some("There is no preview for this kind of file.".into()));
        }
        Page::show(size, t);
    });
}

struct About;

impl Sheet for About {
    fn size(&self) -> &'static str {
        "answer"
    }
    fn view(&self) -> View {
        use shellship_model::about;
        if qt() {
            // Its parts are laid out as KDE has them, with links.
            let text = format!("{}\n\n{}\n{}\n\n{}", about::WHAT, about::COPYRIGHT, about::home(), about::LICENSE);
            // A button whose words stand in the text is a link there.
            let home = Btn { tip: about::HOME.into(), ..btn("home", about::home()) };
            return View { title: format!("About {}", about::NAME), heading: format!("{} {}", about::NAME, about::VERSION), text: Some(text), icon: "shellship".into(), left: vec![home], right: vec![btn("close", "OK").primary()], ..View::default() };
        }
        let text = format!("Version {}\n{}\n\n{}\n{}\n{}", about::VERSION, about::WHAT, about::COPYRIGHT, about::home(), about::LICENSE);
        View { title: about::NAME.into(), text: Some(text), icon: "shellship".into(), left: vec![btn("home", "GitHub")], right: vec![btn("close", "Close").primary()], ..View::default() }
    }
    fn button(self: Rc<Self>, id: &str, _at: At) {
        if id == "home"
            && let Err(e) = system().open(Path::new(shellship_model::about::HOME))
        {
            return app().toast(&format!("Can't open the page: {e}"));
        }
        close(&self);
    }
}

pub fn about() {
    super::show(Rc::new(About), "");
}

// ---- options for one copy -----------------------------------------------------------------------------

struct Copying {
    form: RefCell<copying::Form>,
    go: Box<dyn Fn(&copying::Form)>,
}

pub fn copying(form: copying::Form, go: impl Fn(&copying::Form) + 'static) {
    super::show(Rc::new(Copying { form: RefCell::new(form), go: Box::new(go) }), "");
}

impl Sheet for Copying {
    fn size(&self) -> &'static str {
        "form"
    }
    fn view(&self) -> View {
        let f = self.form.borrow();
        // GTK: each form can go back to a default.
        View { title: f.title().into(), rows: Row::options(&f.rows()), resets: front() == Front::Gtk, right: vec![btn("close", "Cancel"), btn("copy", "Copy").primary()], ..View::default() }
    }
    fn set(self: Rc<Self>, id: &str, value: &str) {
        self.form.borrow_mut().set(id, value);
        redraw();
    }
    fn typed(self: Rc<Self>, id: &str, value: &str) {
        self.set(id, value);
    }
    fn press(self: Rc<Self>, id: &str, button: &str, at: At) {
        let (row, me, id) = (self.form.borrow().row_of(id), self.clone(), id.to_string());
        super::press(row, button, at, move |v| me.clone().set(&id, v));
    }
    fn button(self: Rc<Self>, id: &str, _at: At) {
        close(&self);
        if id == "copy" {
            (self.go)(&self.form.borrow());
        }
    }
}

// ---- the end --------------------------------------------------------------------------------------------

/// End the program, after a question while transfers run.
pub fn quit() {
    let question = jobs::quit_question().filter(|_| settings::peek(|s| s.confirm_quit));
    spawn_local(async move {
        if let Some((title, text)) = question
            // GTK: Quit has no colour, as it does what was asked for.
            && !ask(Ask::new(&title, &text, vec![btn("cancel", "Keep Running"), for_gtk(btn("quit", "Quit"), btn("quit", "Quit").primary())]).within(shellship_model::about::NAME, "question").calm()).await.is_some_and(|a| a.button == "quit")
        {
            return;
        }
        app().quit();
        app().screen().quit();
    });
}
