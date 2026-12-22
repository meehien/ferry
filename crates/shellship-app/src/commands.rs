//! The user's own commands (shellship_model::commands): their lists in the Settings
//! window with the form, the menu, and the window with a command's output. The
//! editors for file types are the same kind of list.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use shellship_model::commands::{self, Draft, List, Output};
use shellship_model::shortcut::Shortcut;
use gtk::{gio, glib};

use crate::optrows::Rows;
use crate::settings::{self, Change};

fn words(list: List) -> (&'static str, &'static str, &'static str) {
    match list {
        List::Commands => ("Your Commands", "Add Command", "They are in the menu under Commands, for the files that are selected"),
        List::Editors => ("Editors for File Types", "Add Editor", "The first one that fits a file is used in place of the editor above"),
    }
}

/// The list, with buttons to change it.
pub fn group(list: List) -> adw::PreferencesGroup {
    let (title, add_text, about) = words(list);
    let g = adw::PreferencesGroup::builder().title(title).description(about).build();
    let add = gtk::Button::builder().icon_name("list-add-symbolic").tooltip_text(add_text).valign(gtk::Align::Center).css_classes(["flat"]).build();
    add.connect_clicked(move |b| form(list, None).present(Some(b)));
    g.set_header_suffix(Some(&add));
    let shown: Rc<RefCell<Vec<adw::ActionRow>>> = Rc::default();
    fill(&g, list, &shown);
    let weak = g.downgrade();
    settings::listen(move |change| {
        let Some(g) = weak.upgrade() else { return false };
        if change == Change::Commands {
            // Later: the button that was clicked is in the rows that go away.
            let shown = shown.clone();
            glib::idle_add_local_once(move || fill(&g, list, &shown));
        }
        true
    });
    g
}

fn fill(g: &adw::PreferencesGroup, list: List, shown: &Rc<RefCell<Vec<adw::ActionRow>>>) {
    for r in shown.borrow_mut().drain(..) {
        g.remove(&r);
    }
    let all = commands::all(list);
    let last = all.len().saturating_sub(1);
    let mut rows = Vec::new();
    for (i, e) in all.into_iter().enumerate() {
        let about = if e.shortcut.is_empty() { e.line.clone() } else { format!("{}  ·  {}", e.line, e.shortcut) };
        let row = adw::ActionRow::builder().title(glib::markup_escape_text(&e.title)).subtitle(glib::markup_escape_text(&about)).subtitle_lines(1).activatable(true).build();
        let button = |icon: &str, tip: &str, on: bool| {
            let b = gtk::Button::builder().icon_name(icon).tooltip_text(tip).valign(gtk::Align::Center).sensitive(on).css_classes(["flat", "circular"]).build();
            row.add_suffix(&b);
            b
        };
        let id = e.id.clone();
        button("go-up-symbolic", "Move Up", i > 0).connect_clicked(move |_| commands::shift(list, &id, -1));
        let id = e.id.clone();
        button("go-down-symbolic", "Move Down", i < last).connect_clicked(move |_| commands::shift(list, &id, 1));
        let id = e.id.clone();
        button("user-trash-symbolic", "Delete", true).connect_clicked(move |_| commands::remove(list, &id));
        let id = e.id.clone();
        row.connect_activated(move |r| form(list, Some(&id)).present(Some(r)));
        g.add(&row);
        rows.push(row);
    }
    if rows.is_empty() {
        let row = adw::ActionRow::builder().title("None yet").css_classes(["dim-label"]).build();
        g.add(&row);
        rows.push(row);
    }
    *shown.borrow_mut() = rows;
}

/// The form for one entry (None: a new one).
pub fn form(list: List, id: Option<&str>) -> adw::Dialog {
    let draft = Rc::new(RefCell::new(Draft::load(list, id)));
    let title = draft.borrow().title();
    let message = gtk::Label::builder().wrap(true).xalign(0.0).visible(false).margin_start(18).margin_end(18).margin_bottom(6).css_classes(["error"]).build();
    let quiet = message.downgrade();
    let rows = Rows::form(draft.clone(), move || {
        if let Some(m) = quiet.upgrade() {
            m.set_visible(false);
        }
    });
    let page = adw::PreferencesPage::new();
    let shown = draft.borrow().rows();
    for g in rows.groups(&shown, |r| r.section.clone()) {
        page.add(&g);
    }
    let header = adw::HeaderBar::builder().show_end_title_buttons(false).show_start_title_buttons(false).build();
    let cancel = gtk::Button::with_label("Cancel");
    let save = gtk::Button::builder().label("Save").css_classes(["suggested-action"]).build();
    header.pack_start(&cancel);
    header.pack_end(&save);
    let view = adw::ToolbarView::builder().content(&page).build();
    view.add_top_bar(&header);
    view.add_bottom_bar(&message);
    let dialog = adw::Dialog::builder().title(title).content_width(620).content_height(if list == List::Commands { 640 } else { 380 }).child(&view).default_widget(&save).build();
    let d = dialog.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(d) = d.upgrade() {
            d.close();
        }
    });
    let first = shown.first().map(|r| r.id.clone()).unwrap_or_default();
    let all = rows.clone();
    dialog.connect_map(move |_| all.focus(&first));
    let d = dialog.downgrade();
    save.connect_clicked(move |_| {
        let done = draft.borrow().save();
        match done {
            Ok(()) => {
                if let Some(d) = d.upgrade() {
                    d.close();
                }
            }
            Err(p) => {
                message.set_text(&p.text);
                message.set_visible(true);
                rows.focus(p.id);
            }
        }
    });
    dialog
}

/// The commands as a menu, with the way to change them.
pub fn menu() -> gio::Menu {
    let menu = gio::Menu::new();
    let own = gio::Menu::new();
    for e in commands::all(List::Commands) {
        let item = gio::MenuItem::new(Some(&e.title.replace('_', "__")), None);
        item.set_action_and_target_value(Some("win.run-command"), Some(&e.id.to_variant()));
        own.append_item(&item);
    }
    menu.append_section(None, &own);
    let edit = gio::Menu::new();
    edit.append(Some("Edit Commands…"), Some("win.edit-commands"));
    menu.append_section(None, &edit);
    menu
}

/// The shortcuts of the commands, kept current.
pub fn install_shortcuts(app: &adw::Application) {
    // ShellShip's own, for the check in the form.
    let own = app.list_action_descriptions().into_iter().flat_map(|a| {
        let keys: Vec<String> = app.accels_for_action(&a).iter().map(|k| k.to_string()).collect();
        let name = crate::shortcuts::name(&a);
        keys.into_iter().map(move |k| (k, name.clone()))
    });
    commands::set_taken(own);
    let set: Rc<RefCell<Vec<String>>> = Rc::default();
    let weak = app.downgrade();
    let apply = move || {
        let Some(app) = weak.upgrade() else { return false };
        for old in set.borrow_mut().drain(..) {
            app.set_accels_for_action(&old, &[]);
        }
        for e in commands::all(List::Commands) {
            if let Ok(keys) = Shortcut::parse(&e.shortcut) {
                let action = format!("win.run-command::{}", e.id);
                app.set_accels_for_action(&action, &[&keys.for_gtk()]);
                set.borrow_mut().push(action);
            }
        }
        true
    };
    apply();
    settings::listen(move |change| if change == Change::Commands { apply() } else { true });
}

// ---- the output -------------------------------------------------------------------------------------

/// So many characters stay in the window.
const KEPT: i32 = 2_000_000;

pub struct Window {
    text: glib::WeakRef<gtk::TextView>,
    status: glib::WeakRef<gtk::Label>,
    stop: glib::WeakRef<gtk::Button>,
    running: Rc<Cell<bool>>,
}

impl Window {
    pub fn open(title: &str, parent: Option<&gtk::Window>, stop: Box<dyn Fn()>) -> Window {
        let text = gtk::TextView::builder().editable(false).cursor_visible(false).monospace(true).wrap_mode(gtk::WrapMode::WordChar).top_margin(10).bottom_margin(10).left_margin(12).right_margin(12).build();
        let scrolled = gtk::ScrolledWindow::builder().child(&text).vexpand(true).build();
        let status = gtk::Label::builder().label("Running…").xalign(0.0).hexpand(true).wrap(true).selectable(true).build();
        let button = gtk::Button::with_label("Stop");
        let bottom = gtk::Box::builder().spacing(12).margin_top(8).margin_bottom(8).margin_start(12).margin_end(12).build();
        bottom.append(&status);
        bottom.append(&button);
        let view = adw::ToolbarView::builder().content(&scrolled).build();
        let header = adw::HeaderBar::new();
        let copy = gtk::Button::builder().icon_name("edit-copy-symbolic").tooltip_text("Copy All").build();
        let buffer = text.buffer();
        copy.connect_clicked(move |b| b.clipboard().set_text(&buffer.text(&buffer.start_iter(), &buffer.end_iter(), true)));
        header.pack_start(&copy);
        view.add_top_bar(&header);
        view.add_bottom_bar(&bottom);
        let window = adw::Window::builder().title(title).default_width(760).default_height(480).content(&view).build();
        window.set_transient_for(parent);
        let running = Rc::new(Cell::new(true));
        let stop: Rc<dyn Fn()> = stop.into();
        let (on, s, w) = (running.clone(), stop.clone(), window.downgrade());
        button.connect_clicked(move |b| {
            if on.get() {
                b.set_sensitive(false);
                s();
            } else if let Some(w) = w.upgrade() {
                w.close();
            }
        });
        // Nobody can stop it once the window is gone.
        let on = running.clone();
        window.connect_close_request(move |_| {
            if on.get() {
                stop();
            }
            glib::Propagation::Proceed
        });
        let keys = gtk::EventControllerKey::new();
        let w = window.downgrade();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gtk::gdk::Key::Escape {
                if let Some(w) = w.upgrade() {
                    w.close();
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        window.add_controller(keys);
        window.present();
        Window { text: text.downgrade(), status: status.downgrade(), stop: button.downgrade(), running }
    }
}

impl Output for Window {
    fn add(&self, new: &str) {
        let Some(view) = self.text.upgrade() else { return };
        let b = view.buffer();
        let at_end = view.vadjustment().is_none_or(|a| a.value() + a.page_size() >= a.upper() - 40.0);
        b.insert(&mut b.end_iter(), &new.replace('\0', "␀"));
        let extra = b.char_count() - KEPT;
        if extra > 0 {
            b.delete(&mut b.start_iter(), &mut b.iter_at_offset(extra));
        }
        if at_end {
            let mark = b.create_mark(None, &b.end_iter(), false);
            view.scroll_to_mark(&mark, 0.0, false, 0.0, 0.0);
            b.delete_mark(&mark);
        }
    }

    fn finished(&self, how: &str) {
        self.running.set(false);
        if let Some(s) = self.status.upgrade() {
            s.set_text(how);
        }
        if let Some(b) = self.stop.upgrade() {
            b.set_label("Close");
            b.set_sensitive(true);
        }
    }
}
