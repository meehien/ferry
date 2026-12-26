//! Get Info: the size, the dates, and the owner and permissions, which can be
//! changed for all selected items and for what is in their folders.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use shellship_model::exec::spawn_local;
use shellship_model::fmt;
use shellship_model::properties::{self, COLUMNS, Form, MODE_HELP, ROWS, Sheet as Properties};
use shellship_model::vfs::{FileEntry, Location};

use crate::app::{SHEETS, app};
use crate::{Front, desktop, for_gtk, front, qt};
use crate::sheet::{At, Row, RowKind, Sheet, View, btn};
use crate::draw::{Cell as Tick, Form as Layout};

struct Window {
    title: String,
    facts: Vec<(&'static str, String)>,
    size: RefCell<String>,
    /// What can be changed, once it is known; or why nothing can be.
    found: RefCell<Option<Result<Rc<Properties>, String>>>,
    form: RefCell<Form>,
    applying: Cell<bool>,
    /// They have a Unix owner and permissions.
    rights: Cell<bool>,
}

pub fn open() {
    let t = app().tab();
    let (dir, entries) = (t.loc(), t.chosen());
    // Nothing selected: the folder itself.
    let own = entries.is_empty();
    let title = match entries.as_slice() {
        [] => dir.name(),
        [one] => one.name.clone(),
        many => format!("{} items", many.len()),
    };
    let mut facts = vec![("Where", if own { dir.parent().map(|p| p.display()).unwrap_or_default() } else { dir.display() })];
    if let [one] = entries.as_slice() {
        facts.push(("Kind", crate::list::kind_of(one, Some(&dir))));
        facts.extend([("Modified", one.mtime), ("Created", one.created), ("Accessed", one.accessed)].into_iter().filter(|(_, t)| t.is_some()).map(|(n, t)| (n, fmt::time(t))));
    }
    let w = Rc::new(Window { title, facts, size: RefCell::new("Counting…".into()), found: RefCell::default(), form: RefCell::default(), applying: Cell::new(false), rights: Cell::new(false) });
    super::show(w.clone(), "");
    if front() == Front::Gtk {
        // It keeps the height that it has before the owner and the permissions are known.
        app().render();
    }
    w.load(dir, entries);
}

impl Window {
    fn load(self: Rc<Self>, dir: Location, entries: Vec<FileEntry>) {
        let items: Vec<(Location, bool, u64)> = if entries.is_empty() { vec![(dir.clone(), true, 0)] } else { entries.iter().map(|e| (dir.join(&e.name), e.is_dir, e.size)).collect() };
        let me = self.clone();
        spawn_local(async move {
            let total = shellship_model::fileops::total_size(items).await;
            me.size.replace(total.map_or_else(|| "Unknown (the server has no du)".into(), |t| format!("{} ({t} bytes)", fmt::human_size(t))));
            app().change(SHEETS);
        });
        if cfg!(windows) && dir.server().is_none() {
            // No Unix owner and permissions there.
            return;
        }
        self.rights.set(true);
        app().change(SHEETS);
        spawn_local(async move {
            let found = Properties::load(&dir, &entries).await;
            self.found.replace(Some(found.map(Rc::new)));
            app().change(SHEETS);
        });
    }

    fn properties(&self) -> Option<Rc<Properties>> {
        self.found.borrow().as_ref()?.as_ref().ok().cloned()
    }

    fn apply(self: Rc<Self>) {
        let Some(p) = self.properties() else { return };
        let form = self.form.borrow().clone();
        self.applying.set(true);
        app().change(SHEETS);
        spawn_local(async move {
            let result = p.apply(&form).await;
            self.applying.set(false);
            let errors = match result {
                Ok(None) => {
                    app().toast("The change runs in the transfers");
                    Vec::new()
                }
                Ok(Some(errors)) => errors,
                Err(e) => vec![e],
            };
            app().tab().browser.reload();
            if errors.is_empty() {
                app().sheets.close_this(&self);
            } else {
                super::small::errors(&errors);
            }
            app().change(SHEETS);
        });
    }
}

fn tick(label: &str, on: bool, part: bool, tip: &str) -> Tick {
    Tick { label: label.into(), on, part, tip: tip.into(), enabled: true }
}

/// The boxes of the permissions, with the heads of their columns.
fn grid(v: &properties::View) -> Vec<Row> {
    let mut head = Row::new(RowKind::Cells, "head", "");
    head.cells = COLUMNS.iter().map(|c| tick(c, false, false, "")).chain([tick("", false, false, "")]).collect();
    let mut rows = vec![head];
    for (who, bits, special, meaning) in ROWS {
        let mut r = Row::new(RowKind::Cells, who, who);
        r.cells = bits
            .iter()
            .enumerate()
            .map(|(i, bit)| {
                let (label, tip) = if i == 3 { (special, meaning) } else { (COLUMNS[i], "") };
                tick(label, v.cells[*bit] == properties::Cell::On, v.cells[*bit] == properties::Cell::Mixed, tip)
            })
            .collect();
        rows.push(r);
    }
    rows
}

impl Sheet for Window {
    fn size(&self) -> &'static str {
        "info"
    }

    fn view(&self) -> View {
        let mut rows: Vec<Row> = self.facts.iter().map(|(title, v)| Row::new(RowKind::Value, "", title).value(v.as_str())).collect();
        rows.push(Row::new(RowKind::Value, "", "Size").value(self.size.borrow().as_str()));
        let mut right = vec![btn("close", "Close")];
        let mut apply = btn("apply", "Apply").primary().when(false);
        let (mut status, mut bad) = (String::new(), false);
        match &*self.found.borrow() {
            None => {
                // Only Qt says it in words, see `busy`.
                if qt() && self.rights.get() {
                    status = "Reading the permissions…".into();
                }
            }
            Some(Err(e)) => (status, bad) = (e.clone(), true),
            Some(Ok(p)) => {
                let f = self.form.borrow();
                let v = p.view(&f);
                let now = |s: &str| if s.is_empty() { "Different or unknown".to_string() } else { s.to_string() };
                let names = |all: Vec<String>| all.into_iter().map(|n| (n.clone(), n)).collect::<Vec<_>>();
                rows.push(Row::heading("Owner"));
                for (id, title, value, hint, all) in [("user", "User", &f.user, now(&p.user), p.users()), ("group", "Group", &f.group, now(&p.group), p.groups())] {
                    rows.push(Row::new(if all.is_empty() { RowKind::Text } else { RowKind::Combo }, id, title).value(value.as_str()).hint(&hint).choices(names(all)));
                }
                rows.push(Row::heading("Permissions"));
                rows.extend(grid(&v));
                // Below the boxes, whose result it is. The same letters as in a terminal, if it is what one shows.
                let numbers = v.preview.starts_with('0');
                rows.push(match front() {
                    Front::Desktop => Row::new(RowKind::Example, "result", "Result").value(v.preview.as_str()),
                    _ if numbers => Row::new(for_gtk(RowKind::Note, RowKind::Example), "result", "").value(v.preview.as_str()),
                    Front::Gtk => Row::new(RowKind::Note, "result", &v.preview),
                    Front::Qt => Row::new(RowKind::Value, "result", "").value(v.preview.as_str()),
                });
                // GTK: what is to be said about it stands there, too.
                let gtk = front() == Front::Gtk;
                if gtk {
                    let mut said = Row::new(RowKind::Note, "", v.problem.as_deref().or(v.warning).unwrap_or_default());
                    (said.bad, said.warns) = (v.problem.is_some(), v.problem.is_none() && v.warning.is_some());
                    rows.push(said);
                }
                rows.push(Row::new(RowKind::Text, "mode", "Change").value(f.mode.as_str()).hint("No change").help(MODE_HELP));
                if p.has_folder() {
                    rows.push(Row::new(RowKind::Switch, "enclosed", "Apply to enclosed items").on(f.enclosed));
                    if f.enclosed {
                        let hint = |h: &str| if h.is_empty() { "No change".to_string() } else { h.to_string() };
                        rows.push(Row::new(RowKind::Text, "files", "Files inside").value(f.files.as_str()).hint(&hint(&v.files_hint)));
                        rows.push(Row::new(RowKind::Text, "folders", "Folders inside").value(f.folders.as_str()).hint(&hint(&v.folders_hint)));
                    }
                }
                (status, bad) = match (&v.problem, v.warning) {
                    _ if gtk => Default::default(),
                    (Some(p), _) => (p.clone(), true),
                    (None, Some(w)) => (w.into(), false),
                    _ => Default::default(),
                };
                apply = apply.when(v.changes && v.problem.is_none() && !self.applying.get());
                if !qt() {
                    right.push(apply.clone());
                }
            }
        }
        // It has its place there from the start.
        if qt() {
            right.push(apply);
        }
        // GTK's window is as high as the facts, without a line for the reading; Qt's says it in words.
        let busy = desktop() && self.rights.get() && self.found.borrow().is_none() || !qt() && self.applying.get();
        View { title: self.title.clone(), form: qt().then_some(Layout::Groups), rows, status, bad, busy, right, ..View::default() }
    }

    fn set(self: Rc<Self>, id: &str, value: &str) {
        {
            let mut f = self.form.borrow_mut();
            match id {
                "user" => f.user = value.into(),
                "group" => f.group = value.into(),
                "mode" => f.mode = value.into(),
                "files" => f.files = value.into(),
                "folders" => f.folders = value.into(),
                "enclosed" => f.enclosed = value == "true",
                _ => {}
            }
        }
        app().change(SHEETS);
    }
    fn typed(self: Rc<Self>, id: &str, value: &str) {
        self.set(id, value);
    }

    fn press(self: Rc<Self>, id: &str, button: &str, _at: At) {
        let bit = ROWS.iter().find(|r| r.0 == id).zip(button.parse::<usize>().ok()).and_then(|(r, i)| r.1.get(i));
        if let (Some(bit), Some(p)) = (bit, self.properties()) {
            let mode = p.click(&self.form.borrow().mode, *bit);
            self.set("mode", &mode);
        }
    }

    fn button(self: Rc<Self>, id: &str, _at: At) {
        match id {
            "apply" => self.apply(),
            _ => app().sheets.close_this(&self),
        }
    }
}
