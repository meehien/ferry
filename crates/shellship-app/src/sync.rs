//! Compare and Sync: the two panes' folders, recursively. The differences
//! are listed with what ShellShip will do for each (copy →, copy ←, delete),
//! each can be unticked, and Sync queues the rest as ordinary jobs.

use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::fmt;
use crate::pane::Ctx;
use crate::vfs::Location;

pub use shellship_model::sync::*;

fn describe(m: Option<Meta>) -> String {
    match m {
        None => "—".into(),
        Some(m) if m.is_dir => "folder".into(),
        Some(m) => format!("{} · {}", fmt::human_size(m.size), fmt::time(m.mtime)),
    }
}

fn action_icon(a: Action) -> (&'static str, &'static str) {
    match a {
        Action::CopyRight => ("go-next-symbolic", "Copy to the right"),
        Action::CopyLeft => ("go-previous-symbolic", "Copy to the left"),
        Action::DeleteRight => ("user-trash-symbolic", "Delete on the right"),
        Action::DeleteLeft => ("user-trash-symbolic", "Delete on the left"),
        Action::Conflict => ("dialog-warning-symbolic", "Conflict: left alone"),
    }
}

pub fn dialog(ctx: &Rc<Ctx>) {
    let (Some(lt), Some(rt)) = (ctx.pane(0).current(), ctx.pane(1).current()) else { return };
    let (left, right) = (lt.loc.borrow().clone(), rt.loc.borrow().clone());
    if [&left, &right].iter().any(|l| matches!(l, Location::Remote { path, .. } if path.is_empty())) {
        ctx.toast("Wait until both folders have opened");
        return;
    }

    let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).margin_start(18).margin_end(18).margin_bottom(18).build();
    let paths = gtk::Box::builder().spacing(10).build();
    let side = |label: &str, loc: &Location| {
        let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).build();
        b.append(&gtk::Label::builder().label(label).xalign(0.0).css_classes(["caption", "dim-label"]).build());
        b.append(&gtk::Label::builder().label(loc.display()).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::Middle).css_classes(["heading"]).build());
        b
    };
    paths.append(&side("LEFT", &left));
    paths.append(&gtk::Image::from_icon_name("shellship-sync-symbolic"));
    paths.append(&side("RIGHT", &right));
    content.append(&paths);

    let opts = gtk::Box::builder().spacing(14).build();
    let mode = gtk::DropDown::from_strings(&["Left → Right (mirror)", "Left ← Right (mirror)", "Both ways (newer wins)"]);
    let subfolders = gtk::CheckButton::builder().label("Subfolders").active(true).build();
    let hidden = gtk::CheckButton::builder().label("Hidden files").active(ctx.active_tab().is_none_or(|t| t.view().show_hidden)).build();
    let orphans = gtk::CheckButton::builder().label("Delete items missing from the source").build();
    let size_only = gtk::CheckButton::builder().label("Compare size only").tooltip_text("Ignore modification times").build();
    let compare_btn = gtk::Button::builder().label("Compare").css_classes(["suggested-action"]).build();
    opts.append(&mode);
    opts.append(&subfolders);
    opts.append(&hidden);
    opts.append(&orphans);
    opts.append(&size_only);
    opts.append(&gtk::Box::builder().hexpand(true).build());
    opts.append(&compare_btn);
    content.append(&opts);
    let o = orphans.clone();
    mode.connect_selected_notify(move |m| {
        o.set_sensitive(m.selected() != 2);
    });

    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    let stack = gtk::Stack::builder().vexpand(true).build();
    stack.add_named(&adw::StatusPage::builder().icon_name("shellship-sync-symbolic").title("Compare the Two Panes").description("Choose a direction and press Compare. Nothing changes until you press Sync.").css_classes(["compact"]).build(), Some("start"));
    stack.add_named(&adw::Spinner::builder().width_request(32).height_request(32).halign(gtk::Align::Center).valign(gtk::Align::Center).build(), Some("busy"));
    stack.add_named(&gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).build(), Some("list"));
    let same_page = adw::StatusPage::builder().icon_name("shellship-done-symbolic").title("In Sync").description("Nothing to copy or delete.").css_classes(["compact"]).build();
    stack.add_named(&same_page, Some("same"));
    content.append(&stack);

    let foot = gtk::Box::builder().spacing(10).build();
    let summary = gtk::Label::builder().xalign(0.0).hexpand(true).css_classes(["dim-label"]).build();
    let sync_btn = gtk::Button::builder().label("Sync").css_classes(["suggested-action"]).sensitive(false).build();
    foot.append(&summary);
    foot.append(&sync_btn);
    content.append(&foot);

    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&content));
    let dialog = adw::Dialog::builder().title("Compare and Sync").content_width(980).content_height(680).child(&view).build();

    let diffs: Rc<std::cell::RefCell<Vec<(Diff, gtk::CheckButton)>>> = Rc::default();
    let update_summary = {
        let (diffs, summary, sync_btn) = (diffs.clone(), summary.clone(), sync_btn.clone());
        move || {
            let d = diffs.borrow();
            let chosen: Vec<&Diff> = d.iter().filter(|(_, c)| c.is_active()).map(|(d, _)| d).collect();
            let bytes: u64 = chosen.iter().filter(|d| matches!(d.action, Action::CopyLeft | Action::CopyRight)).filter_map(|d| d.left.or(d.right)).map(|m| m.size).sum();
            let copies = chosen.iter().filter(|d| matches!(d.action, Action::CopyLeft | Action::CopyRight)).count();
            let deletes = chosen.iter().filter(|d| matches!(d.action, Action::DeleteLeft | Action::DeleteRight)).count();
            let conflicts = d.iter().filter(|(d, _)| d.action == Action::Conflict).count();
            let mut s = format!("{copies} to copy ({}), {deletes} to delete", fmt::human_size(bytes));
            if conflicts > 0 {
                s.push_str(&format!(", {conflicts} conflict{} left alone", if conflicts == 1 { "" } else { "s" }));
            }
            summary.set_label(&s);
            sync_btn.set_sensitive(copies + deletes > 0);
        }
    };
    let update_summary = Rc::new(update_summary);

    let run_compare = {
        let (left, right, stack, list, diffs, ctx, us) = (left.clone(), right.clone(), stack.clone(), list.clone(), diffs.clone(), ctx.clone(), update_summary.clone());
        let (mode, subfolders, hidden, orphans, size_only, summary) = (mode.clone(), subfolders.clone(), hidden.clone(), orphans.clone(), size_only.clone(), summary.clone());
        move || {
            let o = Opts {
                mode: [Mode::LeftToRight, Mode::RightToLeft, Mode::Both][mode.selected() as usize],
                delete_orphans: orphans.is_active() && mode.selected() != 2,
                size_only: size_only.is_active(),
            };
            let (rec, hid) = (subfolders.is_active(), hidden.is_active());
            stack.set_visible_child_name("busy");
            summary.set_label("Comparing…");
            let (left, right, stack, list, diffs, ctx, us) = (left.clone(), right.clone(), stack.clone(), list.clone(), diffs.clone(), ctx.clone(), us.clone());
            glib::spawn_future_local(async move {
                let (a, b) = (scan(&left, rec, hid).await, scan(&right, rec, hid).await);
                let (a, b) = match (a, b) {
                    (Ok(a), Ok(b)) => (a, b),
                    (Err(e), _) | (_, Err(e)) => {
                        ctx.toast(&format!("Can't compare: {e}"));
                        stack.set_visible_child_name("start");
                        return;
                    }
                };
                let found = compare(&a, &b, &o);
                while let Some(c) = list.first_child() {
                    list.remove(&c);
                }
                let mut rows = diffs.borrow_mut();
                rows.clear();
                for d in found {
                    let (icon, tip) = action_icon(d.action);
                    let row = adw::ActionRow::builder()
                        .title(glib::markup_escape_text(&format!("{}{}", d.rel, if d.is_dir { "/" } else { "" })))
                        .subtitle(glib::markup_escape_text(&format!("{} · left: {} · right: {}", d.reason, describe(d.left), describe(d.right))))
                        .build();
                    let check = gtk::CheckButton::builder().active(d.action != Action::Conflict).sensitive(d.action != Action::Conflict).valign(gtk::Align::Center).build();
                    row.add_prefix(&check);
                    row.set_activatable_widget(Some(&check));
                    row.add_suffix(&gtk::Image::builder().icon_name(icon).tooltip_text(tip).build());
                    let us2 = us.clone();
                    check.connect_toggled(move |_| us2());
                    list.append(&row);
                    rows.push((d, check));
                }
                let empty = rows.is_empty();
                drop(rows);
                stack.set_visible_child_name(if empty { "same" } else { "list" });
                us();
            });
        }
    };
    compare_btn.connect_clicked(move |_| run_compare());

    let (d2, ctx2, dialog2) = (diffs.clone(), ctx.clone(), dialog.clone());
    sync_btn.connect_clicked(move |_| {
        let chosen: Vec<Diff> = d2.borrow().iter().filter(|(_, c)| c.is_active()).map(|(d, _)| d.clone()).collect();
        queue(&chosen, &left, &right);
        dialog2.close();
        // Show the transfers panel.
        if let Some(a) = ctx2.toasts.root().and_downcast::<gtk::ApplicationWindow>().and_then(|w| w.lookup_action("show-transfers")) {
            a.change_state(&true.to_variant());
        }
    });
    dialog.present(ctx.toasts.root().as_ref());
}

