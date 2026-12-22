//! Rows for the options that shellship-model describes (options.rs): the control,
//! the present value, and a reset button when it differs from the default.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use shellship_model::options::{self, Row, Shape};
use gtk::glib;

use crate::settings;

type Display = Rc<dyn Fn(&Row)>;

struct Shown {
    id: String,
    /// The option of this server, instead of the general one.
    server: Option<String>,
    row: glib::WeakRef<gtk::Widget>,
    display: Display,
}

/// The option rows of one Settings window. They follow every change, from
/// here, the menus or an import.
#[derive(Clone)]
pub struct Rows {
    shown: Rc<RefCell<Vec<Shown>>>,
    /// Shows why a change did not work.
    toast: Rc<dyn Fn(&str)>,
    /// The folders of a server have to be read again.
    reload: Rc<dyn Fn(&str)>,
}

fn read(id: &str, server: Option<&str>) -> Option<Row> {
    match server {
        Some(s) => options::server_rows(s).into_iter().find(|r| r.id == id),
        None => options::row_of(id),
    }
}

impl Rows {
    pub fn new(window: &adw::Dialog, toast: impl Fn(&str) + 'static, reload: impl Fn(&str) + 'static) -> Rows {
        let rows = Rows { shown: Rc::default(), toast: Rc::new(toast), reload: Rc::new(reload) };
        let (weak, all) = (window.downgrade(), rows.clone());
        settings::listen(move |_| {
            if weak.upgrade().is_none() {
                return false;
            }
            all.refresh();
            true
        });
        rows
    }

    fn refresh(&self) {
        self.shown.borrow_mut().retain(|s| s.row.upgrade().is_some());
        // Nothing borrowed while widgets change.
        let now: Vec<(String, Option<String>, Display)> = self.shown.borrow().iter().map(|s| (s.id.clone(), s.server.clone(), s.display.clone())).collect();
        for (id, server, display) in now {
            if let Some(r) = read(&id, server.as_deref()) {
                display(&r);
            }
        }
    }

    /// Groups of rows, one per section; `name` makes the title of a group.
    pub fn groups(&self, rows: &[Row], name: impl Fn(&Row) -> String) -> Vec<adw::PreferencesGroup> {
        let mut groups: Vec<adw::PreferencesGroup> = Vec::new();
        let mut last = String::new();
        for r in rows {
            let title = name(r);
            if groups.is_empty() || title != last {
                groups.push(adw::PreferencesGroup::builder().title(glib::markup_escape_text(&title)).build());
                last = title;
            }
            groups[groups.len() - 1].add(&self.row(r, None));
        }
        groups
    }

    pub fn row(&self, r: &Row, server: Option<&str>) -> gtk::Widget {
        // True while the widget is set from the settings, so that it does not write them back.
        let syncing = Rc::new(Cell::new(false));
        let set: Rc<dyn Fn(&str)> = {
            let (syncing, toast, reload) = (syncing.clone(), self.toast.clone(), self.reload.clone());
            let (id, server) = (r.id.clone(), server.map(String::from));
            Rc::new(move |value| {
                if syncing.get() {
                    return;
                }
                let done = match &server {
                    Some(s) => options::set_for_server(s, &id, value),
                    None => options::set(&id, value).map(|()| false),
                };
                match (done, &server) {
                    (Ok(true), Some(s)) => reload(s),
                    (Err(e), _) => toast(&e),
                    _ => {}
                }
            })
        };
        let (row, show) = control(r, set);
        let reset = gtk::Button::builder().icon_name("edit-undo-symbolic").tooltip_text("Reset to the default").valign(gtk::Align::Center).css_classes(["flat", "circular"]).build();
        let (id, own, toast, reload) = (r.id.clone(), server.map(String::from), self.toast.clone(), self.reload.clone());
        reset.connect_clicked(move |_| {
            let done = match &own {
                Some(s) => options::set_for_server(s, &id, ""),
                None => options::reset(&id).map(|()| false),
            };
            match (done, &own) {
                (Ok(true), Some(s)) => reload(s),
                (Err(e), _) => toast(&e),
                _ => {}
            }
        });
        row.add_suffix(&reset);
        let weak = row.downgrade();
        let display: Display = Rc::new(move |r: &Row| {
            let Some(row) = weak.upgrade() else { return };
            syncing.set(true);
            show(r);
            row.set_sensitive(r.enabled);
            // It keeps its place, so that nothing moves when it appears.
            reset.set_opacity(if r.changed { 1.0 } else { 0.0 });
            reset.set_sensitive(r.changed);
            syncing.set(false);
        });
        display(r);
        let widget: gtk::Widget = row.upcast();
        self.shown.borrow_mut().push(Shown { id: r.id.clone(), server: server.map(String::from), row: widget.downgrade(), display });
        widget
    }
}

fn labels(all: &[(String, String)]) -> gtk::StringList {
    gtk::StringList::new(&all.iter().map(|(_, l)| l.as_str()).collect::<Vec<_>>())
}

/// The row with its control, and what shows a value in it. Everything the
/// second part holds is weak: the row owns its handlers.
fn control(r: &Row, set: Rc<dyn Fn(&str)>) -> (adw::ActionRow, Box<dyn Fn(&Row)>) {
    let title = glib::markup_escape_text(&r.title);
    let help = glib::markup_escape_text(&r.help);
    match &r.kind {
        Shape::Switch => {
            let row = adw::SwitchRow::builder().title(title).subtitle(help).build();
            row.connect_active_notify(move |r| set(if r.is_active() { "true" } else { "false" }));
            let weak = row.downgrade();
            (row.upcast(), Box::new(move |r| if let Some(w) = weak.upgrade() { w.set_active(r.value == "true") }))
        }
        Shape::Choice(_) | Shape::Colour => {
            let choices: Rc<RefCell<Vec<(String, String)>>> = Rc::default();
            let row = adw::ComboRow::builder().title(title).subtitle(help).build();
            let all = choices.clone();
            row.connect_selected_notify(move |r| {
                let value = all.borrow().get(r.selected() as usize).map(|(v, _)| v.clone());
                if let Some(v) = value {
                    set(&v);
                }
            });
            let weak = row.downgrade();
            (row.upcast(), Box::new(move |r| {
                let (Some(w), Shape::Choice(new)) = (weak.upgrade(), &r.kind) else { return };
                if *choices.borrow() != *new {
                    *choices.borrow_mut() = new.clone();
                    w.set_model(Some(&labels(new)));
                }
                w.set_selected(new.iter().position(|(v, _)| *v == r.value).unwrap_or(0) as u32);
            }))
        }
        Shape::Number { min, max, step, unit, zero } => {
            let row = adw::SpinRow::builder()
                .title(title)
                .subtitle(help)
                .numeric(false)
                .adjustment(&gtk::Adjustment::new(0.0, *min as f64, *max as f64, *step as f64, *step as f64, 0.0))
                .build();
            let (unit, zero) = (unit.clone(), zero.clone());
            row.connect_output(move |r| {
                let n = r.value() as u32;
                let text = if n == 0 && !zero.is_empty() { zero.clone() } else if unit.is_empty() { n.to_string() } else { format!("{n} {unit}") };
                if r.text() != text {
                    r.set_text(&text);
                }
                true
            });
            // "500 KB/s", "500", or the word for 0.
            row.connect_input(|r| {
                let digits: String = r.text().trim().chars().take_while(char::is_ascii_digit).collect();
                Some(Ok(digits.parse().unwrap_or(0.0)))
            });
            row.connect_value_notify(move |r| set(&(r.value() as u32).to_string()));
            let weak = row.downgrade();
            (row.upcast(), Box::new(move |r| {
                if let (Some(w), Ok(v)) = (weak.upgrade(), r.value.parse::<f64>()) {
                    w.set_value(v);
                    w.update();
                }
            }))
        }
        Shape::Text { hint, .. } => {
            let row = adw::ActionRow::builder().title(title).subtitle(help).build();
            let entry = gtk::Entry::builder().placeholder_text(hint).tooltip_text(hint).valign(gtk::Align::Center).width_chars(24).hexpand(true).build();
            entry.connect_changed(move |e| set(&e.text()));
            row.add_suffix(&entry);
            row.set_activatable_widget(Some(&entry));
            let weak = entry.downgrade();
            (row, Box::new(move |r| {
                let (Some(e), Shape::Text { empty, .. }) = (weak.upgrade(), &r.kind) else { return };
                let text = if r.value == *empty { "" } else { r.value.as_str() };
                // Not under the user's cursor, where it would remove the space just typed.
                if e.text().trim() != text {
                    e.set_text(text);
                }
            }))
        }
    }
}
