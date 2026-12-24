//! Rows for the options that shellship-model describes (options.rs): the control,
//! the present value, and a reset button when it differs from the default.
//! The Settings window and the form of a connection (sites.rs) are made of them.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use shellship_model::options::{self, Row, Shape};
use shellship_model::commands::Draft;
use shellship_model::places;
use shellship_model::sites::Editor;
use gtk::{gio, glib};

use crate::layout;
use crate::settings;

type Display = Rc<dyn Fn(&Row)>;

struct Shown {
    id: String,
    row: glib::WeakRef<gtk::Widget>,
    display: Display,
}

/// A form whose rows are not those of the settings.
pub trait Form {
    fn row_of(&mut self, id: &str) -> Option<Row>;
    fn set(&mut self, id: &str, value: &str);
    /// A change can change other rows.
    fn related(&self) -> bool {
        false
    }
}

impl Form for shellship_model::views::Form {
    fn row_of(&mut self, id: &str) -> Option<Row> {
        shellship_model::views::Form::row_of(self, id)
    }

    fn set(&mut self, id: &str, value: &str) {
        shellship_model::views::Form::set(self, id, value);
    }

    fn related(&self) -> bool {
        true
    }
}

impl Form for shellship_model::copying::Form {
    fn row_of(&mut self, id: &str) -> Option<Row> {
        shellship_model::copying::Form::row_of(self, id)
    }

    fn set(&mut self, id: &str, value: &str) {
        shellship_model::copying::Form::set(self, id, value);
    }
}

impl Form for Editor {
    fn row_of(&mut self, id: &str) -> Option<Row> {
        self.draft().row_of(id)
    }

    fn set(&mut self, id: &str, value: &str) {
        self.draft().set(id, value);
    }
}

impl Form for Draft {
    fn row_of(&mut self, id: &str) -> Option<Row> {
        Draft::row_of(self, id)
    }

    fn set(&mut self, id: &str, value: &str) {
        Draft::set(self, id, value);
    }
}

/// The option rows of one window. Those of the settings follow every change,
/// from here, the menus or an import.
#[derive(Clone)]
pub struct Rows {
    shown: Rc<RefCell<Vec<Shown>>>,
    /// Shows why a change did not work.
    toast: Rc<dyn Fn(&str)>,
    /// The rows are those of this form, instead of the settings.
    form: Option<Rc<RefCell<dyn Form>>>,
}

impl Rows {
    pub fn settings(window: &adw::Dialog, toast: impl Fn(&str) + 'static) -> Rows {
        let rows = Rows { shown: Rc::default(), toast: Rc::new(toast), form: None };
        let (weak, all) = (window.downgrade(), rows.clone());
        settings::listen(move |_| {
            if weak.upgrade().is_none() {
                return false;
            }
            all.refresh(None);
            true
        });
        rows
    }

    /// Rows for a form; `changed` is called after each change by the user.
    pub fn form(form: Rc<RefCell<dyn Form>>, changed: impl Fn() + 'static) -> Rows {
        Rows { shown: Rc::default(), toast: Rc::new(move |_| changed()), form: Some(form) }
    }

    fn read(&self, id: &str) -> Option<Row> {
        match &self.form {
            Some(f) => f.borrow_mut().row_of(id),
            None => options::row_of(id),
        }
    }

    /// Show the present values, of all rows or of one.
    fn refresh(&self, only: Option<&str>) {
        self.shown.borrow_mut().retain(|s| s.row.upgrade().is_some());
        // Nothing borrowed while widgets change.
        let now: Vec<(String, Display)> = self.shown.borrow().iter().filter(|s| only.is_none_or(|id| id == s.id)).map(|s| (s.id.clone(), s.display.clone())).collect();
        for (id, display) in now {
            if let Some(r) = self.read(&id) {
                display(&r);
            }
        }
    }

    /// Store a value; None is the default.
    fn store(&self, id: &str, value: Option<&str>) {
        match &self.form {
            Some(f) => {
                f.borrow_mut().set(id, value.unwrap_or_default());
                if f.borrow().related() {
                    self.refresh(None);
                } else {
                    self.refresh(Some(id));
                    self.refresh(Some("example"));
                }
                (self.toast)("");
            }
            None => {
                if let Some((heading, text)) = options::takes_from(id, value) {
                    return self.take_keys(id, value, heading, text);
                }
                self.store_option(id, value);
            }
        }
    }

    fn store_option(&self, id: &str, value: Option<&str>) {
        if let Err(e) = value.map_or_else(|| options::reset(id), |v| options::set(id, v)) {
            (self.toast)(&e);
        }
    }

    /// Something else has these keys: ask first.
    fn take_keys(&self, id: &str, value: Option<&str>, heading: String, text: String) {
        let row = self.shown.borrow().iter().find(|s| s.id == id).and_then(|s| s.row.upgrade());
        let (rows, id, value) = (self.clone(), id.to_string(), value.map(str::to_string));
        glib::spawn_future_local(async move {
            let ask = adw::AlertDialog::builder().heading(heading).body(text).build();
            ask.add_responses(&[("cancel", "Cancel"), ("use", "Use Here")]);
            ask.set_default_response(Some("use"));
            ask.set_close_response("cancel");
            if ask.choose_future(row.as_ref()).await == "use" {
                rows.store_option(&id, value.as_deref());
            }
        });
    }

    /// Show all rows again, after a change that was not made in them.
    pub fn reload(&self) {
        self.refresh(None);
    }

    /// Put the cursor in a row.
    pub fn focus(&self, id: &str) {
        let row = self.shown.borrow().iter().find(|s| s.id == id).and_then(|s| s.row.upgrade());
        if let Some(row) = row {
            match row.downcast_ref::<adw::ActionRow>().and_then(|r| r.activatable_widget()) {
                Some(w) => w.grab_focus(),
                None => row.child_focus(gtk::DirectionType::TabForward),
            };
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
            groups[groups.len() - 1].add(&self.row(r));
        }
        groups
    }

    pub fn row(&self, r: &Row) -> gtk::Widget {
        // True while the widget is set from the settings, so that it does not write them back.
        let syncing = Rc::new(Cell::new(false));
        let set: Rc<dyn Fn(&str)> = {
            let (syncing, rows, id) = (syncing.clone(), self.clone(), r.id.clone());
            Rc::new(move |value| {
                if !syncing.get() {
                    rows.store(&id, Some(value));
                }
            })
        };
        let (row, show) = control(r, set);
        let example = r.kind == Shape::Example;
        let reset = gtk::Button::builder().icon_name("edit-undo-symbolic").tooltip_text("Reset to the default").valign(gtk::Align::Center).css_classes(["flat", "circular"]).build();
        let (rows, id) = (self.clone(), r.id.clone());
        reset.connect_clicked(move |_| rows.store(&id, None));
        let suffixes = match row.downcast_ref::<adw::ActionRow>() {
            _ if example => None,
            Some(r) => {
                r.add_suffix(&reset);
                reset.parent().and_downcast::<gtk::Box>()
            }
            // The end of the title's line, see below().
            None => {
                let end = row.child().and_then(|all| all.first_child()).and_then(|head| head.last_child()).and_downcast::<gtk::Box>();
                end.inspect(|b| b.append(&reset))
            }
        };
        if let Some(b) = suffixes {
            // Before the control, so that all controls end at the same edge.
            b.reorder_child_after(&reset, gtk::Widget::NONE);
            if !r.help.is_empty() {
                beside_title(&b, &layout::hint(&r.help));
            }
        }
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
        self.shown.borrow_mut().push(Shown { id: r.id.clone(), row: widget.downgrade(), display });
        widget
    }
}

/// Put the sign right after the title, or before what is at the end of the row.
fn beside_title(end: &gtk::Box, sign: &gtk::Image) {
    let title = std::iter::successors(end.prev_sibling(), |w| w.prev_sibling()).find(|w| w.has_css_class("title"));
    match (end.parent().and_downcast::<gtk::Box>(), title) {
        (Some(row), Some(title)) => {
            title.set_hexpand(false);
            sign.set_hexpand(true);
            sign.set_halign(gtk::Align::Start);
            row.insert_child_after(sign, Some(&title));
        }
        _ => end.prepend(sign),
    }
}

fn labels(all: &[(String, String)]) -> gtk::StringList {
    gtk::StringList::new(&all.iter().map(|(_, l)| l.as_str()).collect::<Vec<_>>())
}

/// The row with its control, and what shows a value in it. Everything the
/// second part holds is weak: the row owns its handlers.
fn control(r: &Row, set: Rc<dyn Fn(&str)>) -> (adw::PreferencesRow, Box<dyn Fn(&Row)>) {
    let title = glib::markup_escape_text(&r.title);
    match &r.kind {
        Shape::Switch => {
            let row = adw::SwitchRow::builder().title(title).build();
            row.connect_active_notify(move |r| set(if r.is_active() { "true" } else { "false" }));
            let weak = row.downgrade();
            (row.upcast(), Box::new(move |r| if let Some(w) = weak.upgrade() { w.set_active(r.value == "true") }))
        }
        Shape::Choice(_) | Shape::Colour => {
            let choices: Rc<RefCell<Vec<(String, String)>>> = Rc::default();
            let row = adw::ComboRow::builder().title(title).build();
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
        Shape::Keys => {
            let row = adw::ActionRow::builder().title(title).focusable(false).build();
            let clear = gtk::Button::builder().icon_name("edit-clear-symbolic").tooltip_text("No shortcut").valign(gtk::Align::Center).css_classes(["flat", "circular"]).build();
            let keys = gtk::Button::builder().valign(gtk::Align::Center).width_request(layout::chars(20)).build();
            let s = set.clone();
            clear.connect_clicked(move |_| s(""));
            record_keys(&keys, set);
            row.add_suffix(&clear);
            row.add_suffix(&keys);
            row.set_activatable_widget(Some(&keys));
            let (keys, clear) = (keys.downgrade(), clear.downgrade());
            (row.upcast(), Box::new(move |r| {
                let (Some(keys), Some(clear)) = (keys.upgrade(), clear.upgrade()) else { return };
                keys.set_label(if r.value.is_empty() { "None" } else { &r.value });
                if r.value.is_empty() { keys.add_css_class("dim-label") } else { keys.remove_css_class("dim-label") }
                clear.set_opacity(if r.value.is_empty() { 0.0 } else { 1.0 });
                clear.set_sensitive(!r.value.is_empty());
            }))
        }
        Shape::Icon { usual } => {
            let row = adw::ActionRow::builder().title(title).focusable(false).build();
            let b = gtk::MenuButton::builder().valign(gtk::Align::Center).build();
            row.add_suffix(&b);
            row.set_activatable_widget(Some(&b));
            let now: Rc<RefCell<String>> = Rc::default();
            let n = now.clone();
            b.set_create_popup_func(move |b| b.set_popover(Some(&signs(&n.borrow(), set.clone()))));
            let (weak, usual) = (b.downgrade(), usual.clone());
            (row.upcast(), Box::new(move |r| {
                let Some(b) = weak.upgrade() else { return };
                let own = shellship_model::signs::label(&r.value);
                let content = layout::line(1);
                content.append(&crate::icons::small(own.map_or(usual.as_str(), |_| r.value.as_str()), 16));
                content.append(&gtk::Label::new(Some(own.unwrap_or("Default"))));
                b.set_child(Some(&content));
                now.replace(r.value.clone());
            }))
        }
        Shape::Example => {
            let row = adw::ActionRow::builder().title(title).subtitle_selectable(true).css_classes(["property"]).build();
            let weak = row.downgrade();
            (row.upcast(), Box::new(move |r| if let Some(w) = weak.upgrade() { w.set_subtitle(&glib::markup_escape_text(&r.value)) }))
        }
        Shape::Number { min, max, step, unit, zero } => {
            let row = adw::SpinRow::builder()
                .title(title)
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
        Shape::Text { hint, .. } | Shape::File { hint, .. } => {
            // The same width with and without a button in it.
            let entry = gtk::Entry::builder().placeholder_text(hint).tooltip_text(hint).valign(gtk::Align::Center).width_chars(1).max_width_chars(1).width_request(layout::chars(31)).activates_default(true).build();
            entry.connect_changed(move |e| set(&e.text()));
            if let Shape::File { folder, keys, .. } = r.kind {
                // The keys move at once, so not with each letter.
                entry.set_editable(r.id != "key-store-folder");
                choose_button(&entry, &r.title, folder, keys);
            }
            // Command lines need the whole width.
            let row = if r.id.ends_with("command") || matches!(r.id.as_str(), "editor" | "leave-out") {
                below(&r.title, &entry)
            } else {
                // Tab goes to the field, not to the row first.
                let row = adw::ActionRow::builder().title(title).activatable_widget(&entry).focusable(false).build();
                row.add_suffix(&entry);
                row.upcast()
            };
            let weak = entry.downgrade();
            (row, Box::new(move |r| {
                let Some(e) = weak.upgrade() else { return };
                let text = if matches!(&r.kind, Shape::Text { empty, .. } if *empty == r.value) { "" } else { r.value.as_str() };
                // Not under the user's cursor, where it would remove the space just typed.
                if e.text().trim() != text.trim() {
                    e.set_text(text);
                }
            }))
        }
    }
}

/// The icons to choose from, below the names of their groups.
fn signs(now: &str, set: Rc<dyn Fn(&str)>) -> gtk::Popover {
    let search = gtk::SearchEntry::builder().placeholder_text("Search icons").build();
    let list = layout::column(1);
    let scrolled = gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).max_content_height(layout::lines(20)).build();
    let default = gtk::Button::builder().label("Use Default Icon").sensitive(!now.is_empty()).build();
    let all = layout::column(1);
    all.append(&search);
    all.append(&scrolled);
    all.append(&default);
    let popover = gtk::Popover::builder().child(&all).css_classes(["shellship-signs"]).build();
    let choose = {
        let popover = popover.downgrade();
        Rc::new(move |id: &str| {
            if let Some(p) = popover.upgrade() {
                p.popdown();
            }
            set(id);
        })
    };
    let (now, c) = (now.to_string(), choose.clone());
    let fill = move |text: &str| {
        while let Some(w) = list.first_child() {
            list.remove(&w);
        }
        for (group, icons) in shellship_model::signs::find(text) {
            list.append(&gtk::Label::builder().label(group).xalign(0.0).css_classes(["heading"]).build());
            // As many as a group has: the groups stay below each other when some are left out.
            let grid = gtk::Grid::builder().column_homogeneous(true).build();
            for (n, (id, label)) in icons.into_iter().enumerate() {
                let b = gtk::ToggleButton::builder().child(&crate::icons::small(id, 20)).tooltip_text(label).active(id == now).css_classes(["flat"]).build();
                let c = c.clone();
                b.connect_clicked(move |_| c(id));
                grid.attach(&b, n as i32, 0, 1, 1);
            }
            grid.set_halign(gtk::Align::Start);
            list.append(&grid);
        }
        if list.first_child().is_none() {
            list.append(&gtk::Label::builder().label("Nothing found").css_classes(["dim-label"]).build());
        }
    };
    fill("");
    search.connect_search_changed(move |s| fill(&s.text()));
    default.connect_clicked(move |_| choose(""));
    popover
}

/// After a click the button takes the next keys. Escape leaves it as it was, Backspace is no shortcut.
fn record_keys(button: &gtk::Button, set: Rc<dyn Fn(&str)>) {
    type GiveBack = Box<dyn FnOnce()>;
    let recording: Rc<RefCell<Option<(String, GiveBack)>>> = Rc::default();
    // Back to what it showed.
    let end = |b: &gtk::Button, recording: &RefCell<Option<(String, GiveBack)>>| {
        let Some((label, give_back)) = recording.take() else { return false };
        b.set_label(&label);
        give_back();
        true
    };
    let r = recording.clone();
    button.connect_clicked(move |b| {
        let app = b.root().and_downcast::<gtk::Window>().and_then(|w| w.application());
        if let Some(app) = app.filter(|_| r.borrow().is_none()) {
            *r.borrow_mut() = Some((b.label().unwrap_or_default().into(), Box::new(crate::actions::without_keys(&app))));
            b.set_label("Press the keys…");
        }
    });
    let pressed = gtk::EventControllerKey::builder().propagation_phase(gtk::PropagationPhase::Capture).build();
    let (weak, r) = (button.downgrade(), recording.clone());
    pressed.connect_key_pressed(move |c, key, _, state| {
        let Some(b) = weak.upgrade().filter(|_| r.borrow().is_some()) else { return glib::Propagation::Proceed };
        // Ctrl alone is the first half.
        if c.current_event().and_then(|e| e.downcast::<gtk::gdk::KeyEvent>().ok()).is_some_and(|e| e.is_modifier()) {
            return glib::Propagation::Stop;
        }
        let mods = state & gtk::accelerator_get_default_mod_mask();
        end(&b, &r);
        match key {
            gtk::gdk::Key::Escape if mods.is_empty() => {}
            gtk::gdk::Key::BackSpace if mods.is_empty() => set(""),
            _ => set(&gtk::accelerator_name(key.to_lower(), mods)),
        }
        glib::Propagation::Stop
    });
    button.add_controller(pressed);
    let focus = gtk::EventControllerFocus::new();
    let weak = button.downgrade();
    focus.connect_leave(move |_| {
        if let Some(b) = weak.upgrade() {
            end(&b, &recording);
        }
    });
    button.add_controller(focus);
}

/// A row with its entry below the title. The style classes are those of an ActionRow.
/// Its child is the line of the title, for the sign and the button of row().
fn below(title: &str, entry: &gtk::Entry) -> adw::PreferencesRow {
    let name = gtk::Label::builder().label(title).xalign(0.0).wrap(true).hexpand(true).css_classes(["title"]).build();
    entry.update_relation(&[gtk::accessible::Relation::LabelledBy(&[name.upcast_ref()])]);
    let end = layout::line(1);
    let head = layout::line(1);
    head.append(&name);
    head.append(&end);
    let all = layout::column(1);
    all.add_css_class("header");
    all.set_margin_top(layout::units(1));
    all.set_margin_bottom(layout::units(1));
    all.append(&head);
    all.append(entry);
    adw::PreferencesRow::builder().title(title).use_markup(false).activatable(false).focusable(false).child(&all).build()
}

/// A button in the entry that chooses a file, or a folder.
fn choose_button(entry: &gtk::Entry, title: &str, folder: bool, keys: bool) {
    let what = match () {
        () if keys => "Choose…",
        () if folder => "Choose Folder…",
        () => "Choose File…",
    };
    let at = gtk::EntryIconPosition::Secondary;
    entry.set_icon_from_icon_name(at, Some("folder-open-symbolic"));
    entry.set_icon_tooltip_text(at, Some(what));
    let title = title.to_string();
    let browse = move |entry: &gtk::Entry| {
        let dialog = gtk::FileDialog::builder().title(&title).modal(true).build();
        let now = places::expand(&entry.text());
        let start = if folder { now } else { now.parent().filter(|p| p.is_dir() && !entry.text().is_empty()).map_or_else(|| places::home().join(".ssh"), |p| p.to_path_buf()) };
        if start.is_dir() {
            dialog.set_initial_folder(Some(&gio::File::for_path(start)));
        }
        let window = entry.root().and_downcast::<gtk::Window>();
        let weak = entry.downgrade();
        let done = move |r: Result<gio::File, glib::Error>| {
            if let (Some(entry), Some(p)) = (weak.upgrade(), r.ok().and_then(|f| f.path())) {
                entry.set_text(&places::tilde(&p));
            }
        };
        if folder {
            dialog.select_folder(window.as_ref(), gio::Cancellable::NONE, done);
        } else {
            dialog.open(window.as_ref(), gio::Cancellable::NONE, done);
        }
    };
    if !keys {
        entry.connect_icon_press(move |entry, _| browse(entry));
        return;
    }
    let actions = gio::SimpleActionGroup::new();
    let key = gio::SimpleAction::new_stateful("key", Some(glib::VariantTy::STRING), &"".to_variant());
    let weak = entry.downgrade();
    key.connect_activate(move |_, path| {
        if let (Some(e), Some(p)) = (weak.upgrade(), path.and_then(|p| p.str())) {
            e.set_text(p);
        }
    });
    let file = gio::SimpleAction::new("file", None);
    let weak = entry.downgrade();
    file.connect_activate(move |_, _| {
        if let Some(e) = weak.upgrade() {
            browse(&e);
        }
    });
    actions.add_action(&key);
    actions.add_action(&file);
    entry.insert_action_group("choose", Some(&actions));
    entry.connect_icon_press(move |entry, at| {
        let (all, now) = (shellship_model::keys::choices(), places::expand(&entry.text()));
        let present = all.iter().find(|(p, _)| places::expand(p) == now).map_or("", |(p, _)| p.as_str());
        key.set_state(&present.to_variant());
        let menu = gio::Menu::new();
        let own = gio::Menu::new();
        for (path, name) in &all {
            // ShellShip's keys and those in ~/.ssh can have the same name.
            let label = if all.iter().filter(|(_, n)| n == name).count() > 1 { path } else { name };
            let item = gio::MenuItem::new(Some(&crate::actions::plain(label)), None);
            item.set_action_and_target_value(Some("choose.key"), Some(&path.to_variant()));
            own.append_item(&item);
        }
        menu.append_section(None, &own);
        let other = gio::Menu::new();
        other.append(Some("From a File…"), Some("choose.file"));
        menu.append_section(None, &other);
        let place = entry.icon_area(at);
        crate::menus::popup_at(entry, &menu, place.x().into(), (place.y() + place.height()).into());
    });
}
