//! One tab: its folder as rows, and what is selected in them.

use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::{Rc, Weak};

use shellship_model::browser::{Browser, Event};
use shellship_model::history::{self, Narrow, TypeAhead};
use shellship_model::jobs::Item;
use shellship_model::marks::Mark;
use shellship_model::settings;
use shellship_model::tablook::Look;
use shellship_model::vfs::{self, FileEntry, Location};
use shellship_model::views::{self, Group, Groups, Header, View};
use shellship_model::{fmt, tags};

use crate::app::{PANES, app};
use crate::draw::{self, Colour, Entry};
use crate::rows::Rows;
use crate::screen::ListText;
use crate::words::DOCUMENT;
use crate::{Front, for_gtk, front, system};

/// A row: an entry of the folder, or one that the list adds.
#[derive(Clone, Debug, PartialEq)]
enum Shown {
    Up,
    Header(Header),
    Entry(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    List,
    Loading,
    /// It cannot be shown, and why.
    Message(String),
}

/// A folder beside the one of the tab, in the view with columns.
struct Beside {
    loc: Location,
    all: RefCell<Vec<FileEntry>>,
    rows: RefCell<Vec<FileEntry>>,
}

impl Beside {
    fn read(loc: Location, tab: &Rc<Tab>) -> Rc<Beside> {
        let made = Rc::new(Beside { loc, all: RefCell::default(), rows: RefCell::default() });
        let (weak, tab) = (Rc::downgrade(&made), Rc::downgrade(tab));
        let loc = made.loc.clone();
        shellship_model::exec::spawn_local(async move {
            let all = vfs::list(&loc).await.unwrap_or_default();
            // It can be beside the list no more.
            if let (Some(b), Some(t)) = (weak.upgrade(), tab.upgrade()) {
                b.all.replace(all);
                b.arrange(&t.view.borrow());
                app().change(PANES);
            }
        });
        made
    }

    fn arrange(&self, view: &View) {
        let mut view = View { group: Group::None, ..view.clone() };
        // GTK: these are by name, however the files are sorted.
        if front() == Front::Gtk {
            view.sort = "name".into();
            view.descending = false;
        }
        let all = self.all.borrow();
        let rows = arrange(&self.loc, &all, &view, &Narrow::default(), false);
        let mut rows: Vec<FileEntry> = rows.into_iter().filter_map(|r| if let Shown::Entry(i) = r { Some(all[i].clone()) } else { None }).collect();
        // Qt's are in the plain order of the names, folders and files alike.
        if crate::qt() {
            rows.sort_by(|a, b| a.name.cmp(&b.name));
        }
        self.rows.replace(rows);
    }

    /// `on`: the one that is selected.
    fn entries(&self, on: Option<&str>) -> Vec<Entry> {
        // Qt's have one picture for all files.
        let icon = |e: &FileEntry| if crate::qt() && !e.is_dir { "text-x-generic".into() } else { icon_of(e, Some(&self.loc)) };
        self.rows.borrow().iter().map(|e| Entry { name: e.name.clone(), icon: icon(e), selected: on == Some(e.name.as_str()), ..Entry::blank() }).collect()
    }
}

/// How many of the enclosing folders are beside the list. GTK has a wide view that is scrolled.
fn parents() -> usize {
    for_gtk(3, 1)
}

pub struct Tab {
    pub browser: Rc<Browser>,
    look: RefCell<Look>,
    own: RefCell<views::Tab>,
    pub view: RefCell<View>,
    pub narrow: RefCell<Narrow>,
    pub filtering: Cell<bool>,
    pub editing: Cell<bool>,
    pub state: RefCell<State>,
    rows: RefCell<Vec<Shown>>,
    selected: RefCell<HashSet<String>>,
    current: Cell<usize>,
    /// The current row was chosen, and is not only where a fresh list begins.
    picked: Cell<bool>,
    anchor: Cell<usize>,
    marks: RefCell<HashMap<String, Mark>>,
    /// Where it was before the last step.
    was: RefCell<Location>,
    /// The folder that is in the rows.
    listed: RefCell<Option<Location>>,
    free: Cell<Option<u64>>,
    /// Nothing is said about an empty list.
    silent: Cell<bool>,
    ahead: RefCell<TypeAhead>,
    /// The enclosing folders, the nearest one last.
    before: RefCell<Vec<Rc<Beside>>>,
    /// The folder that is selected.
    after: RefCell<Option<Rc<Beside>>>,
    pub lines: Rc<Rows<Entry>>,
    /// The columns that are shown now, in order.
    pub columns: RefCell<Vec<String>>,
    pub name_width: Cell<f32>,
    /// It has to show the current row, or the top.
    pub scroll: Cell<bool>,
}

/// The tags' colours, as the other front ends draw them.
pub const TAGS: [(&str, u32); 7] = [("red", 0xf0565b), ("orange", 0xf28c28), ("yellow", 0xe8c33a), ("green", 0x3cc76b), ("blue", 0x4d8ff7), ("purple", 0xa66ee0), ("grey", 0x8e8e93)];

#[must_use]
pub fn tag_colour(id: &str) -> Colour {
    let [_, r, g, b] = TAGS.iter().find(|t| t.0 == id).map_or(0x8e8e93, |t| t.1).to_be_bytes();
    Colour { r, g, b, a: 255 }
}

fn mark_colour(m: Mark) -> Option<Colour> {
    Colour::parse(match m {
        Mark::Only => "#57ab5a",
        Mark::Newer => "#539bf5",
        Mark::Older => "#e0823d",
        Mark::Size => "#d4a72c",
    })
}

/// What the row of the parent folder says.
const ENCLOSING: &str = "Enclosing Folder";

/// The picture of an entry of `folder`: the desktop's own for a file where it has one.
#[must_use]
pub fn icon_of(e: &FileEntry, folder: Option<&Location>) -> String {
    let known = if e.is_dir { None } else { system::file_kind(&e.name, folder) };
    match known {
        Some(k) if !k.icon.is_empty() => k.icon,
        k => own_icon(e, k.as_ref()).into(),
    }
}

/// Ours. `known`: what the desktop says about it.
fn own_icon(e: &FileEntry, known: Option<&system::FileKind>) -> &'static str {
    match () {
        () if e.is_parent_row() => "folder-up",
        () if e.is_dir => "folder",
        () => shellship_model::filekind::icon(&e.name).unwrap_or_else(|| match known.and_then(|k| k.form.split('/').next()) {
            Some("image") => "shellship-image",
            Some("audio") => "shellship-audio",
            Some("video") => "shellship-video",
            Some("font") => "shellship-font",
            Some("text") => "shellship-text",
            _ if e.executable() => "shellship-executable",
            _ => "shellship-file",
        }),
    }
}

fn extension(e: &FileEntry) -> String {
    if e.is_dir { String::new() } else { std::path::Path::new(&e.name).extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default() }
}

/// "PNG image", "Folder".
#[must_use]
pub fn kind_of(e: &FileEntry, folder: Option<&Location>) -> String {
    if e.is_dir {
        // GTK has the kind that the desktop gives it.
        return if e.is_parent_row() && front() != Front::Gtk { ENCLOSING } else { "Folder" }.into();
    }
    if let Some(known) = system::file_kind(&e.name, folder) {
        return known.kind;
    }
    let what = match own_icon(e, None) {
        // GTK knows a type without a name of its own by fewer pictures.
        icon if front() == Front::Gtk => {
            return match icon {
                "shellship-config" => "Configuration file",
                "shellship-code" => "Source code",
                "shellship-text" => "Text document",
                "shellship-log" => "Log file",
                "shellship-executable" => "Program",
                _ => DOCUMENT,
            }
            .into();
        }
        "shellship-archive" => "archive",
        "shellship-audio" => "audio",
        "shellship-code" => "source code",
        "shellship-config" => "Configuration",
        "shellship-database" => "database",
        "shellship-diskimage" => "disk image",
        "shellship-executable" => "Program",
        "shellship-font" => "font",
        "shellship-image" => "image",
        "shellship-log" => "Log",
        "shellship-pdf" => "PDF document",
        "shellship-script" => "script",
        "shellship-spreadsheet" => "spreadsheet",
        "shellship-text" => "Text document",
        "shellship-video" => "video",
        _ => DOCUMENT,
    };
    let ext = extension(e);
    if what.starts_with(char::is_uppercase) || ext.is_empty() { fmt_first(what) } else { format!("{} {what}", ext.to_uppercase()) }
}

/// What a file manager says about "..": those of GNOME have a size for it, too, those of KDE only the kind.
fn up_cells(columns: &[String]) -> Vec<String> {
    let said: &[&str] = match front() {
        Front::Gtk => &["size", "kind"],
        Front::Qt => &["kind"],
        Front::Desktop => return Vec::new(),
    };
    let up = FileEntry::parent_row();
    columns.iter().map(|c| if said.contains(&c.as_str()) { cell(&up, c, None) } else { String::new() }).collect()
}

fn fmt_first(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

fn owner_group(e: &FileEntry) -> String {
    match (&e.owner, &e.group) {
        (None, None) => String::new(),
        (o, g) => format!("{}:{}", o.as_deref().unwrap_or(""), g.as_deref().unwrap_or("")),
    }
}

fn octal(e: &FileEntry) -> String {
    e.mode.map(|m| format!("{:03o}", m & 0o7777)).unwrap_or_default()
}

/// The text of a column.
fn cell(e: &FileEntry, column: &str, folder: Option<&Location>) -> String {
    match column {
        "size" => e.size_text(),
        "modified" => fmt::time(e.mtime),
        "created" => fmt::time(e.created),
        "accessed" => fmt::time(e.accessed),
        "kind" => kind_of(e, folder),
        "extension" => extension(e),
        "permissions" => e.perms(),
        "octal" => octal(e),
        "owner" => e.owner.clone().unwrap_or_default(),
        "group" => e.group.clone().unwrap_or_default(),
        "owner-group" => owner_group(e),
        // Of the tags there are the dots.
        _ => String::new(),
    }
}

fn by_column(column: &str, a: &FileEntry, b: &FileEntry) -> Ordering {
    match column {
        "size" => a.size.cmp(&b.size),
        "modified" => a.mtime.cmp(&b.mtime),
        "created" => a.created.cmp(&b.created),
        "accessed" => a.accessed.cmp(&b.accessed),
        "tags" => a.tags.cmp(&b.tags),
        "permissions" | "octal" => a.mode.cmp(&b.mode),
        "owner" => a.owner.cmp(&b.owner),
        "group" => a.group.cmp(&b.group),
        _ => Ordering::Equal,
    }
}

/// The rows for these entries: the parent, the groups with their titles, and what the view shows.
fn arrange(loc: &Location, entries: &[FileEntry], view: &View, narrow: &Narrow, parent: bool) -> Vec<Shown> {
    let groups = Groups::new(view);
    let seen: Vec<usize> = (0..entries.len()).filter(|i| history::visible(&entries[*i], view.show_hidden, narrow)).collect();
    let headers = groups.headers(loc, seen.iter().map(|i| &entries[*i]));
    let closed: HashSet<u32> = headers.iter().filter(|h| !h.open).map(|h| h.place).collect();
    let mut order: Vec<(u32, usize)> = seen.into_iter().map(|i| (if view.group == Group::None { 0 } else { groups.place(&entries[i]) }, i)).filter(|(p, _)| !closed.contains(p) || headers.is_empty()).collect();
    // These are made of the entry, once and not for each comparison.
    let made: Vec<String> = if ["kind", "extension", "owner-group"].contains(&view.sort.as_str()) { entries.iter().map(|e| cell(e, &view.sort, Some(loc))).collect() } else { Vec::new() };
    order.sort_by(|(pa, a), (pb, b)| {
        let texts = made.get(*a).cmp(&made.get(*b));
        let (a, b) = (&entries[*a], &entries[*b]);
        let names = || fmt::natural(&a.name, &b.name);
        let by = texts.then_with(|| by_column(&view.sort, a, b)).then_with(names);
        pa.cmp(pb).then_with(|| history::folder_order(a.is_dir, b.is_dir, view.folders_first)).then(if view.descending { by.reverse() } else { by })
    });
    let mut out = Vec::with_capacity(order.len() + headers.len() + 1);
    if parent && loc.parent().is_some() && *narrow == Narrow::default() {
        out.push(Shown::Up);
    }
    if headers.is_empty() {
        out.extend(order.into_iter().map(|(_, i)| Shown::Entry(i)));
        return out;
    }
    let mut rest = order.into_iter().peekable();
    for h in headers {
        let place = h.place;
        out.push(Shown::Header(h));
        while let Some((_, i)) = rest.next_if(|(p, _)| *p == place) {
            out.push(Shown::Entry(i));
        }
    }
    out
}

impl Tab {
    pub fn new(loc: Location, look: Look) -> Rc<Tab> {
        let tab = Rc::new_cyclic(|weak: &Weak<Tab>| {
            let w = weak.clone();
            Tab {
                was: RefCell::new(loc.clone()),
                browser: Browser::new(loc),
                look: RefCell::new(look),
                own: RefCell::default(),
                view: RefCell::default(),
                narrow: RefCell::default(),
                filtering: Cell::new(false),
                editing: Cell::new(false),
                // Qt's new tab is an empty list until loading takes a moment.
                state: RefCell::new(if crate::qt() { State::List } else { State::Loading }),
                rows: RefCell::default(),
                selected: RefCell::default(),
                current: Cell::new(0),
                picked: Cell::new(false),
                anchor: Cell::new(0),
                marks: RefCell::default(),
                listed: RefCell::default(),
                free: Cell::new(None),
                silent: Cell::new(false),
                ahead: RefCell::default(),
                before: RefCell::default(),
                after: RefCell::default(),
                lines: Rows::new(move |n| w.upgrade()?.row(n)),
                columns: RefCell::default(),
                name_width: Cell::new(0.0),
                scroll: Cell::new(false),
            }
        });
        let w = Rc::downgrade(&tab);
        tab.browser.listen(move |e| {
            if let Some(t) = w.upgrade() {
                t.heard(e);
            }
        });
        tab.reload_view();
        tab.browser.reload();
        tab
    }

    #[must_use]
    pub fn loc(&self) -> Location {
        self.browser.location()
    }
    #[must_use]
    pub fn look(&self) -> Look {
        self.look.borrow().clone()
    }
    pub fn set_look(&self, look: Look) {
        self.look.replace(look);
        app().change(PANES);
    }

    fn heard(self: &Rc<Self>, e: Event) {
        match e {
            Event::Moved => {
                if self.listed.borrow().as_ref() != Some(&self.loc()) {
                    self.narrow.replace(Narrow::default());
                    self.filtering.set(false);
                    // Qt says nothing about the free space until it is known for the new folder.
                    if crate::qt() {
                        self.free.set(None);
                    }
                }
                self.reload_view();
                let from = self.was.replace(self.loc());
                app().stepped(self, &from);
            }
            Event::Loading => {
                if self.listed.borrow().as_ref() != Some(&self.loc()) {
                    self.state.replace(State::Loading);
                }
            }
            Event::Loaded { select } => {
                let here = self.loc();
                let same = self.listed.replace(Some(here.clone())).as_ref() == Some(&here);
                self.state.replace(State::List);
                self.silent.set(false);
                if !same {
                    self.selected.borrow_mut().clear();
                    self.current.set(0);
                    self.picked.set(false);
                    self.anchor.set(0);
                }
                self.arrange();
                if let Some(name) = select {
                    self.select_name(&name);
                } else if !same {
                    self.scroll.set(true);
                }
                self.after_listing();
                self.count_free();
            }
            Event::Changed => {
                self.silent.set(false);
                self.arrange();
                self.after_listing();
            }
            Event::Sizes => {
                if self.view.borrow().sort == "size" || self.view.borrow().group == Group::Size {
                    self.arrange();
                } else {
                    self.redraw();
                }
            }
            Event::Failed { message, .. } => self.failed(message),
        }
        app().compare();
        app().change(PANES);
    }

    /// Say this in place of the list.
    pub fn failed(&self, message: String) {
        self.state.replace(State::Message(message));
        self.listed.replace(None);
    }

    fn after_listing(self: &Rc<Self>) {
        self.browser.count_sizes(self.view.borrow().counts(self.loc().server().is_some()), false);
        self.look_beside();
    }

    fn count_free(self: &Rc<Self>) {
        let (weak, loc) = (Rc::downgrade(self), self.loc());
        shellship_model::exec::spawn_local(async move {
            let free = vfs::free_space(&loc).await;
            if let Some(t) = weak.upgrade().filter(|t| t.loc() == loc) {
                if t.free.replace(free) != free {
                    t.silent.set(false);
                }
                app().change(PANES);
            }
        });
    }

    #[must_use]
    pub fn is_listed(&self) -> bool {
        *self.state.borrow() == State::List && self.listed.borrow().is_some()
    }

    // ---- the rows -------------------------------------------------------------------------------

    /// The options of the folder, or the settings, are different.
    pub fn reload_view(self: &Rc<Self>) {
        let view = self.own.borrow().view(&self.loc());
        let counts = view.counts(self.loc().server().is_some());
        let old = self.view.replace(view);
        let new = self.view.borrow().clone();
        // Qt's other kind of list covers the words about an empty folder, until something else in it is different.
        if (&old.sort, old.descending, old.group, old.show_hidden, old.folders_first) != (&new.sort, new.descending, new.group, new.show_hidden, new.folders_first) {
            self.silent.set(false);
        } else if crate::qt() && old.mode != new.mode {
            self.silent.set(true);
        }
        if self.is_listed() {
            self.arrange();
            if counts != old.counts(self.loc().server().is_some()) {
                self.browser.count_sizes(counts, false);
            }
            self.before.borrow().iter().chain(self.after.borrow().iter()).for_each(|b| b.arrange(&self.view.borrow()));
            self.look_beside();
        }
        app().change(PANES);
    }

    /// Bring the entries into their order; what is selected stays so.
    pub fn arrange(&self) {
        system::forget_kinds();
        let name = self.name_at(self.current.get());
        // GTK shows it above the columns, too.
        let parent = settings::peek(|s| s.parent_row) && (front() == Front::Gtk || self.view.borrow().mode != "columns");
        let rows = arrange(&self.loc(), &self.browser.entries(), &self.view.borrow(), &self.narrow.borrow(), parent);
        let same = rows.len() == self.rows.borrow().len();
        self.rows.replace(rows);
        let there: HashSet<String> = (0..self.count()).filter_map(|i| self.name_at(i)).collect();
        self.selected.borrow_mut().retain(|n| there.contains(n));
        let found = name.as_ref().and_then(|n| self.row_of(n));
        // In Qt nothing is chosen any more when that went out of the list.
        if crate::qt() && (self.count() == 0 || name.is_some() && found.is_none()) {
            self.picked.set(false);
        }
        let at = found.unwrap_or(self.current.get());
        self.current.set(at.min(self.count().saturating_sub(1)));
        self.anchor.set(self.current.get());
        if same {
            self.lines.refresh(self.count());
        } else {
            self.lines.reset(self.count());
        }
    }

    pub fn redraw(&self) {
        self.lines.refresh(self.count());
    }

    #[must_use]
    pub fn count(&self) -> usize {
        self.rows.borrow().len()
    }

    /// The name of a file or folder; ".." and titles have none here.
    fn name_at(&self, row: usize) -> Option<String> {
        match self.rows.borrow().get(row)? {
            Shown::Entry(i) => self.browser.entries().get(*i).map(|e| e.name.clone()),
            _ => None,
        }
    }

    fn row_of(&self, name: &str) -> Option<usize> {
        (0..self.count()).find(|r| self.name_at(*r).as_deref() == Some(name))
    }

    #[must_use]
    pub fn entry(&self, row: usize) -> Option<FileEntry> {
        match self.rows.borrow().get(row)? {
            Shown::Entry(i) => self.browser.entries().get(*i).cloned(),
            Shown::Up => Some(FileEntry::parent_row()),
            Shown::Header(_) => None,
        }
    }

    fn row(&self, n: usize) -> Option<Entry> {
        let rows = self.rows.borrow();
        // Qt marks no row before the user has chosen one.
        let current = n == self.current.get() && (self.picked.get() || !crate::qt());
        let columns = self.columns.borrow();
        Some(match rows.get(n)? {
            Shown::Header(h) => Entry { name: h.text(), icon: if h.open { "down" } else { "right" }.into(), header: true, open: h.open, current, ..Entry::blank() },
            // GTK: dim and without a tip, as it is always there. Qt: it can be selected as the others.
            Shown::Up => Entry { name: "..".into(), icon: if crate::qt() { "go-up" } else { "folder-up" }.into(), current, selected: crate::qt() && (current || self.picked.get() && n == self.anchor.get()), dim: front() == Front::Gtk, tip: for_gtk("", ENCLOSING).into(), cells: up_cells(&columns), ..Entry::blank() },
            Shown::Entry(i) => {
                let (entries, loc) = (self.browser.entries(), self.loc());
                let e = entries.get(*i)?;
                let mark = self.marks.borrow().get(&e.name).copied();
                let long = e.name.chars().count() as f32 * app().screen().metrics().character + 44.0 > self.name_width.get();
                // GTK shows a name that is cut by itself, so its tips say only what the row does not.
                let tip = match mark {
                    Some(m) if front() == Front::Gtk => m.text().into(),
                    Some(m) => format!("{}\n{}", e.name, m.text()),
                    None if front() == Front::Gtk => if e.is_link { "Symbolic link" } else { "" }.into(),
                    None if long => e.name.clone(),
                    None => String::new(),
                };
                Entry {
                    name: e.name.clone(),
                    icon: icon_of(e, Some(&loc)),
                    cells: columns.iter().map(|c| cell(e, c, Some(&loc))).collect(),
                    tags: e.tags.iter().map(|t| tag_colour(t)).collect(),
                    sign: mark.map_or("", Mark::sign).into(),
                    sign_colour: mark.and_then(mark_colour),
                    tip,
                    header: false,
                    open: false,
                    selected: self.selected.borrow().contains(&e.name),
                    current,
                    dim: e.is_hidden(),
                }
            }
        })
    }

    /// The width that column `c` needs for its longest text, or its title.
    pub fn need(&self, c: &draw::Column) -> f32 {
        let (a, loc) = (app(), self.loc());
        let screen = a.screen();
        let (m, entries) = (screen.metrics(), self.browser.entries());
        let title = m.cell + screen.text_width(&c.title, ListText::Title);
        let shown = self.rows.borrow().iter().filter_map(|r| if let Shown::Entry(i) = r { Some(*i) } else { None }).collect::<Vec<_>>();
        if c.tags {
            return shown.iter().map(|i| entries[*i].tags.len()).max().map_or(title, |n| title.max(m.cell + n as f32 * m.dot));
        }
        let name = c.id == "name";
        let marks = self.marks.borrow();
        let mut all: Vec<(usize, String, f32)> = shown.iter().map(|i| &entries[*i]).map(|e| {
            let text = if name { marks.get(&e.name).map_or_else(|| e.name.clone(), |s| format!("{}  {}", e.name, s.sign())) } else { cell(e, &c.id, Some(&loc)) };
            (text.chars().count(), text, if name { m.name + e.tags.len() as f32 * m.dot } else { m.cell })
        }).collect();
        // The ones with the most letters first: once even the widest letter can't make a shorter one longer, it is done.
        all.sort_unstable_by_key(|t| std::cmp::Reverse(t.0));
        let font = if c.mono { ListText::Mono } else { ListText::Cell };
        let widest = screen.text_width("W", font).max(screen.text_width("漢", font));
        let dots = all.iter().map(|t| t.2).fold(0.0, f32::max);
        let mut need = title;
        for (letters, text, beside) in &all {
            if *letters as f32 * widest + dots <= need {
                break;
            }
            need = need.max(beside + screen.text_width(text, font));
        }
        need
    }

    // ---- what is selected -----------------------------------------------------------------------

    /// In the order of the list.
    #[must_use]
    pub fn chosen(&self) -> Vec<FileEntry> {
        let selected = self.selected.borrow();
        if selected.is_empty() {
            return Vec::new();
        }
        let entries = self.browser.entries();
        let rows = self.rows.borrow();
        let entry = |r: &Shown| if let Shown::Entry(i) = r { entries.get(*i).filter(|e| selected.contains(&e.name)) } else { None };
        // Mostly it is one file, and the keyboard is there. This is asked for after each key.
        if let (1, Some(e)) = (selected.len(), rows.get(self.current.get()).and_then(entry)) {
            return vec![e.clone()];
        }
        rows.iter().filter_map(entry).take(selected.len()).cloned().collect()
    }

    #[must_use]
    pub fn items(&self) -> Vec<Item> {
        shellship_model::fileops::items_in(&self.loc(), &self.chosen())
    }

    /// Of the whole folder, also what the list does not show.
    #[must_use]
    pub fn all_names(&self) -> HashSet<String> {
        self.browser.entries().iter().map(|e| e.name.clone()).collect()
    }

    pub fn set_chosen(&self, names: impl IntoIterator<Item = String>) {
        *self.selected.borrow_mut() = names.into_iter().collect();
        // The keyboard goes on from there.
        let first = self.browser.entries().iter().find(|e| self.selected.borrow().contains(&e.name)).map(|e| e.name.clone());
        if let Some(row) = first.and_then(|n| self.row_of(&n)) {
            self.current.set(row);
            self.anchor.set(row);
            self.picked.set(true);
        }
        self.chosen_changed();
    }

    fn chosen_changed(&self) {
        self.redraw();
        self.other_chosen();
    }

    fn other_chosen(&self) {
        if self.view.borrow().mode == "columns"
            && let Some(t) = app().tabs().into_iter().find(|t| std::ptr::eq(&**t, self))
        {
            t.look_beside();
        }
        app().change(PANES);
    }

    pub fn select_name(&self, name: &str) {
        if let Some(row) = self.row_of(name) {
            self.go_to(row, false);
        }
    }

    fn go_to(&self, row: usize, extend: bool) {
        // One selected row goes to another: only these differ.
        let one = {
            let s = self.selected.borrow();
            if extend || s.len() > 1 { None } else { Some([Some(self.current.get()), Some(self.anchor.get()), s.iter().next().and_then(|n| self.row_of(n)), Some(row)]) }
        };
        self.current.set(row);
        self.picked.set(true);
        if extend {
            let a = self.anchor.get();
            let names = (a.min(row)..=a.max(row)).filter_map(|r| self.name_at(r)).collect();
            self.selected.replace(names);
        } else {
            self.anchor.set(row);
            self.selected.replace(self.name_at(row).into_iter().collect());
        }
        self.scroll.set(true);
        match one {
            Some(rows) => rows.into_iter().flatten().collect::<BTreeSet<_>>().into_iter().for_each(|r| self.lines.changed(r)),
            None => self.redraw(),
        }
        self.other_chosen();
    }

    /// Move with the keyboard; from a fresh list the first step selects the first row.
    pub fn step(&self, by: isize, extend: bool) {
        let count = self.count();
        if count == 0 {
            return;
        }
        let now = self.current.get();
        let fresh = !extend && self.selected.borrow().is_empty() && self.name_at(now).is_some() && by.abs() == 1 && now == 0;
        self.go_to(if fresh { 0 } else { now.saturating_add_signed(by).min(count - 1) }, extend);
    }

    pub fn pressed(self: &Rc<Self>, row: Option<usize>, ctrl: bool, shift: bool) {
        let Some(row) = row.filter(|r| *r < self.count()) else {
            if !ctrl && !shift {
                self.selected.borrow_mut().clear();
                self.picked.set(false);
                self.chosen_changed();
            }
            return;
        };
        self.picked.set(true);
        let header = if let Some(Shown::Header(h)) = self.rows.borrow().get(row) { Some(h.place) } else { None };
        if let Some(place) = header {
            self.current.set(row);
            return self.toggle(place);
        }
        let name = self.name_at(row);
        if shift {
            return self.go_to_quiet(row);
        }
        self.current.set(row);
        self.anchor.set(row);
        {
            let mut s = self.selected.borrow_mut();
            match name {
                Some(n) if ctrl => {
                    if !s.remove(&n) {
                        s.insert(n);
                    }
                }
                // It can be the start of a drag of all that are selected.
                Some(n) if s.contains(&n) => {}
                n => *s = n.into_iter().collect(),
            }
        }
        self.chosen_changed();
    }

    /// Up to a row that is on the screen.
    fn go_to_quiet(&self, row: usize) {
        self.go_to(row, true);
        self.scroll.set(false);
    }

    /// The button is up again, without a drag.
    pub fn released(&self, row: usize, ctrl: bool, shift: bool) {
        if !ctrl && !shift && self.selected.borrow().len() > 1 {
            self.selected.replace(self.name_at(row).into_iter().collect());
            self.chosen_changed();
        }
    }

    fn toggle(self: &Rc<Self>, place: u32) {
        Groups::new(&self.view.borrow()).toggle(&self.loc(), place);
        self.arrange();
        app().change(PANES);
    }

    /// Space or Enter on the title of a group.
    pub fn toggle_current(self: &Rc<Self>) -> bool {
        let place = if let Some(Shown::Header(h)) = self.rows.borrow().get(self.current.get()) { h.place } else { return false };
        self.toggle(place);
        true
    }

    #[must_use]
    pub fn current(&self) -> usize {
        self.current.get()
    }

    pub fn select_all(&self) {
        self.set_chosen((0..self.count()).filter_map(|r| self.name_at(r)));
    }

    /// Exactly these rows, as the toolkit's own ways to select say (a frame that is drawn, a screen reader). The keyboard
    /// stays where it is.
    pub fn choose(&self, rows: &[usize]) {
        self.selected.replace(rows.iter().filter_map(|r| self.name_at(*r)).collect());
        self.chosen_changed();
    }

    /// The first file, with the keyboard.
    pub fn first(&self) {
        if let Some(row) = (0..self.count()).find(|r| self.name_at(*r).is_some()) {
            self.go_to(row, false);
        }
    }

    /// The keyboard goes there, and what is selected stays.
    pub fn walk(&self, by: isize) {
        self.current.set(self.current.get().saturating_add_signed(by).min(self.count().saturating_sub(1)));
        self.scroll.set(true);
        self.chosen_changed();
    }

    pub fn invert(&self) {
        let old = self.selected.borrow().clone();
        self.set_chosen((0..self.count()).filter_map(|r| self.name_at(r)).filter(|n| !old.contains(n)));
    }

    /// A letter was typed: go to the name.
    pub fn typed(&self, c: char) {
        let names: Vec<String> = (0..self.count()).map(|r| self.name_at(r).unwrap_or_default()).collect();
        let now = (!self.selected.borrow().is_empty()).then(|| self.current.get());
        let hit = self.ahead.borrow_mut().typed(c, &names, now);
        if let Some(r) = hit {
            self.go_to(r, false);
        }
    }

    pub fn filter(&self, text: &str) {
        self.narrow.borrow_mut().text = text.into();
        self.silent.set(false);
        self.arrange();
        self.scroll.set(true);
        app().change(PANES);
    }

    pub fn set_tag(&self, tag: Option<String>) {
        self.narrow.borrow_mut().tag = tag;
        self.silent.set(false);
        self.arrange();
        app().change(PANES);
    }

    pub fn end_filter(&self) {
        self.filtering.set(false);
        self.filter("");
    }

    pub fn set_marks(&self, marks: HashMap<String, Mark>) {
        if *self.marks.borrow() != marks {
            self.marks.replace(marks);
            self.redraw();
        }
    }

    pub fn sort_by(self: &Rc<Self>, column: &str, descending: bool) {
        let loc = self.loc();
        self.own.borrow_mut().sort_by(&loc, column, descending);
        self.reload_view();
    }

    #[must_use]
    pub fn form(&self) -> views::Form {
        views::Form::new(&self.loc(), &self.own.borrow())
    }

    // ---- the view with columns ------------------------------------------------------------------

    /// Read the enclosing folders and the selected one, which stand beside this one.
    fn look_beside(self: &Rc<Self>) {
        if self.view.borrow().mode != "columns" {
            return;
        }
        let here = self.loc();
        let one = match self.chosen().as_slice() {
            [e] if e.is_dir => Some(here.join(&e.name)),
            _ => None,
        };
        let known = |loc: Location, there: &[Rc<Beside>]| there.iter().find(|b| b.loc == loc).cloned().unwrap_or_else(|| Beside::read(loc, self));
        let mut up: Vec<_> = std::iter::successors(here.parent(), Location::parent).take(parents()).map(|loc| known(loc, &self.before.borrow())).collect();
        up.reverse();
        self.before.replace(up);
        let after = one.map(|loc| known(loc, self.after.borrow().as_slice()));
        self.after.replace(after);
    }

    /// The enclosing folders, the nearest one last, and the folder that is selected.
    #[must_use]
    pub fn beside(&self) -> (Vec<Vec<Entry>>, Vec<Entry>) {
        if self.view.borrow().mode != "columns" {
            return Default::default();
        }
        let before = self.before.borrow();
        let inner = before.iter().skip(1).map(|b| b.loc.name()).chain([self.loc().name()]);
        (before.iter().zip(inner).map(|(b, on)| b.entries(Some(&on))).collect(), self.after.borrow().iter().flat_map(|b| b.entries(None)).collect())
    }

    /// `column`: which of the enclosing folders. None: the one that is selected.
    pub fn open_beside(&self, column: Option<usize>, n: usize) {
        let side = match column {
            Some(c) => self.before.borrow().get(c).cloned(),
            None => self.after.borrow().clone(),
        };
        let Some(side) = side else { return };
        let Some(e) = side.rows.borrow().get(n).cloned() else { return };
        // GTK: a folder in the selected one is opened as well.
        if e.is_dir && (column.is_some() || front() == Front::Gtk) {
            self.browser.navigate(side.loc.join(&e.name));
        } else {
            self.browser.navigate_selecting(side.loc.clone(), &e.name);
        }
    }

    // ---- texts ----------------------------------------------------------------------------------

    /// "12 items (3 hidden), 2 selected (4 KB) — 10 GB available".
    #[must_use]
    pub fn status(&self) -> String {
        // Qt counts what is in the list while the next folder loads, too.
        if if crate::qt() { matches!(*self.state.borrow(), State::Message(_)) } else { !self.is_listed() } {
            return String::new();
        }
        let rows = self.rows.borrow();
        let closed: u32 = rows.iter().filter_map(|r| if let Shown::Header(h) = r { Some(h).filter(|h| !h.open).map(|h| h.count) } else { None }).sum();
        let shown = rows.iter().filter(|r| matches!(r, Shown::Entry(_))).count() + closed as usize;
        let mut text = format!("{shown} item{}", if shown == 1 { "" } else { "s" });
        // Qt also counts what a filter leaves out.
        let hidden = if crate::qt() { self.browser.entries().len().saturating_sub(shown) } else { self.hidden() };
        if hidden > 0 {
            text += &format!(" ({hidden} hidden)");
        }
        let chosen = self.chosen();
        if !chosen.is_empty() {
            let known = chosen.iter().filter(|e| !e.is_dir || e.counted).map(|e| e.size).sum::<u64>();
            text += &format!(", {} selected", chosen.len());
            // GTK leaves out a size of nothing.
            if for_gtk(known > 0, chosen.iter().any(|e| !e.is_dir || e.counted)) {
                text += &format!(" ({})", fmt::human_size(known));
            }
        }
        if let Some(free) = self.free.get() {
            text += &format!(" — {} available", fmt::human_size(free));
        }
        text
    }

    fn hidden(&self) -> usize {
        if self.view.borrow().show_hidden { 0 } else { self.browser.entries().iter().filter(|e| e.is_hidden()).count() }
    }

    /// What an empty list says.
    #[must_use]
    pub fn empty(&self) -> String {
        // GTK: only where the parent folder is not shown either.
        let gtk = front() == Front::Gtk;
        if self.silent.get() || !self.is_listed() || self.rows.borrow().iter().any(|r| gtk || *r != Shown::Up) {
            return String::new();
        }
        // For Qt what a tag leaves out is hidden, too.
        let (narrow, hidden) = if crate::qt() { (!self.narrow.borrow().text.is_empty(), self.browser.entries().len()) } else { (*self.narrow.borrow() != Narrow::default(), self.hidden()) };
        if narrow {
            return format!("Nothing found\nEscape shows everything again.");
        }
        match hidden {
            0 => "Empty folder".into(),
            n => format!("Empty folder\n{}", crate::menu::keys(&shellship_model::actions::hidden_items(n as u32))),
        }
    }
}

/// The names of a file's tags.
#[must_use]
pub fn tag_label(id: &str) -> &'static str {
    tags::COLOURS.iter().find(|(i, _)| *i == id).map_or("", |(_, l)| l)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(name: &str, dir: bool, size: u64) -> FileEntry {
        FileEntry { name: name.into(), is_dir: dir, size, ..Default::default() }
    }

    fn names(all: &[FileEntry], rows: &[Shown]) -> Vec<String> {
        rows.iter().map(|r| match r {
            Shown::Up => "..".into(),
            Shown::Header(h) => h.text(),
            Shown::Entry(i) => all[*i].name.clone(),
        }).collect()
    }

    #[test]
    fn order_and_groups() {
        let all = [e("b10.txt", false, 5), e("sub", true, 0), e("b2.txt", false, 900), e(".git", true, 0), e("a.png", false, 7)];
        let loc = Location::Remote { server: shellship_model::vfs::Server::new("box"), path: "/srv".into() };
        let mut v = View { show_hidden: false, ..View::default() };
        let now = |v: &View, n: &Narrow| names(&all, &arrange(&loc, &all, v, n, true));
        assert_eq!(now(&v, &Narrow::default()), ["..", "sub", "a.png", "b2.txt", "b10.txt"]);
        v.sort = "size".into();
        v.descending = true;
        assert_eq!(now(&v, &Narrow::default()), ["..", "sub", "b2.txt", "a.png", "b10.txt"]);
        v.group = Group::Kind;
        v.show_hidden = true;
        assert_eq!(now(&v, &Narrow::default()), ["..", "Folders (2)", "sub", ".git", "Documents (2)", "b2.txt", "b10.txt", "Images (1)", "a.png"]);
        v.group = Group::None;
        assert_eq!(now(&v, &Narrow { text: "b".into(), tag: None }), ["sub", "b2.txt", "b10.txt"]);
    }

    #[test]
    fn kinds() {
        for (name, kind) in [("a.png", "PNG image"), ("notes.txt", "Text document"), ("x", "Document"), ("a.tar.gz", "GZ archive"), ("Makefile", "Source code")] {
            assert_eq!(kind_of(&e(name, false, 0), None), kind);
        }
    }
}
