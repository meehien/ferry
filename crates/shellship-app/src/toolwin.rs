//! The window of any shellship_model::tool::Tool: its options, the table of what
//! they lead to, the line about it and the button.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use shellship_model::options::Row;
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

fn show_line(labels: &gtk::Box, line: &Line) {
    let mut at = labels.first_child();
    for text in &line.cells {
        let Some(l) = at.and_downcast::<gtk::Label>() else { return };
        l.set_label(text);
        l.set_css_classes(match line.mark {
            Mark::None => &[],
            Mark::Dim => &["dim-label"],
            Mark::Problem => &["error"],
        });
        at = l.next_sibling();
    }
    labels.set_tooltip_text(Some(line.hint.as_str()).filter(|h| !h.is_empty()));
}

/// One line of labels of the same width.
fn cells(n: usize) -> gtk::Box {
    let b = gtk::Box::builder().homogeneous(true).spacing(12).margin_start(6).margin_end(6).build();
    for _ in 0..n {
        b.append(&gtk::Label::builder().xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::Middle).build());
    }
    b
}

/// The table, and what shows its present lines.
fn table(tool: &Rc<dyn Tool>, tell: Tell) -> (gtk::Widget, Rc<dyn Fn()>) {
    let heads = tool.columns();
    // The items are only places in the table.
    let model = gtk::StringList::new(&[]);
    let shown: Rc<RefCell<HashMap<gtk::ListItem, gtk::Box>>> = Rc::default();
    let factory = gtk::SignalListItemFactory::new();
    let (s, n) = (shown.clone(), heads.len());
    factory.connect_setup(move |_, item| {
        if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
            let b = cells(n);
            item.set_child(Some(&b));
            s.borrow_mut().insert(item.clone(), b);
        }
    });
    let (s, t) = (shown.clone(), tool.clone());
    factory.connect_bind(move |_, item| {
        if let Some(item) = item.downcast_ref::<gtk::ListItem>()
            && let Some(b) = s.borrow().get(item)
        {
            show_line(b, &t.line(item.position() as usize));
        }
    });
    let s = shown.clone();
    factory.connect_teardown(move |_, item| {
        if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
            s.borrow_mut().remove(item);
        }
    });
    let list = gtk::ListView::builder().model(&gtk::SingleSelection::builder().model(&model).autoselect(false).can_unselect(true).build()).factory(&factory).css_classes(["rich-list"]).build();
    let t = tool.clone();
    list.connect_activate(move |_, n| t.open(n as usize, &tell));
    let head = cells(heads.len());
    head.set_margin_top(6);
    head.set_margin_bottom(6);
    // As far in as the rows of the list.
    head.set_margin_start(18);
    head.set_margin_end(18);
    head.add_css_class("heading");
    show_line(&head, &Line { cells: heads.iter().map(|h| h.to_string()).collect(), ..Line::default() });
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).css_classes(["card"]).overflow(gtk::Overflow::Hidden).build();
    b.append(&head);
    b.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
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
        for (item, b) in shown.borrow().iter() {
            if item.position() < now {
                show_line(b, &tool.line(item.position() as usize));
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
    let tell: Tell = {
        let (update, weak, ctx) = (Rc::downgrade(&update), dialog.downgrade(), ctx.clone());
        Rc::new(move |news| match news {
            News::Changed => {
                if let Some(f) = update.upgrade().map(|u| u.borrow().clone()) {
                    f();
                }
            }
            News::Done(dir, name) => {
                if let Some(d) = weak.upgrade() {
                    d.force_close();
                }
                for t in ctx.all_tabs().into_iter().filter(|t| *t.loc.borrow() == dir) {
                    match &name {
                        Some(n) if ctx.active_tab().is_some_and(|a| Rc::ptr_eq(&a, &t)) => t.reload_selecting(n),
                        _ => t.reload(),
                    }
                }
            }
            News::Failed(errors) => crate::info::show_errors(&errors, ctx.toasts.root().as_ref()),
            News::Show(dir, name) => {
                if let Some(d) = weak.upgrade() {
                    d.close();
                }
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
    let group = adw::PreferencesGroup::new();
    let all = tool.rows();
    let first = all.first().map(|r| r.id.clone());
    for r in all {
        group.add(&rows.row(&r));
    }
    let form = gtk::ScrolledWindow::builder().child(&group).propagate_natural_height(true).hscrollbar_policy(gtk::PolicyType::Never).build();
    if has_table {
        form.set_max_content_height(330);
    }
    body.append(&form);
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
        *update.borrow_mut() = Rc::new(|| {});
    });
    dialog.present(ctx.toasts.root().as_ref());
    if let Some(id) = first {
        glib::idle_add_local_once(move || rows.focus(&id));
    }
}
