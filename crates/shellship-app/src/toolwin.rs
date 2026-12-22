//! The window of any shellship_model::tool::Tool: its options, the table of what
//! they lead to, the line about it and the button.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use shellship_model::options::Row;
use shellship_model::settings;
use shellship_model::tool::{Line, Mark, News, Tell, Tool};
use gtk::glib;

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
    column: usize,
    /// Its text is a name, not a detail.
    name: bool,
}

impl Cell {
    fn show(&self, line: &Line) {
        self.label.set_label(line.cells.get(self.column).map_or("", String::as_str));
        self.label.set_css_classes(match line.mark {
            Mark::None if self.name => &[],
            Mark::None | Mark::Dim => &["meta"],
            Mark::Problem => &["error"],
        });
        self.label.set_tooltip_text(Some(line.hint.as_str()).filter(|h| !h.is_empty()));
    }
}

/// The table, which looks like the list of a pane, and what shows its present lines.
fn table(tool: &Rc<dyn Tool>, tell: Tell) -> (gtk::Widget, Rc<dyn Fn()>) {
    // The items are only places in the table.
    let model = gtk::StringList::new(&[]);
    let shown: Rc<RefCell<HashMap<gtk::ListItem, Cell>>> = Rc::default();
    let selection = gtk::SingleSelection::builder().model(&model).autoselect(false).can_unselect(true).build();
    let list = gtk::ColumnView::builder().model(&selection).reorderable(false).build();
    let names = tool.names();
    for (column, title) in tool.columns().into_iter().enumerate() {
        let factory = gtk::SignalListItemFactory::new();
        let s = shown.clone();
        factory.connect_setup(move |_, item| {
            if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
                let label = gtk::Label::builder().xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::Middle).build();
                item.set_child(Some(&label));
                s.borrow_mut().insert(item.clone(), Cell { label, column, name: column < names });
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
        list.append_column(&gtk::ColumnViewColumn::builder().title(title).factory(&factory).fixed_width(80).expand(true).resizable(true).build());
    }
    let t = Rc::downgrade(tool);
    list.connect_activate(move |_, n| {
        if let Some(t) = t.upgrade() {
            t.open(n as usize, &tell);
        }
    });
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).css_classes(["card", settings::get().view.density.css_class()]).overflow(gtk::Overflow::Hidden).build();
    b.append(&gtk::ScrolledWindow::builder().child(&list).vexpand(true).min_content_height(160).build());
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
    (b.upcast(), Rc::new(refresh))
}

pub fn present(ctx: &Rc<Ctx>, tool: Rc<dyn Tool>) {
    let cancel = gtk::Button::with_label("Close");
    let go = gtk::Button::builder().css_classes(["suggested-action"]).build();
    let bar = adw::HeaderBar::builder().show_end_title_buttons(false).show_start_title_buttons(false).build();
    bar.pack_start(&cancel);
    bar.pack_end(&go);
    let status = gtk::Label::builder().xalign(0.0).wrap(true).build();
    let body = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(10).margin_top(6).margin_bottom(12).margin_start(12).margin_end(12).build();
    let view = adw::ToolbarView::builder().content(&body).build();
    view.add_top_bar(&bar);
    let has_table = !tool.columns().is_empty();
    let dialog = adw::Dialog::builder().title(tool.title()).content_width(if has_table { 760 } else { 520 }).child(&view).default_widget(&go).build();
    if has_table {
        dialog.set_content_height(700);
    }

    // What the window shows changes in one place, which the table needs to exist.
    let update: Rc<RefCell<Rc<dyn Fn()>>> = Rc::new(RefCell::new(Rc::new(|| {})));
    let form: Rc<RefCell<Option<Rows>>> = Rc::default();
    let tell: Tell = {
        let (update, weak, ctx, form) = (Rc::downgrade(&update), dialog.downgrade(), ctx.clone(), form.clone());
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
        Rc::new(move |news| match news {
            News::Changed => show(),
            News::Options => {
                let rows = form.borrow().clone();
                if let Some(r) = rows {
                    r.reload();
                }
                show();
            }
            News::Close => close(),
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
        })
    };
    let rows = Rows::form(Rc::new(RefCell::new(Options(tool.clone()))), {
        let tell = tell.clone();
        move || tell(News::Changed)
    });
    *form.borrow_mut() = Some(rows.clone());
    let group = adw::PreferencesGroup::new();
    let all = tool.rows();
    let first = all.first().map(|r| r.id.clone());
    for r in all {
        group.add(&rows.row(&r));
    }
    let scroll = gtk::ScrolledWindow::builder().child(&group).propagate_natural_height(true).hscrollbar_policy(gtk::PolicyType::Never).build();
    if has_table {
        scroll.set_max_content_height(330);
    }
    body.append(&scroll);
    let show_table: Rc<dyn Fn()> = if has_table {
        let (w, show) = table(&tool, tell.clone());
        body.append(&w);
        show
    } else {
        Rc::new(|| {})
    };
    body.append(&status);
    let (t, g) = (Rc::downgrade(&tool), go.clone());
    *update.borrow_mut() = Rc::new(move || {
        let Some(tool) = t.upgrade() else { return };
        show_table();
        let text = tool.status();
        status.set_visible(!text.is_empty());
        status.set_label(&text);
        let (text, possible) = tool.button();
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
    let t = tool.clone();
    go.connect_clicked(move |_| t.clone().press(tell.clone()));
    // The update lives as long as the window.
    dialog.connect_closed(move |_| {
        tool.close();
        form.borrow_mut().take();
        *update.borrow_mut() = Rc::new(|| {});
    });
    dialog.present(ctx.toasts.root().as_ref());
    if let Some(id) = first {
        glib::idle_add_local_once(move || rows.focus(&id));
    }
}
