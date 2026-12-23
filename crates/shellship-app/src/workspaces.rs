//! Workspaces: named sets of tabs for both panes, saved and reopened.

use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::layout;
use crate::pane::Ctx;
use crate::settings::{self, Change, Workspace};

pub fn open_workspace(ctx: &Rc<Ctx>, ws: &Workspace) {
    for (i, (tabs, selected)) in ws.panes.iter().enumerate().take(2) {
        ctx.pane(i).replace_tabs(tabs, *selected);
    }
    ctx.activate(ws.active as usize);
    ctx.toast(&format!("Opened workspace “{}”", ws.name));
}

fn fill(ctx: &Rc<Ctx>, group: &adw::PreferencesGroup, dialog: &adw::Dialog, rows: &Rc<std::cell::RefCell<Vec<gtk::Widget>>>) {
    for r in rows.borrow_mut().drain(..) {
        group.remove(&r);
    }
    let all = settings::get().workspaces;
    if all.is_empty() {
        let r = adw::ActionRow::builder().title("No workspaces yet").build();
        group.add(&r);
        rows.borrow_mut().push(r.upcast());
    }
    for ws in all {
        let summary: Vec<String> = ws.panes.iter().flat_map(|(t, _)| t.iter().filter_map(|x| shellship_model::tablook::location(x)).map(|l| l.display())).take(4).collect();
        let n: usize = ws.panes.iter().map(|(t, _)| t.len()).sum();
        let row = adw::ActionRow::builder().title(glib::markup_escape_text(&ws.name)).subtitle(glib::markup_escape_text(&format!("{n} tabs: {}", summary.join(", ")))).activatable(true).build();
        let del = gtk::Button::builder().icon_name("user-trash-symbolic").tooltip_text("Delete").valign(gtk::Align::Center).css_classes(["flat"]).build();
        let name = ws.name.clone();
        let (c, g, d, r) = (ctx.clone(), group.clone(), dialog.clone(), rows.clone());
        del.connect_clicked(move |_| {
            let (name, c, g, d, r) = (name.clone(), c.clone(), g.clone(), d.clone(), r.clone());
            glib::spawn_future_local(async move {
                if crate::connect::confirm_remove(&d, &name, "").await {
                    settings::update(Change::Session, |s| s.workspaces.retain(|w| w.name != name));
                    fill(&c, &g, &d, &r);
                }
            });
        });
        row.add_suffix(&del);
        row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        let (c, d) = (ctx.clone(), dialog.clone());
        row.connect_activated(move |_| {
            d.close();
            open_workspace(&c, &ws);
        });
        group.add(&row);
        rows.borrow_mut().push(row.upcast());
    }
}

pub fn dialog(ctx: &Rc<Ctx>) {
    let page = adw::PreferencesPage::new();
    let saved = adw::PreferencesGroup::builder().title("Workspaces").build();
    let save = adw::PreferencesGroup::builder().title("Save the Current Tabs").build();
    let name = adw::EntryRow::builder().title("Name").show_apply_button(true).build();
    save.add(&name);
    page.add(&saved);
    page.add(&save);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&page));
    let dialog = adw::Dialog::builder().title("Workspaces").child(&view).build();
    layout::size(&dialog, "workspaces");
    let rows: Rc<std::cell::RefCell<Vec<gtk::Widget>>> = Rc::default();
    fill(ctx, &saved, &dialog, &rows);
    let (c, g, d, r) = (ctx.clone(), saved.clone(), dialog.clone(), rows.clone());
    name.connect_apply(move |e| {
        let n = e.text().trim().to_string();
        if n.is_empty() {
            return;
        }
        let ws = Workspace { name: n.clone(), panes: c.session(), active: c.active_index() as u32 };
        settings::update(Change::Session, |s| {
            s.workspaces.retain(|w| w.name != n);
            s.workspaces.push(ws);
        });
        e.set_text("");
        fill(&c, &g, &d, &r);
    });
    dialog.present(ctx.toasts.root().as_ref());
    name.grab_focus();
}
