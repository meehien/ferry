//! Connect to Server: the saved connections at the side, the one that is
//! edited beside them.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use shellship_model::exec::spawn_local;
use shellship_model::settings;
use shellship_model::sites::{self, Editor, Saved, Site};
use shellship_model::vfs::Location;
use shellship_model::{conn, siteimport};

use crate::app::{SHEETS, SIDE, app};
use crate::menus::Item;
use crate::sheet::{At, Row, Sheet, Side, View, btn, sign};
use crate::sheets::ask::sure;

struct Window {
    editor: RefCell<Editor>,
    search: RefCell<String>,
    /// What is wrong, or what an import did.
    said: RefCell<(String, bool)>,
    may_go: Cell<bool>,
}

/// `label`: the connection to show, instead of a new one.
pub fn open(label: Option<&str>) {
    let mut editor = Editor::default();
    editor.show(label);
    super::show(Rc::new(Window { editor: RefCell::new(editor), search: RefCell::default(), said: RefCell::default(), may_go: Cell::new(false) }), "host");
}

/// Before a connection is deleted, unless the settings say otherwise.
pub async fn may_remove(name: &str, text: &str) -> bool {
    !settings::peek(|s| s.confirm_remove) || sure(&format!("Delete “{name}”?"), text, btn("delete", "Delete").danger()).await
}

impl Window {
    /// The list, a heading or a connection in each place.
    fn list(&self) -> Vec<Result<Site, String>> {
        let words: Vec<String> = self.search.borrow().split_whitespace().map(str::to_lowercase).collect();
        let mut group = String::new();
        let mut out = Vec::new();
        for s in sites::all().into_iter().filter(|s| s.matches(&words)) {
            if s.group != group {
                group.clone_from(&s.group);
                out.push(Err(s.group.clone()));
            }
            out.push(Ok(s));
        }
        if out.is_empty() {
            out.push(Err(if words.is_empty() { "No connections yet" } else { "Nothing found" }.into()));
        }
        out
    }

    fn label_of(&self, n: usize) -> Option<String> {
        self.list().into_iter().nth(n)?.ok().map(|s| s.label)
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
                if done.closed {
                    let a = app();
                    conn::disconnect(&done.server);
                    a.tabs().iter().filter(|t| t.loc().server() == Some(&done.server)).for_each(|t| t.browser.reload());
                }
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
            app().toast(&format!("Saved {}", sites::title(&done.server)));
            app().change(SHEETS | SIDE);
        }
    }

    fn connect(self: &Rc<Self>) {
        let Some(done) = self.keep(false) else { return };
        app().sheets.close_this(self);
        // The other pane first: the server's tab is the one to work in.
        if let Some(folder) = done.local_folder {
            let (pane, to) = (app().other(), Location::Local(folder));
            let t = pane.tab();
            if t.loc().server().is_none() { t.browser.navigate(to) } else { drop(pane.open(to)) }
        }
        app().pane().open(Location::Remote { server: done.server, path: String::new() });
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
            let Some(file) = crate::files::choose("Import Connections", folder).await else { return };
            self.said.replace(match siteimport::import(&file) {
                Ok(text) => (text, false),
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
        let side = self.list().into_iter().map(|s| match s {
            Err(group) => Side { title: group.into(), header: true, ..Side::default() },
            Ok(s) => Side {
                title: s.title.as_str().into(),
                detail: if s.title == s.label { "" } else { s.label.as_str() }.into(),
                icon: "server".into(),
                coloured: !s.colour.is_empty(),
                colour: crate::list::tag_colour(&s.colour),
                on: shown.as_ref() == Some(&s.label),
                sign: if conn::peek(&s.server).is_some() { "connect" } else { "" }.into(),
                tip: s.note.into(),
                ..Side::default()
            },
        });
        let (status, bad) = self.said.borrow().clone();
        View {
            resets: true,
            title: "Connect to Server".into(),
            side: Some(side.collect()),
            side_width: 34.0,
            side_find: Some(("Search connections".into(), self.search.borrow().clone())),
            side_buttons: vec![btn("new", "New").icon("add"), btn("import", "Import…")],
            heading: d.title(),
            rows: Row::options(&d.rows()),
            status,
            bad,
            left: vec![sign("remove", "trash", "Delete").when(d.saved()), sign("copy", "copy", "Duplicate")],
            right: vec![btn("close", "Close"), btn("save", "Save").when(d.changed()), btn("connect", "Connect").primary()],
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
    fn reset(self: Rc<Self>, id: &str) {
        self.set(id, "");
    }
    fn press(self: Rc<Self>, id: &str, button: &str, _at: At) {
        let (row, me, id) = (self.editor.borrow_mut().draft().row_of(id), self.clone(), id.to_string());
        super::press(row, button, move |v| me.set(&id, v));
    }

    fn side(self: Rc<Self>, n: usize) {
        if let Some(label) = self.label_of(n) {
            self.editor.borrow_mut().show(Some(&label));
            self.said.take();
            app().change(SHEETS);
        }
    }
    fn side_open(self: Rc<Self>, n: usize) {
        if self.label_of(n).is_some() {
            self.connect();
        }
    }
    fn side_menu(self: Rc<Self>, n: usize) -> Vec<Item> {
        if self.label_of(n).is_none() {
            return Vec::new();
        }
        self.clone().side(n);
        let saved = self.editor.borrow_mut().draft().saved();
        let item = |id: &'static str, label: &str| {
            let me = self.clone();
            Item::new(label, move || me.clone().button(id, (0.0, 0.0)))
        };
        vec![item("connect", "Connect"), Item::line(), item("copy", "Duplicate"), item("remove", "Delete…").when(saved)]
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
                if shellship_model::places::home().join(".putty/sessions").is_dir() {
                    m.push(Item::new("From PuTTY’s Sessions Folder…", move || b.clone().import(true)));
                }
                app().menus.open(m, at, 0.0, 0.0);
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
            if sure("Discard changes?", "Changes to a connection are not saved.", btn("discard", "Discard").danger()).await {
                self.may_go.set(true);
                app().sheets.close_this(&self);
            }
        });
        false
    }
}
