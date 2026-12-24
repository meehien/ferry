//! The window of any shellship_model::tool::Tool: its options, the table of what
//! they lead to, the line about it and the button.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use shellship_model::options::{Row, Shape};
use shellship_model::settings;
use shellship_model::tool::{Line, Mark, News, Tell, Tool};
use gtk::{gdk, gio, glib};

use crate::layout;
use crate::optrows::{Form, Rows};
use crate::pane::Ctx;

struct Options(Rc<dyn Tool>);

impl Form for Options {
    fn row_of(&mut self, id: &str) -> Option<Row> {
        self.0.row_of(id)
    }

    fn set(&mut self, id: &str, value: &str) {
        self.0.set(id, value);
    }

    fn related(&self) -> bool {
        true
    }
}

/// A cell of the table: its line is where the list item is.
struct Cell {
    label: gtk::Label,
    /// In the first column of a table with boxes.
    check: Option<gtk::CheckButton>,
    column: usize,
    /// Its text is a name, not a detail.
    name: bool,
}

impl Cell {
    fn show(&self, line: &Line) {
        if let Some(c) = &self.check {
            c.set_active(line.check == Some(true));
            c.set_sensitive(line.check.is_some());
        }
        self.label.set_label(line.cells.get(self.column).map_or("", String::as_str));
        self.label.set_css_classes(match line.mark {
            Mark::None if self.name => &[],
            Mark::None | Mark::Dim => &["meta"],
            Mark::Problem => &["error"],
        });
        self.label.set_tooltip_text(Some(line.hint.as_str()).filter(|h| !h.is_empty()));
    }
}

#[derive(Clone)]
struct Table(gtk::ColumnView, gtk::MultiSelection);

impl Table {
    fn chosen(&self) -> Vec<usize> {
        let bits = self.1.selection();
        (0..bits.size()).map(|n| bits.nth(n as u32) as usize).collect()
    }
}

/// The table, which looks like the list of a pane, and what shows its present lines.
fn table(tool: &Rc<dyn Tool>, tell: Tell) -> (gtk::Widget, Table, Rc<dyn Fn()>) {
    // The items are only places in the table.
    let model = gtk::StringList::new(&[]);
    let shown: Rc<RefCell<HashMap<gtk::ListItem, Cell>>> = Rc::default();
    let selection = gtk::MultiSelection::new(Some(model.clone()));
    let list = gtk::ColumnView::builder().model(&selection).reorderable(false).build();
    let (names, checks) = (tool.names(), tool.checks());
    for (column, title) in tool.columns().into_iter().enumerate() {
        let factory = gtk::SignalListItemFactory::new();
        let (s, t, say) = (shown.clone(), Rc::downgrade(tool), tell.clone());
        factory.connect_setup(move |_, item| {
            if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
                let label = gtk::Label::builder().xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::Middle).build();
                let check = (checks && column == 0).then(|| {
                    let c = gtk::CheckButton::builder().focusable(false).valign(gtk::Align::Center).build();
                    let (at, t, say) = (item.downgrade(), t.clone(), say.clone());
                    c.connect_toggled(move |c| {
                        let (Some(at), Some(t)) = (at.upgrade().map(|i| i.position()), t.upgrade()) else { return };
                        // Showing another line changes the box as well.
                        if at != gtk::INVALID_LIST_POSITION && t.line(at as usize).check.is_some_and(|on| on != c.is_active()) {
                            t.act("check", &[at as usize], &say);
                        }
                    });
                    c
                });
                match &check {
                    Some(c) => {
                        let b = layout::line(1);
                        b.append(c);
                        b.append(&label);
                        item.set_child(Some(&b));
                    }
                    None => item.set_child(Some(&label)),
                }
                s.borrow_mut().insert(item.clone(), Cell { label, check, column, name: column < names });
            }
        });
        let (s, t) = (shown.clone(), Rc::downgrade(tool));
        factory.connect_bind(move |_, item| {
            if let (Some(item), Some(t)) = (item.downcast_ref::<gtk::ListItem>(), t.upgrade())
                && let Some(c) = s.borrow().get(item)
            {
                c.show(&t.line(item.position() as usize));
            }
        });
        let s = shown.clone();
        factory.connect_teardown(move |_, item| {
            if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
                s.borrow_mut().remove(item);
            }
        });
        // The same least width and a share of the rest: columns of the same width.
        list.append_column(&gtk::ColumnViewColumn::builder().title(title).factory(&factory).fixed_width(layout::chars(10)).expand(true).resizable(true).build());
    }
    let (t, say) = (Rc::downgrade(tool), tell.clone());
    list.connect_activate(move |_, n| {
        if let Some(t) = t.upgrade() {
            t.open(n as usize, &say);
        }
    });
    let own = Table(list.clone(), selection);
    line_menu(tool, &own, &shown, tell);
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).css_classes(["card", settings::get().view.density.css_class()]).overflow(gtk::Overflow::Hidden).build();
    b.append(&gtk::ScrolledWindow::builder().child(&list).vexpand(true).min_content_height(layout::lines(8)).build());
    let tool = Rc::downgrade(tool);
    let refresh = move || {
        let Some(tool) = tool.upgrade() else { return };
        let (now, was) = (tool.count() as u32, model.n_items());
        if now < was {
            model.splice(now, was - now, &[]);
        } else if now > was {
            model.splice(was, 0, &vec![""; (now - was) as usize]);
        }
        for (item, cell) in shown.borrow().iter() {
            if item.position() < now {
                cell.show(&tool.line(item.position() as usize));
            }
        }
    };
    (b.upcast(), own, Rc::new(refresh))
}

/// The right button and the keys of the table.
fn line_menu(tool: &Rc<dyn Tool>, table: &Table, shown: &Rc<RefCell<HashMap<gtk::ListItem, Cell>>>, tell: Tell) {
    let Table(list, selection) = table;
    let actions = gio::SimpleActionGroup::new();
    let act = gio::SimpleAction::new("act", Some(glib::VariantTy::STRING));
    let (t, s, say) = (Rc::downgrade(tool), Table::clone(table), tell.clone());
    act.connect_activate(move |_, id| {
        if let (Some(t), Some(id)) = (t.upgrade(), id.and_then(|v| v.str())) {
            t.act(id, &s.chosen(), &say);
        }
    });
    actions.add_action(&act);
    list.insert_action_group("line", Some(&actions));
    let (t, s) = (Rc::downgrade(tool), Table::clone(table));
    let popup = Rc::new(move |x: f64, y: f64| {
        let Some(t) = t.upgrade() else { return };
        let menu = gio::Menu::new();
        for (id, label) in t.menu(&s.chosen()) {
            menu.append(Some(label), Some(&format!("line.act::{id}")));
        }
        if menu.n_items() > 0 {
            crate::menus::popup_at(&s.0, &menu, x, y);
        }
    });
    let click = gtk::GestureClick::builder().button(3).build();
    let (s, l, items, p) = (selection.clone(), list.downgrade(), shown.clone(), popup.clone());
    click.connect_pressed(move |_, _, x, y| {
        let Some(l) = l.upgrade() else { return };
        // The line under the pointer; its cells know where they are.
        let hit = items.borrow().iter().find(|(_, c)| {
            let row = std::iter::successors(c.label.parent(), |w| w.parent()).find(|w| w.type_().name() == "GtkColumnViewRowWidget");
            c.label.is_mapped() && row.and_then(|r| r.compute_bounds(&l)).is_some_and(|b| b.contains_point(&gtk::graphene::Point::new(x as f32, y as f32)))
        }).map(|(i, _)| i.position());
        let Some(at) = hit.filter(|n| *n != gtk::INVALID_LIST_POSITION) else { return };
        if !s.is_selected(at) {
            s.select_item(at, true);
        }
        p(x, y);
    });
    list.add_controller(click);
    let keys = gtk::EventControllerKey::builder().propagation_phase(gtk::PropagationPhase::Capture).build();
    let (t, s) = (Rc::downgrade(tool), Table::clone(table));
    keys.connect_key_pressed(move |_, key, _, state| {
        let Some(t) = t.upgrade() else { return glib::Propagation::Proceed };
        let lines = s.chosen();
        if lines.is_empty() {
            return glib::Propagation::Proceed;
        }
        match key {
            gdk::Key::space if t.checks() => t.act("check", &lines, &tell),
            gdk::Key::Menu => popup(0.0, 0.0),
            gdk::Key::F10 if state.contains(gdk::ModifierType::SHIFT_MASK) => popup(0.0, 0.0),
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    });
    list.add_controller(keys);
}

/// Ask for a name, and tell the tool.
fn ask(tool: Rc<dyn Tool>, tell: Tell, parent: &impl IsA<gtk::Widget>, title: &str, value: &str) {
    let button = title.split(' ').next().unwrap_or("Save");
    let entry = gtk::Entry::builder().text(value).activates_default(true).build();
    let d = adw::AlertDialog::builder().heading(title).extra_child(&entry).close_response("cancel").default_response("ok").build();
    d.add_responses(&[("cancel", "Cancel"), ("ok", button)]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    let weak = d.downgrade();
    entry.connect_changed(move |e| {
        if let Some(d) = weak.upgrade() {
            d.set_response_enabled("ok", !e.text().trim().is_empty());
        }
    });
    let parent = parent.clone().upcast::<gtk::Widget>();
    glib::spawn_future_local(async move {
        if d.choose_future(Some(&parent)).await == "ok" {
            tool.answered(entry.text().trim(), &tell);
        }
    });
}

pub fn present(ctx: &Rc<Ctx>, tool: Rc<dyn Tool>) {
    let cancel = gtk::Button::with_label("Close");
    let go = gtk::Button::builder().css_classes(["suggested-action"]).build();
    let bar = adw::HeaderBar::builder().show_end_title_buttons(false).show_start_title_buttons(false).build();
    bar.pack_start(&cancel);
    bar.pack_end(&go);
    let status = gtk::Label::builder().xalign(0.0).wrap(true).build();
    let body = layout::body();
    let view = adw::ToolbarView::builder().content(&body).build();
    view.add_top_bar(&bar);
    let has_table = !tool.columns().is_empty();
    let further: Vec<(&'static str, gtk::Button)> = tool.buttons().into_iter().map(|(id, text, _)| (id, gtk::Button::with_label(text))).collect();
    let dialog = adw::Dialog::builder().title(tool.title()).child(&view).default_widget(&go).build();
    layout::size(&dialog, tool.window());

    // What the window shows changes in one place, which the table needs to exist.
    let update: Rc<RefCell<Rc<dyn Fn()>>> = Rc::new(RefCell::new(Rc::new(|| {})));
    let form: Rc<RefCell<Option<Rows>>> = Rc::default();
    let tell: Tell = {
        let (update, weak, ctx, form) = (Rc::downgrade(&update), dialog.downgrade(), ctx.clone(), form.clone());
        let me = Rc::downgrade(&tool);
        let own: Rc<RefCell<std::rc::Weak<dyn Fn(News)>>> = Rc::new(RefCell::new(std::rc::Weak::<fn(News)>::new()));
        let (mine, weak2) = (own.clone(), weak.clone());
        let show = move || {
            if let Some(f) = update.upgrade().map(|u| u.borrow().clone()) {
                f();
            }
        };
        let close = move || {
            if let Some(d) = weak.upgrade() {
                d.force_close();
            }
        };
        let tell: Tell = Rc::new(move |news| match news {
            News::Changed => show(),
            News::Options => {
                let rows = form.borrow().clone();
                if let Some(r) = rows {
                    r.reload();
                }
                show();
            }
            News::Close => close(),
            News::Started => {
                close();
                if let Some(a) = ctx.toasts.root().and_downcast::<gtk::ApplicationWindow>().and_then(|w| w.lookup_action("show-transfers")) {
                    a.change_state(&true.to_variant());
                }
            }
            News::Replace(tool) => {
                close();
                present(&ctx, tool);
            }
            News::Ask { title, value } => {
                if let (Some(t), Some(tell), Some(d)) = (me.upgrade(), mine.borrow().upgrade(), weak2.upgrade()) {
                    ask(t, tell, &d, &title, &value);
                }
            }
            News::Transfer { items, dest, taken, is_move } => {
                close();
                crate::fileops::transfer(&ctx, items, dest, taken, is_move);
            }
            News::Open(files, with) => {
                close();
                crate::edit::open(&ctx, files, with);
            }
            News::Done(dir, name) => {
                close();
                for t in ctx.all_tabs().into_iter().filter(|t| *t.loc.borrow() == dir) {
                    match &name {
                        Some(n) if ctx.active_tab().is_some_and(|a| Rc::ptr_eq(&a, &t)) => t.reload_selecting(n),
                        _ => t.reload(),
                    }
                }
            }
            News::Failed(errors) => crate::info::show_errors(&errors, ctx.toasts.root().as_ref()),
            News::Show(dir, name) => {
                close();
                if let Some(t) = ctx.active_tab() {
                    t.navigate_selecting(dir, &name);
                }
            }
        });
        *own.borrow_mut() = Rc::downgrade(&tell);
        tell
    };
    let rows = Rows::form(Rc::new(RefCell::new(Options(tool.clone()))), {
        let tell = tell.clone();
        move || tell(News::Changed)
    });
    *form.borrow_mut() = Some(rows.clone());
    let all = tool.rows();
    let first = all.iter().find(|r| r.kind != Shape::Example).map(|r| r.id.clone());
    let columns = if tool.halves() { 2 } else { 1 };
    if !all.is_empty() {
        let options = gtk::Box::builder().spacing(layout::units(2)).homogeneous(true).build();
        let groups: Vec<_> = (0..columns).map(|_| adw::PreferencesGroup::new()).collect();
        for (i, r) in all.iter().enumerate() {
            groups[i % columns].add(&rows.row(r));
        }
        groups.iter().for_each(|g| options.append(g));
        if has_table {
            body.append(&gtk::ScrolledWindow::builder().child(&options).propagate_natural_height(true).hscrollbar_policy(gtk::PolicyType::Never).build());
        } else {
            // The window is as high as this form. In a scrolled window it was cut off beside a text that can wrap.
            body.append(&options);
        }
    }
    let (table, show_table): (Option<Table>, Rc<dyn Fn()>) = if has_table {
        let (w, table, show) = table(&tool, tell.clone());
        body.append(&w);
        (Some(table), show)
    } else {
        (None, Rc::new(|| {}))
    };
    if further.is_empty() {
        body.append(&status);
    } else {
        let line = layout::line(1);
        status.set_hexpand(true);
        line.append(&status);
        for (id, b) in &further {
            let (t, tell, id, table) = (Rc::downgrade(&tool), tell.clone(), *id, table.clone());
            b.connect_clicked(move |_| {
                if let Some(t) = t.upgrade() {
                    t.act(id, &table.as_ref().map(Table::chosen).unwrap_or_default(), &tell);
                }
            });
            line.append(b);
        }
        body.append(&line);
    }
    let (t, g) = (Rc::downgrade(&tool), go.clone());
    *update.borrow_mut() = Rc::new(move || {
        let Some(tool) = t.upgrade() else { return };
        show_table();
        let text = tool.status();
        status.set_visible(!text.is_empty() || !further.is_empty());
        for ((_, b), (_, _, possible)) in further.iter().zip(tool.buttons()) {
            b.set_sensitive(possible);
        }
        status.set_label(&text);
        let (text, possible) = tool.button();
        g.set_visible(!text.is_empty());
        g.set_label(&text);
        g.set_sensitive(possible);
    });
    tell(News::Changed);
    let weak = dialog.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(d) = weak.upgrade() {
            d.close();
        }
    });
    let (t, say) = (tool.clone(), tell.clone());
    go.connect_clicked(move |_| t.clone().press(say.clone()));
    let begin = tool.clone();
    // The update lives as long as the window.
    dialog.connect_closed(move |_| {
        tool.close();
        form.borrow_mut().take();
        *update.borrow_mut() = Rc::new(|| {});
    });
    dialog.present(ctx.toasts.root().as_ref());
    glib::idle_add_local_once(move || match (first, table) {
        (Some(id), _) => rows.focus(&id),
        // Only a table: the first line can be used at once.
        (None, Some(t)) if t.1.n_items() > 0 => {
            t.0.grab_focus();
            t.0.scroll_to(0, None, gtk::ListScrollFlags::FOCUS | gtk::ListScrollFlags::SELECT, None);
        }
        _ => {}
    });
    begin.begin(tell);
}
