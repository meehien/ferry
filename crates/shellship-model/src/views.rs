//! How folders are shown: view, order, groups, hidden files, row height and
//! columns. One set of options is for all folders; the user can give a folder a
//! set of its own, also for the folders in it. The nearest set is used, and a
//! change goes to the set in use.

use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashSet};

use crate::filekind;
use crate::history::folder_order;
use crate::keyfile::KeyFile;
use crate::options::{self, Row, Shape};
use crate::settings::{self, Change, ColumnLayout, Density, Settings};
use crate::vfs::{FileEntry, Location};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Group {
    #[default]
    None,
    Kind,
    Date,
    Size,
}

impl Group {
    pub const ALL: [(Group, &'static str, &'static str); 4] = [(Group::None, "none", "None"), (Group::Kind, "kind", "Kind"), (Group::Date, "date", "Date Modified"), (Group::Size, "size", "Size")];

    pub fn id(self) -> &'static str {
        Self::ALL.iter().find(|g| g.0 == self).map_or("none", |g| g.1)
    }

    pub fn parse(s: &str) -> Group {
        Self::ALL.iter().find(|g| g.1 == s).map_or(Group::None, |g| g.0)
    }
}

/// One set of options.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    /// "list", "icons" or "columns".
    pub mode: String,
    /// Id of the column that gives the order.
    pub sort: String,
    pub descending: bool,
    pub group: Group,
    pub show_hidden: bool,
    pub folders_first: bool,
    /// Count what is in each folder.
    pub folder_sizes: bool,
    pub density: Density,
    pub columns: ColumnLayout,
}

impl Default for View {
    fn default() -> Self {
        View { mode: "list".into(), sort: "name".into(), descending: false, group: Group::None, show_hidden: true, folders_first: true, folder_sizes: false, density: Density::Regular, columns: ColumnLayout::default() }
    }
}

impl View {
    /// Are sizes of folders wanted, and is there a place to show them?
    pub fn counts(&self, remote: bool) -> bool {
        self.folder_sizes && self.mode == "list" && self.columns.shows("size", remote)
    }
}

/// The set of one folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Own {
    pub view: View,
    /// Also for the folders in it that have none.
    pub subfolders: bool,
}

/// By folder, see [`key`].
pub type Folders = BTreeMap<String, Own>;

fn key(loc: &Location) -> String {
    loc.encode().trim_end_matches('/').to_string()
}

/// The folder whose set is used in `loc`; None is the general one.
fn holder(folders: &Folders, loc: &Location) -> Option<Location> {
    // A server tab still on its way to the login folder has no path.
    if folders.is_empty() || loc.path_string().is_empty() {
        return None;
    }
    if folders.contains_key(&key(loc)) { Some(loc.clone()) } else { above(folders, loc) }
}

/// The nearest folder around `loc` whose set is also for the folders in it.
fn above(folders: &Folders, loc: &Location) -> Option<Location> {
    std::iter::successors(loc.parent(), Location::parent).find(|l| folders.get(&key(l)).is_some_and(|o| o.subfolders))
}

fn in_use<'a>(s: &'a Settings, loc: &Location) -> (&'a View, bool) {
    match holder(&s.folders, loc).and_then(|h| s.folders.get(&key(&h))) {
        Some(own) => (&own.view, true),
        None => (&s.view, false),
    }
}

/// Change the set that `loc` uses; without a folder the general one.
pub fn update(loc: Option<&Location>, f: impl FnOnce(&mut View)) {
    settings::update(Change::Views, |s| {
        let held = loc.and_then(|l| holder(&s.folders, l)).map(|h| key(&h));
        f(match held.and_then(|k| s.folders.get_mut(&k)) {
            Some(own) => &mut own.view,
            None => &mut s.view,
        });
    });
}

/// The widths of the columns in a pane (0 or 1), as far as the user has changed them.
pub fn widths(pane: usize) -> BTreeMap<String, i32> {
    settings::peek(|s| s.column_widths[pane.min(1)].clone())
}

/// The user has dragged the edges of these.
pub fn set_widths(pane: usize, new: impl IntoIterator<Item = (String, i32)>) {
    settings::update(Change::Views, |s| s.column_widths[pane.min(1)].extend(new));
}

/// The columns as at first: which ones and their order for all that `loc` uses, and the widths of the pane (`None`: both).
pub fn reset_columns(loc: Option<&Location>, pane: Option<usize>) {
    settings::update(Change::Views, |s| {
        (0..2).filter(|n| pane.is_none_or(|p| p == *n)).for_each(|n| s.column_widths[n].clear());
    });
    update(loc, |v| v.columns = ColumnLayout::default());
}

/// Change one option by its id.
pub fn set(loc: &Location, id: &str, value: &str) {
    update(Some(loc), |v| {
        options::set_view(id, v, value);
    });
}

thread_local! {
    /// Counts the times that the general order was chosen, which then holds in every tab.
    static CHOSEN: Cell<u64> = const { Cell::new(0) };
}

pub(crate) fn order_chosen() {
    CHOSEN.set(CHOSEN.get() + 1);
}

/// What one tab adds. A click on a column's header sorts this tab only, unless
/// the folder has options of its own, which then keep it.
#[derive(Clone, Default, Debug)]
pub struct Tab {
    sort: Option<(String, bool)>,
    chosen: u64,
}

impl Tab {
    pub fn view(&self, loc: &Location) -> View {
        let (mut v, own) = settings::peek(|s| {
            let (v, own) = in_use(s, loc);
            (v.clone(), own)
        });
        if let Some((column, descending)) = self.sort.as_ref().filter(|_| !own && self.chosen == CHOSEN.get()) {
            v.sort = column.clone();
            v.descending = *descending;
        }
        v
    }

    pub fn sort_by(&mut self, loc: &Location, column: &str, descending: bool) {
        if settings::peek(|s| in_use(s, loc).1) {
            update(Some(loc), |v| {
                v.sort = column.into();
                v.descending = descending;
            });
        } else {
            self.sort = Some((column.into(), descending));
            self.chosen = CHOSEN.get();
        }
    }
}

// ---- the window with the options of a folder ---------------------------------------------------

/// The options of a folder as rows. Changes are active at once.
pub struct Form {
    loc: Location,
    tab: Tab,
}

const COLUMN: &str = "column:";

impl Form {
    pub fn new(loc: &Location, tab: &Tab) -> Form {
        Form { loc: loc.clone(), tab: tab.clone() }
    }

    fn remote(&self) -> bool {
        self.loc.server().is_some()
    }

    fn named(loc: &Location) -> String {
        format!("“{}”", loc.name())
    }

    fn tree(loc: &Location) -> String {
        format!("{} and Its Subfolders", Self::named(loc))
    }

    /// The set that the reset buttons go back to.
    fn normal(&self) -> View {
        settings::peek(|s| if in_use(s, &self.loc).1 { s.view.clone() } else { View::default() })
    }

    fn whose(&self) -> Row {
        let (value, above) = settings::peek(|s| {
            let own = s.folders.get(&key(&self.loc));
            (own.map_or("", |o| if o.subfolders { "tree" } else { "folder" }), above(&s.folders, &self.loc))
        });
        let rest = above.map_or("All Folders".into(), |a| Self::tree(&a));
        let choices = [("", rest), ("folder", format!("Only {}", Self::named(&self.loc))), ("tree", Self::tree(&self.loc))];
        Row {
            id: "for".into(),
            page: String::new(),
            section: String::new(),
            title: "These options are for".into(),
            help: String::new(),
            kind: Shape::Choice(choices.map(|(v, l)| (v.to_string(), l)).into()),
            value: value.into(),
            changed: false,
            enabled: true,
        }
    }

    pub fn rows(&self) -> Vec<Row> {
        let ids = options::VIEW.iter().map(|id| id.to_string());
        let columns = self.tab.view(&self.loc).columns.full_order().into_iter().filter(|c| c != "name").map(|c| format!("{COLUMN}{c}"));
        std::iter::once("for".to_string()).chain(ids).chain(columns).filter_map(|id| self.row_of(&id)).collect()
    }

    pub fn row_of(&self, id: &str) -> Option<Row> {
        if id == "for" {
            return Some(self.whose());
        }
        let (now, normal) = (self.tab.view(&self.loc), self.normal());
        let Some(column) = id.strip_prefix(COLUMN) else { return options::view_row(id, &now, &normal) };
        let title = ColumnLayout::of(self.remote()).find(|(c, _)| *c == column)?.1;
        let on = now.columns.shows(column, self.remote());
        Some(Row {
            id: id.into(),
            page: String::new(),
            section: "Columns".into(),
            title: title.into(),
            help: String::new(),
            kind: Shape::Switch,
            value: on.to_string(),
            changed: on != normal.columns.shows(column, self.remote()),
            // The other views have no columns.
            enabled: now.mode == "list",
        })
    }

    /// An empty value goes back to the normal one.
    pub fn set(&mut self, id: &str, value: &str) {
        if id == "for" {
            return self.give(value);
        }
        let (mut now, normal) = (self.tab.view(&self.loc), self.normal());
        if let Some(column) = id.strip_prefix(COLUMN) {
            let on = if value.is_empty() { normal.columns.shows(column, self.remote()) } else { value == "true" };
            now.columns.set_shown(column, self.remote(), on);
        } else {
            let value = if value.is_empty() { options::of_view(id, &normal) } else { value.to_string() };
            if !options::set_view(id, &mut now, &value) {
                return;
            }
        }
        // An order that only this tab has stays with the tab, until one is chosen here.
        let order = matches!(id, "sort" | "sort-order");
        let general = !settings::peek(|s| in_use(s, &self.loc).1);
        if order && general {
            order_chosen();
        }
        update(Some(&self.loc), |v| {
            if general && !order {
                now.sort = v.sort.clone();
                now.descending = v.descending;
            }
            *v = now;
        });
    }

    fn give(&mut self, whose: &str) {
        let now = self.tab.view(&self.loc);
        settings::update(Change::Views, |s| {
            let k = key(&self.loc);
            if whose.is_empty() {
                s.folders.remove(&k);
            } else if !self.loc.path_string().is_empty() {
                s.folders.entry(k).or_insert(Own { view: now, subfolders: false }).subfolders = whose == "tree";
            }
        });
    }

    /// The button that takes away the set in use; None when that is the general one.
    pub fn back(&self) -> Option<String> {
        settings::peek(|s| {
            let held = holder(&s.folders, &self.loc)?;
            let above = above(&s.folders, &self.loc);
            Some(match above {
                _ if held != self.loc => format!("Remove the Options of {}", Self::named(&held)),
                Some(a) => format!("Use the Options of {}", Self::named(&a)),
                None => "Use the General Options".into(),
            })
        })
    }

    pub fn go_back(&self) {
        settings::update(Change::Views, |s| {
            if let Some(h) = holder(&s.folders, &self.loc) {
                s.folders.remove(&key(&h));
            }
        });
    }

    /// The question before [`Form::apply_to_all`]: what, and what is lost.
    pub fn question(&self) -> (String, String) {
        let others = settings::peek(|s| s.folders.keys().filter(|k| **k != key(&self.loc)).count());
        let lost = match others {
            0 => String::new(),
            1 => " One other folder has options of its own, and they are removed.".into(),
            n => format!(" {n} other folders have options of their own, and they are removed."),
        };
        (format!("Show All Folders Like {}?", Self::named(&self.loc)), format!("The options here become the general ones.{lost}"))
    }

    /// Make the options here the general ones, and remove all other sets.
    pub fn apply_to_all(&self) {
        let now = self.tab.view(&self.loc);
        order_chosen();
        settings::update(Change::Views, |s| {
            s.folders.clear();
            let mut columns = now.columns.clone();
            // Folders here and on servers have their own columns; this one is of one kind.
            if self.remote() {
                columns.local = s.view.columns.local.clone();
            } else {
                columns.remote = s.view.columns.remote.clone();
            }
            s.view = View { columns, ..now };
        });
    }
}

// ---- in the settings file ----------------------------------------------------------------------

fn split(kf: &KeyFile, group: &str, key: &str) -> Option<Vec<String>> {
    kf.string_list(group, key).ok()
}

pub(crate) fn read(kf: &KeyFile, group: &str) -> Option<(String, Own)> {
    let place = kf.string(group, "place").ok().filter(|p| p.contains('|'))?;
    let mut view = View::default();
    for id in options::VIEW {
        if let Ok(v) = kf.string(group, id) {
            options::set_view(id, &mut view, &v);
        }
    }
    if let Some(order) = split(kf, group, "column-order") {
        view.columns.order = order;
    }
    if let Some(shown) = split(kf, group, "columns") {
        *view.columns.list_mut(!place.starts_with("local|")) = shown;
    }
    Some((place, Own { view, subfolders: kf.boolean(group, "subfolders").unwrap_or(false) }))
}

pub(crate) fn write(kf: &KeyFile, group: &str, place: &str, own: &Own) {
    let list = |key: &str, l: &[String]| kf.set_string_list(group, key, &l.iter().map(String::as_str).collect::<Vec<_>>());
    kf.set_string(group, "place", place);
    kf.set_boolean(group, "subfolders", own.subfolders);
    for id in options::VIEW {
        kf.set_string(group, id, &options::of_view(id, &own.view));
    }
    let c = &own.view.columns;
    list("column-order", &c.order);
    list("columns", c.list(!place.starts_with("local|")));
}

// ---- groups ------------------------------------------------------------------------------------

/// Sizes by the unit of the settings, largest first: from how many units, of which power.
const SIZES: [(u64, u32); 6] = [(1, 3), (100, 2), (10, 2), (1, 2), (100, 1), (0, 0)];
/// Entries without a date, below everything.
const NO_DATE: u32 = 5000;

/// Which group each entry belongs to. A group is known by its place in the
/// list: the smaller, the higher.
pub struct Groups {
    by: Group,
    /// Oldest or smallest first, as the entries are.
    reverse: bool,
    folders_first: bool,
    binary: bool,
    /// Where each begins, newest first.
    dates: Vec<(i64, String)>,
}

impl Groups {
    pub fn new(v: &View) -> Groups {
        Groups::at(v, crate::fmt::now_secs())
    }

    fn at(v: &View, now: i64) -> Groups {
        let reverse = match (v.group, v.sort.as_str()) {
            (Group::Kind, "kind") => v.descending,
            (Group::Date, "modified") | (Group::Size, "size") => !v.descending,
            _ => false,
        };
        let dates = if v.group == Group::Date { crate::fmt::periods(now) } else { Vec::new() };
        Groups { by: v.group, reverse, folders_first: v.folders_first, binary: crate::fmt::binary_sizes(), dates }
    }

    pub fn by(&self) -> Group {
        self.by
    }

    /// Of a header too.
    pub fn place(&self, e: &FileEntry) -> u32 {
        if let Some(h) = Header::of(e) {
            return h.place;
        }
        // From 1; 0 is for folders, which stay at the top.
        let n = match self.by {
            Group::None => return 0,
            Group::Kind | Group::Size if e.is_dir => return 0,
            Group::Kind => 1 + filekind::group(&e.name, e.executable()) as u32,
            Group::Size if e.size == 0 => 1 + SIZES.len() as u32,
            Group::Size => 1 + SIZES.iter().position(|s| e.size >= self.bytes(*s)).unwrap_or(0) as u32,
            Group::Date => match e.mtime {
                None => return NO_DATE,
                Some(t) => 1 + self.dates.iter().position(|(from, _)| t >= *from).unwrap_or(0) as u32,
            },
        };
        self.turn(n)
    }

    fn turn(&self, n: u32) -> u32 {
        if self.reverse { NO_DATE - n } else { n }
    }

    fn bytes(&self, (n, power): (u64, u32)) -> u64 {
        n * if self.binary { 1024u64 } else { 1000 }.pow(power)
    }

    pub fn title(&self, place: u32) -> String {
        if place == NO_DATE {
            return "No Date".into();
        }
        if place == 0 {
            return "Folders".into();
        }
        let n = self.turn(place) as usize - 1;
        match self.by {
            Group::None => String::new(),
            Group::Kind => filekind::GROUPS[n].into(),
            Group::Date => self.dates.get(n).map(|d| d.1.clone()).unwrap_or_default(),
            Group::Size => {
                let size = |i: usize| crate::fmt::round_size(SIZES[i].0, SIZES[i].1, self.binary);
                match n {
                    0 => format!("Over {}", size(0)),
                    _ if n == SIZES.len() => "Empty".into(),
                    _ if n == SIZES.len() - 1 => format!("Under {}", size(n - 1)),
                    _ => format!("{} to {}", size(n), size(n - 1)),
                }
            }
        }
    }

    /// ".." first, then by group with its header on top, then folders if they
    /// go first. The order by a column comes after this.
    pub fn order(&self, a: &FileEntry, b: &FileEntry) -> Ordering {
        b.is_parent_row()
            .cmp(&a.is_parent_row())
            .then_with(|| self.place(a).cmp(&self.place(b)))
            .then_with(|| b.is_header().cmp(&a.is_header()))
            .then_with(|| folder_order(a.is_dir, b.is_dir, self.folders_first))
    }

    /// The headers for the entries that are shown, when no group is closed.
    pub fn headers<'a>(&self, loc: &Location, shown: impl Iterator<Item = &'a FileEntry>) -> Vec<Header> {
        if self.by == Group::None {
            return Vec::new();
        }
        let mut count: BTreeMap<u32, u32> = BTreeMap::new();
        for e in shown.filter(|e| e.is_item()) {
            *count.entry(self.place(e)).or_default() += 1;
        }
        count.into_iter().map(|(place, count)| self.header(loc, place, count)).collect()
    }

    pub fn header(&self, loc: &Location, place: u32, count: u32) -> Header {
        let title = self.title(place);
        let open = !CLOSED.with(|c| c.borrow().contains(&(key(loc), self.by, title.clone())));
        Header { place, title, count, open }
    }

    /// Close or open a group.
    pub fn toggle(&self, loc: &Location, place: u32) {
        let id = (key(loc), self.by, self.title(place));
        CLOSED.with(|c| {
            let mut c = c.borrow_mut();
            if !c.remove(&id) {
                c.insert(id);
            }
        });
    }
}

thread_local! {
    /// Closed groups, until ShellShip quits: folder, kind of groups, title.
    static CLOSED: RefCell<HashSet<(String, Group, String)>> = RefCell::default();
}

/// The row on top of a group. In a list it is an entry whose name has a "/",
/// which no file has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    pub place: u32,
    pub title: String,
    pub count: u32,
    pub open: bool,
}

impl Header {
    pub fn text(&self) -> String {
        format!("{} ({})", self.title, self.count)
    }

    pub fn entry(&self) -> FileEntry {
        FileEntry { name: format!("/{}/{}/{}/{}", self.place, self.count, u8::from(self.open), self.title), ..Default::default() }
    }

    pub fn of(e: &FileEntry) -> Option<Header> {
        let mut parts = e.name.strip_prefix('/')?.splitn(4, '/');
        let mut number = || parts.next()?.parse::<u32>().ok();
        let (place, count, open) = (number()?, number()?, number()? == 1);
        Some(Header { place, count, open, title: parts.next()?.into() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn here(p: &str) -> Location {
        Location::Local(p.into())
    }

    fn with_settings(f: impl FnOnce()) {
        let _env = settings::TEST_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let dir = shellship_core::private::new_temp_dir("shellship-views").unwrap();
        // SAFETY: tests that set this variable hold TEST_ENV.
        unsafe { std::env::set_var("SHELLSHIP_SETTINGS", dir.join("settings.ini")) };
        settings::forget();
        f();
        settings::forget();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn value(f: &Form, id: &str) -> String {
        f.row_of(id).unwrap().value
    }

    #[test]
    fn a_folder_with_its_own_options() {
        with_settings(|| {
            let tab = Tab::default();
            let (www, sub, other) = (here("/srv/www"), here("/srv/www/a/b"), here("/srv/other"));
            let mut f = Form::new(&www, &tab);
            assert_eq!((value(&f, "for"), f.back()), (String::new(), None));
            f.set("for", "folder");
            f.set("group", "kind");
            f.set("show-hidden", "false");
            f.set("column:created", "true");
            f.set("density", "compact");
            settings::forget();
            let v = tab.view(&www);
            assert_eq!((v.group, v.show_hidden, v.density, v.columns.shows("created", false)), (Group::Kind, false, Density::Compact, true));
            assert_eq!(tab.view(&Location::Local("/srv/www/".into())), v);
            assert_eq!((tab.view(&sub), tab.view(&other)), (View::default(), View::default()));
            assert!(f.row_of("group").unwrap().changed);
            // Its subfolders too.
            f.set("for", "tree");
            settings::forget();
            assert_eq!((tab.view(&sub).group, tab.view(&other).group), (Group::Kind, Group::None));
            // A change below goes to the set in use there.
            let mut below = Form::new(&sub, &tab);
            let Shape::Choice(whose) = below.row_of("for").unwrap().kind else { panic!() };
            assert_eq!(whose.iter().map(|c| c.1.as_str()).collect::<Vec<_>>(), ["“www” and Its Subfolders", "Only “b”", "“b” and Its Subfolders"]);
            below.set("group", "size");
            assert_eq!(tab.view(&www).group, Group::Size);
            assert_eq!(below.back().unwrap(), "Remove the Options of “www”");
            // The nearest set is used.
            below.set("for", "folder");
            below.set("group", "date");
            assert_eq!((tab.view(&www).group, tab.view(&sub).group), (Group::Size, Group::Date));
            assert_eq!(below.back().unwrap(), "Use the Options of “www”");
            below.go_back();
            assert_eq!(tab.view(&sub).group, Group::Size);
            // Reset is the general value.
            f.set("group", "");
            assert_eq!(tab.view(&www).group, Group::None);
            assert_eq!(f.back().unwrap(), "Use the General Options");
            f.go_back();
            settings::forget();
            assert_eq!(tab.view(&www), View::default());
        });
    }

    #[test]
    fn apply_to_all_folders() {
        with_settings(|| {
            let tab = Tab::default();
            let server = Location::decode("sftp|box|22|/srv").unwrap();
            let mut a = Form::new(&server, &tab);
            a.set("for", "tree");
            a.set("column:group", "true");
            a.set("sort", "size");
            a.set("sort-order", "descending");
            assert_eq!(a.question().1, "The options here become the general ones.");
            Form::new(&here("/x"), &tab).set("for", "folder");
            assert!(a.question().1.contains("One other folder has"));
            a.apply_to_all();
            settings::forget();
            let v = tab.view(&here("/x"));
            assert_eq!((v.sort.as_str(), v.descending), ("size", true));
            assert!(v.columns.shows("group", true) && !v.columns.shows("group", false), "columns of this kind of folder");
            assert!(settings::peek(|s| s.folders.is_empty()));
        });
    }

    #[test]
    fn a_click_on_a_header_is_for_the_tab() {
        with_settings(|| {
            let (mut one, two) = (Tab::default(), Tab::default());
            let (a, b) = (here("/a"), here("/b"));
            one.sort_by(&a, "size", true);
            assert_eq!((one.view(&b).sort, two.view(&a).sort), ("size".into(), "name".into()));
            // Another option leaves the general order alone.
            Form::new(&a, &one).set("group", "kind");
            assert_eq!((two.view(&a).sort, two.view(&a).group), ("name".into(), Group::Kind));
            // The folder keeps the order that the tab has.
            Form::new(&a, &one).set("for", "folder");
            assert_eq!(two.view(&a).sort, "size");
            one.sort_by(&a, "modified", false);
            assert_eq!((two.view(&a).sort, one.view(&b).sort), ("modified".into(), "size".into()));
            // The general order holds in every tab, also when it was chosen before.
            options::set("sort", "name").unwrap();
            assert_eq!(one.view(&b).sort, "name");
        });
    }

    fn file(name: &str, size: u64, mtime: i64) -> FileEntry {
        FileEntry { name: name.into(), size, mtime: Some(mtime), ..Default::default() }
    }

    fn listed(v: &View, now: i64, files: &[FileEntry]) -> Vec<String> {
        let g = Groups::at(v, now);
        let loc = here("/listed");
        let mut all: Vec<FileEntry> = files.to_vec();
        all.extend(g.headers(&loc, files.iter()).iter().map(Header::entry));
        all.push(FileEntry::parent_row());
        all.sort_by(|a, b| g.order(a, b).then_with(|| a.name.cmp(&b.name)));
        all.iter().map(|e| Header::of(e).map_or(e.name.clone(), |h| h.text())).collect()
    }

    #[test]
    fn groups_with_headers() {
        let folder = FileEntry { name: "src".into(), is_dir: true, mtime: Some(0), ..Default::default() };
        let now = crate::fmt::now_secs();
        let files = [file("b.png", 5, now), file("a.jpg", 2_000_000, now), folder, file("notes.txt", 0, now - 400 * 86400), file("x.unknown", 3_000_000_000, now)];
        let v = |group, sort: &str, descending| View { group, sort: sort.into(), descending, ..View::default() };
        assert_eq!(listed(&v(Group::None, "name", false), now, &files), ["..", "src", "a.jpg", "b.png", "notes.txt", "x.unknown"]);
        assert_eq!(listed(&v(Group::Kind, "name", false), now, &files),
                   ["..", "Folders (1)", "src", "Documents (1)", "notes.txt", "Images (2)", "a.jpg", "b.png", "Other Files (1)", "x.unknown"]);
        assert_eq!(listed(&v(Group::Size, "name", true), now, &files),
                   ["..", "Folders (1)", "src", "Over 1 GB (1)", "x.unknown", "1 MB to 10 MB (1)", "a.jpg", "Under 100 KB (1)", "b.png", "Empty (1)", "notes.txt"]);
        // Smallest first, as the files are; folders stay at the top.
        assert_eq!(listed(&v(Group::Size, "size", false), now, &files)[..5], ["..", "Folders (1)", "src", "Empty (1)", "notes.txt"]);
        let dates = listed(&v(Group::Date, "name", false), now, &files);
        assert_eq!(dates[..2], ["..", "Today (3)"]);
        assert_eq!(dates[dates.len() - 2..], ["1970 (1)", "src"]);
        assert_eq!(listed(&v(Group::Date, "modified", false), now, &files)[1], "1970 (1)");
        let nothing = FileEntry { mtime: None, ..file("odd", 1, 0) };
        for ascending in [false, true] {
            assert_eq!(listed(&v(Group::Date, "modified", !ascending), now, &[nothing.clone(), file("a", 1, now)]).last().unwrap(), "odd");
        }
    }

    #[test]
    fn a_closed_group_stays_closed() {
        let g = Groups::at(&View { group: Group::Kind, ..View::default() }, 0);
        let (loc, e) = (here("/closing"), file("a.png", 1, 0));
        let open = |loc: &Location| g.headers(loc, std::iter::once(&e))[0].open;
        assert!(open(&loc));
        g.toggle(&loc, g.place(&e));
        assert!(!open(&loc) && open(&here("/elsewhere")));
        let h = g.headers(&loc, std::iter::once(&e)).remove(0);
        assert_eq!(Header::of(&h.entry()), Some(h.clone()));
        assert!(h.entry().is_header() && !e.is_header() && Header::of(&e).is_none());
        g.toggle(&loc, h.place);
        assert!(open(&loc));
    }
}
