//! Connect to Server, a small window with what is needed to get there; and
//! all connections, with the one that is edited beside them.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use shellship_model::conn::Status;
use shellship_model::exec::spawn_local;
use shellship_model::settings;
use shellship_model::sites::{self, Editor, Line, Saved};
use shellship_model::vfs::Location;
use shellship_model::{conn, siteimport};

use crate::app::{SHEETS, SIDE, app};
use crate::{Front, front, qt};
use crate::menu::Item;
use crate::system::system;
use crate::draw::{Fold, Stand};
use crate::sheet::{At, Row, Sheet, Side, View, btn, sign};
use crate::sheets::ask::{Ask, ask, sure};

struct Window {
    editor: RefCell<Editor>,
    search: RefCell<String>,
    /// What is wrong, or what an import did.
    said: RefCell<(String, bool)>,
    may_go: Cell<bool>,
}

/// `label`: the connection to show, instead of a new one.
pub fn open(label: Option<&str>) {
    thread_local! { static LAST: RefCell<Weak<Window>> = const { RefCell::new(Weak::new()) }; }
    // What is not saved yet stays in the window that is there.
    if let Some(w) = LAST.with_borrow(Weak::upgrade).filter(|_| app().sheets.raise("connection")) {
        if label.is_some() {
            w.editor.borrow_mut().show(label);
        }
        return app().change(SHEETS);
    }
    let mut editor = Editor::default();
    editor.show(label);
    LAST.set(Rc::downgrade(&open_with(editor)));
}

fn open_with(editor: Editor) -> Rc<Window> {
    let w = Rc::new(Window { editor: RefCell::new(editor), search: RefCell::default(), said: RefCell::default(), may_go: Cell::new(false) });
    super::show(w.clone(), "host");
    w
}

/// The folders of a server were shown with other settings: connect again.
fn again(done: &Saved) {
    if done.closed {
        conn::disconnect(&done.server);
        app().tabs().iter().filter(|t| t.loc().server() == Some(&done.server)).for_each(|t| t.browser.reload());
    }
}

/// Open the server of a connection.
fn go(done: Saved) {
    // The other pane first: the server's tab is the one to work in.
    if let Some(folder) = done.local_folder {
        let (pane, to) = (app().other(), Location::Local(folder));
        let t = pane.tab();
        if t.loc().server().is_none() { t.browser.navigate(to) } else { drop(pane.open(to)) }
    }
    app().pane().open(Location::Remote { server: done.server, path: String::new() });
}

// ---- Connect to Server ---------------------------------------------------------------------------

#[derive(Default)]
struct Quick {
    editor: RefCell<Editor>,
    wrong: RefCell<String>,
}

pub fn quick() {
    super::show(Rc::<Quick>::default(), "host");
}

impl Sheet for Quick {
    fn size(&self) -> &'static str {
        "answer"
    }
    fn stand(&self) -> Option<Stand> {
        Some(Stand::Choice)
    }
    fn view(&self) -> View {
        View {
            title: "Connect to Server".into(),
            // GTK: each form can go back to a default.
            resets: front() == Front::Gtk,
            rows: Row::options(&self.editor.borrow_mut().draft().quick_rows()),
            status: self.wrong.borrow().clone(),
            bad: true,
            left: vec![btn("more", "More Options…").pictured("configure")],
            right: vec![btn("close", "Cancel"), btn("connect", "Connect").primary().pictured("network-connect")],
            ..View::default()
        }
    }
    fn set(self: Rc<Self>, id: &str, value: &str) {
        self.editor.borrow_mut().draft().set(id, value);
        self.wrong.take();
        app().change(SHEETS);
    }
    fn typed(self: Rc<Self>, id: &str, value: &str) {
        self.set(id, value);
    }
    fn press(self: Rc<Self>, id: &str, button: &str, at: At) {
        let (row, me, id) = (self.editor.borrow_mut().draft().row_of(id), self.clone(), id.to_string());
        super::press(row, button, at, move |v| me.clone().set(&id, v));
    }
    fn button(self: Rc<Self>, id: &str, _at: At) {
        if id != "connect" {
            app().sheets.close_this(&self);
            if id == "more" {
                // With what was typed here.
                open_with(self.editor.take());
            }
            return;
        }
        let done = self.editor.borrow_mut().save(false);
        match done {
            Ok(done) => {
                app().sheets.close_this(&self);
                again(&done);
                go(done);
            }
            Err(p) => {
                self.wrong.replace(p.text);
                if let Some(o) = app().sheets.of(&self) {
                    o.focus(p.id);
                }
                app().change(SHEETS);
            }
        }
    }
}

// ---- all connections -------------------------------------------------------------------------------

fn putty_sessions() -> std::path::PathBuf {
    shellship_model::places::home().join(".putty/sessions")
}

/// Before a connection is deleted, unless the settings say otherwise.
pub async fn may_remove(name: &str, text: &str) -> bool {
    !settings::peek(|s| s.confirm_remove) || sure(("Delete Connection", "warning"), &format!("Delete “{name}”?"), text, btn("delete", "Delete").danger()).await
}

impl Window {
    fn line_of(&self, n: usize) -> Option<Line> {
        sites::lines(&self.search.borrow()).into_iter().nth(n)
    }

    fn label_of(&self, n: usize) -> Option<String> {
        self.line_of(n)?.site.map(|s| s.label)
    }

    fn focus(self: &Rc<Self>, id: &str) {
        if let Some(o) = app().sheets.of(self) {
            o.focus(id);
        }
    }

    fn edit(self: &Rc<Self>, label: Option<&str>) {
        self.editor.borrow_mut().show(label);
        self.said.take();
        self.focus("host");
    }

    /// Keep the values; None: something is wrong, and shown.
    fn keep(self: &Rc<Self>, list: bool) -> Option<Saved> {
        let done = self.editor.borrow_mut().save(list);
        match done {
            Ok(done) => {
                again(&done);
                Some(done)
            }
            Err(p) => {
                self.said.replace((p.text, true));
                self.focus(p.id);
                None
            }
        }
    }

    fn save(self: &Rc<Self>) {
        if self.editor.borrow_mut().draft().changed()
            && let Some(done) = self.keep(true)
        {
            self.said.take();
            // In Qt the window shows it by itself.
            if !qt() {
                app().toast(&format!("Saved {}", sites::title(&done.server)));
            }
            app().change(SHEETS | SIDE);
        }
    }

    fn connect(self: &Rc<Self>) {
        let Some(done) = self.keep(false) else { return };
        app().sheets.close_this(self);
        go(done);
    }

    fn remove(self: Rc<Self>) {
        spawn_local(async move {
            let title = self.editor.borrow_mut().draft().title();
            if may_remove(&title, "Its settings are deleted. Files on the server stay as they are.").await {
                self.editor.borrow_mut().remove();
                app().change(SHEETS | SIDE);
            }
        });
    }

    fn import(self: Rc<Self>, folder: bool) {
        spawn_local(async move {
            let sessions = putty_sessions();
            let Some(file) = system().choose("Import Connections", folder, Some(&*sessions).filter(|d| folder && d.is_dir())).await else { return };
            self.said.replace(match siteimport::import(&file) {
                // Qt's version shows it as it shows what is wrong.
                Ok(text) => (text, qt()),
                Err(text) => (text, true),
            });
            app().change(SHEETS | SIDE);
        });
    }
}

impl Sheet for Window {
    fn size(&self) -> &'static str {
        "connection"
    }

    fn view(&self) -> View {
        let mut e = self.editor.borrow_mut();
        let d = e.draft();
        let shown = d.label().map(String::from);
        let search = self.search.borrow().clone();
        let mut side: Vec<Side> = sites::lines(&search)
            .into_iter()
            .map(|l| {
                let row = Side { title: l.title, depth: l.depth as i32, ..Side::blank() };
                let Some(s) = l.site else { return Side { fold: if l.open { Fold::Open } else { Fold::Closed }, ..row } };
                let is = conn::status(&s.server);
                Side {
                    icon: s.sign.icon.clone(),
                    colour: crate::bars::tint(&s.sign),
                    on: shown.as_ref() == Some(&s.label),
                    sign: if is == Status::Online { "connect" } else { "" }.into(),
                    connecting: is == Status::Connecting,
                    pinned: s.pinned,
                    tip: sites::tip(&s),
                    ..row
                }
            })
            .collect();
        if side.is_empty() {
            side.push(Side { title: if search.trim().is_empty() { "No connections yet" } else { "Nothing found" }.into(), header: true, ..Side::blank() });
        }
        let (status, bad) = self.said.borrow().clone();
        View {
            resets: true,
            title: "Connections".into(),
            side: Some(side),
            // In letters; those of Qt's lists stand closer.
            side_width: if qt() { 32.0 } else { 34.0 },
            side_tree: true,
            side_find: Some(("Search connections".into(), search)),
            // GTK: a title bar has pictures.
            side_buttons: if front() == Front::Gtk {
                vec![sign("new", "add", "New Connection"), sign("import", "document-open-symbolic", "Import from WinSCP, PuTTY or FileZilla…")]
            } else {
                vec![btn("new", "New").icon("add").pictured("list-add"), btn("import", if qt() { "Import" } else { "Import…" }).pictured("document-import").opens()]
            },
            heading: d.title(),
            rows: Row::options(&d.rows()),
            status,
            bad,
            left: vec![sign("remove", "trash", "Delete").worded("edit-delete").when(d.saved()), sign("copy", "copy", "Duplicate").worded("edit-copy").when(d.can_be_copied())],
            right: vec![btn("close", "Close"), btn("save", "Save").pictured("document-save").when(d.changed()), btn("connect", "Connect").primary().pictured("network-connect")],
            ..View::default()
        }
    }

    fn set(self: Rc<Self>, id: &str, value: &str) {
        self.editor.borrow_mut().draft().set(id, value);
        self.said.take();
        app().change(SHEETS);
    }
    fn typed(self: Rc<Self>, id: &str, value: &str) {
        self.set(id, value);
    }
    fn press(self: Rc<Self>, id: &str, button: &str, at: At) {
        let (row, me, id) = (self.editor.borrow_mut().draft().row_of(id), self.clone(), id.to_string());
        super::press(row, button, at, move |v| me.clone().set(&id, v));
    }

    fn side(self: Rc<Self>, n: usize) {
        let Some(l) = self.line_of(n) else { return };
        match l.site {
            Some(s) => {
                self.editor.borrow_mut().show(Some(&s.label));
                self.said.take();
            }
            // A search shows them all.
            None if self.search.borrow().trim().is_empty() => sites::fold(&l.group, l.open),
            None => {}
        }
        app().change(SHEETS);
    }
    fn side_open(self: Rc<Self>, n: usize) {
        if self.label_of(n).is_some() {
            self.connect();
        }
    }
    fn side_menu(self: Rc<Self>, n: usize) -> Vec<Item> {
        let Some(site) = self.line_of(n).and_then(|l| l.site) else { return Vec::new() };
        self.clone().side(n);
        let saved = self.editor.borrow_mut().draft().saved();
        let item = |id: &'static str, label: &str, icon: &str| {
            let me = self.clone();
            Item::new(label, move || me.clone().button(id, (0.0, 0.0))).pictured(icon)
        };
        let me = self.clone();
        let pin = Item::new(if site.pinned { "Unpin From Menu" } else { "Pin to Menu" }, move || {
            me.editor.borrow_mut().pin(&site.server, !site.pinned);
            app().change(SHEETS | SIDE);
        })
        .pictured(if site.pinned { "window-unpin" } else { "window-pin" });
        vec![
            item("connect", "Connect", "network-connect"),
            pin,
            Item::line(),
            item("copy", "Duplicate", "edit-copy"),
            item("remove", "Delete…", "edit-delete").when(saved),
        ]
    }
    fn side_find(self: Rc<Self>, text: &str) {
        self.search.replace(text.into());
        app().change(SHEETS);
    }

    fn button(self: Rc<Self>, id: &str, at: At) {
        match id {
            "new" => self.edit(None),
            "import" => {
                let (a, b) = (self.clone(), self.clone());
                let mut m = vec![Item::new("From a File of WinSCP, PuTTY or FileZilla…", move || a.clone().import(false))];
                if putty_sessions().is_dir() {
                    m.push(Item::new("From PuTTY’s Sessions Folder…", move || b.clone().import(true)));
                }
                crate::menu::open(m, at, 0.0, 0.0);
            }
            "remove" => self.remove(),
            "copy" => {
                self.editor.borrow_mut().duplicate();
                self.said.take();
                self.focus("host");
            }
            "save" => self.save(),
            "connect" => self.connect(),
            _ => {
                if self.clone().may_close() {
                    app().sheets.close_this(&self);
                }
            }
        }
    }

    fn key(self: Rc<Self>, keys: &str) -> bool {
        let mine = keys == "Ctrl+S";
        if mine {
            self.save();
        }
        mine
    }

    fn may_close(self: Rc<Self>) -> bool {
        if self.may_go.get() || self.editor.borrow().unsaved() == 0 {
            return true;
        }
        spawn_local(async move {
            let stay = btn("cancel", "Keep Editing");
            let q = Ask::new("Discard changes?", "Changes to a connection are not saved.", vec![stay, btn("discard", "Discard").danger()]);
            if ask(q.within("Discard Changes", "question").short().calm()).await.is_some_and(|a| a.button == "discard") {
                self.may_go.set(true);
                app().sheets.close_this(&self);
            }
        });
        false
    }
}
