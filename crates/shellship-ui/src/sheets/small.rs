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
    let panes: Vec<_> = [a.tab(), a.other().tab()].iter().map(|t| (t.loc(), t.browser.entries().to_vec())).collect();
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
            find: Some((if crate::qt() { "Folder, file, favorite or server…" } else { "Folder, file, favorite or server" }.into(), self.text.borrow().clone())),
            columns: vec![col("", 1.0)],
            count,
            tall: true,
            // Qt's is only the field and the list.
            right: if crate::qt() { Vec::new() } else { vec![btn("close", "Close"), btn("open", "Open").primary().when(count > 0)] },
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
        if crate::qt() {
            let row = |kind, id, title: &str| Row::new(kind, id, title);
            return View {
                title: "Select by Pattern".into(),
                form: Some(Form::Fields),
                rows: vec![
                    row(RowKind::Text, "pattern", "Pattern").hint("e.g. *.php *.js, README*").value(p.as_str()),
                    row(RowKind::Choice, "how", "Selection").choices(HOW_QT.map(|(v, l)| (v.into(), l.into())).to_vec()).value(how),
                ],
                status: if p.is_empty() { String::new() } else { format!("{n} item{}", if n == 1 { " matches" } else { "s match" }) },
                right: vec![btn("close", "Cancel"), btn("select", "Select").primary()],
                ..View::default()
            };
        }
        View {
            title: "Select by Pattern".into(),
            rows: vec![
                Row::new(RowKind::Line, "pattern", "Pattern").hint("*.php *.js, README*").value(p.as_str()),
                Row::new(RowKind::Choice, "how", "What happens").choices(HOW.map(|(v, l)| (v.into(), l.into())).to_vec()).value(how),
            ],
            status: format!("{n} match{}", if n == 1 { "" } else { "es" }),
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
        if crate::qt() { &mut left } else { &mut right }.insert(0, btn("all", "Apply to All Folders…").pictured("edit-select-all"));
        View { title: "View Options".into(), rows: Row::options(&f.rows()), resets: crate::qt(), left, right, ..View::default() }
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

struct Workspaces(Cell<Option<usize>>);

pub fn workspaces() {
    let o = super::show(Rc::new(Workspaces(Cell::new(None))), "");
    o.select([0]);
}

fn all_workspaces() -> Vec<Workspace> {
    settings::peek(|s| s.workspaces.clone())
}

impl Sheet for Workspaces {
    fn size(&self) -> &'static str {
        "workspaces"
    }
    fn view(&self) -> View {
        let count = all_workspaces().len();
        let one = self.0.get().is_some_and(|n| n < count);
        View {
            title: "Workspaces".into(),
            columns: vec![col("", 1.0)],
            count,
            tall: true,
            empty: "No workspaces yet".into(),
            status: if count == 0 && !crate::qt() { "No workspaces yet".into() } else { String::new() },
            left: vec![btn("save", "Save Current Tabs…").pictured("document-save"), btn("delete", if crate::qt() { "Delete" } else { "Delete…" }).when(one).pictured("edit-delete")],
            right: vec![btn("close", "Close"), btn("open", "Open").primary().when(one).pictured("document-open")],
            ..View::default()
        }
    }
    fn line(&self, n: usize) -> Line {
        let Some(w) = all_workspaces().into_iter().nth(n) else { return Line::blank() };
        if crate::qt() {
            return Line { cells: vec![w.name], icon: "project-development".into(), ..Line::blank() };
        }
        let tabs = w.panes.iter().flat_map(|(t, _)| t);
        let count = tabs.clone().count();
        let some: Vec<String> = tabs.filter_map(|t| shellship_model::tablook::location(t)).map(|l| l.display()).take(4).collect();
        Line { cells: vec![w.name], detail: format!("{count} tab{}: {}", if count == 1 { "" } else { "s" }, some.join(", ")), icon: "view-columns".into(), ..Line::blank() }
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
    fn button(self: Rc<Self>, id: &str, _at: At) {
        match (id, self.0.get()) {
            ("open", Some(n)) => self.open(n),
            ("save", _) => spawn_local(async move {
                let (title, text) = if crate::qt() { ("Save Workspace", "Name:") } else { ("Save Current Tabs", "") };
                let mut q = Ask::new(title, text, vec![btn("cancel", "Cancel"), btn("save", "Save").primary()]);
                q.field = Some(Field { check: Some(Box::new(|t| (None, !t.trim().is_empty()))), ..Field::default() });
                let Some(answer) = ask(q).await.filter(|a| a.button == "save") else { return };
                let name = answer.text.trim().to_string();
                let a = app();
                let w = Workspace { name: name.clone(), panes: a.panes().iter().map(|p| p.stored()).collect(), active: a.active() as u32 };
                settings::update(Change::Session, |s| {
                    s.workspaces.retain(|w| w.name != name);
                    s.workspaces.push(w);
                });
                redraw();
            }),
            ("delete", Some(n)) => spawn_local(async move {
                let Some(name) = all_workspaces().into_iter().nth(n).map(|w| w.name) else { return };
                let question = format!("Delete the workspace “{name}”?");
                let sure = if crate::qt() { !settings::peek(|s| s.confirm_remove) || sure(("Delete Workspace", "question"), &question, "", btn("delete", "Delete").danger().or_yes()).await } else { super::connection::may_remove(&name, "").await };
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
    /// The shortcuts are a table with names above it, a server's facts are fields.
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
        let row = |l: &Line| if l.header { Row::heading(&l.cells[0]) } else { Row::new(RowKind::Value, "", &l.cells[0]).value(l.cells[1].as_str()) };
        View {
            title: self.title.clone(),
            form: Some(Form::Fields),
            rows: self.lines.borrow().iter().map(row).collect(),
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
        if crate::qt() {
            return self.view_qt(copy);
        }
        View {
            title: self.title.clone(),
            columns: vec![col("", 1.0), col("", if self.size == "shortcuts" { 0.6 } else { 2.0 })],
            count: self.lines.borrow().len(),
            busy: self.busy.get(),
            status: self.problem.borrow().clone(),
            bad: true,
            left: copy.then(|| sign("copy", "copy", "Copy All")).into_iter().chain(self.button.map(|(label, _)| btn("more", label))).collect(),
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
                f.problem.replace(format!("Can’t connect: {e}"));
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
    let left = if crate::qt() { Vec::new() } else { vec![sign("copy", "copy", "Copy All")] };
    Page::show("errors", Text { title, text: Some(all.join("\n")), mono: !crate::qt(), left, right: vec![btn("close", "Close").primary()], ..Text::default() });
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
    if crate::qt() {
        return preview_at_once(&dir, e);
    }
    spawn_local(async move {
        let file = match reader::fetch(&dir.join(&e.name), e.size).await {
            Ok(f) => f,
            Err(why) => return app().toast(&format!("Can't preview: {why}")),
        };
        let mut t = Text { title: e.name.clone(), status: format!("{} · {}", dir.display(), fmt::human_size(e.size)), right: vec![btn("close", "Close").primary()], ..Text::default() };
        let size = if read(&e.name, &file, &mut t) { "preview" } else { "answer" };
        if size == "answer" {
            (t.icon, t.text) = (crate::list::own_icon(&e).into(), Some("There is no preview for this kind of file.".into()));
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
        if crate::qt() {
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
        View { title: f.title().into(), rows: Row::options(&f.rows()), right: vec![btn("close", "Cancel"), btn("copy", "Copy").primary()], ..View::default() }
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
            && !ask(Ask::new(&title, &text, vec![btn("cancel", "Keep Running"), btn("quit", "Quit").primary()]).within(shellship_model::about::NAME, "question").calm()).await.is_some_and(|a| a.button == "quit")
        {
            return;
        }
        app().quit();
        app().screen().quit();
    });
}
