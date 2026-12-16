//! Quick Open (Ctrl+P, or typing in the toolbar's search field): fuzzy-find
//! a folder or file in either pane, a favorite, a server or a recently
//! visited folder, and go there. Quick Select (Ctrl+Shift+S): select the
//! active pane's items by pattern.

use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, glib};

use crate::pane::Ctx;
pub use shellship_model::quickopen::*;
use crate::vfs::Location;

/// Quick Open's candidates, from both panes (active first).
fn candidates(ctx: &Ctx) -> Vec<Cand> {
    let panes: Vec<(Location, Vec<crate::vfs::FileEntry>)> = [ctx.active_index(), 1 - ctx.active_index()]
        .into_iter()
        .filter_map(|i| ctx.pane(i).current())
        .map(|t| (t.loc.borrow().clone(), t.entries()))
        .collect();
    shellship_model::quickopen::candidates(&panes, |e| crate::filetype::icon_for(&e.name, false, e.executable()).into())
}

fn go(ctx: &Rc<Ctx>, target: &Target) {
    let Some(tab) = ctx.active_tab() else { return };
    match target {
        Target::Folder(l) => tab.navigate(l.clone()),
        Target::File(dir, name) => tab.navigate_selecting(dir.clone(), name),
    }
    tab_focus(ctx);
}

fn tab_focus(ctx: &Rc<Ctx>) {
    let c = ctx.clone();
    glib::idle_add_local_once(move || c.active_pane().focus());
}

pub fn open(ctx: &Rc<Ctx>, initial: &str) {
    let all = Rc::new(candidates(ctx));
    let entry = gtk::SearchEntry::builder().placeholder_text("Folder, file, favorite or server").text(initial).hexpand(true).build();
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::Single).css_classes(["navigation-sidebar"]).build();
    let scroll = gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).min_content_height(360).vexpand(true).build();
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).margin_start(12).margin_end(12).margin_top(12).margin_bottom(12).build();
    b.append(&entry);
    b.append(&scroll);
    b.append(&gtk::Label::builder().label("↑↓ choose · Enter go · Esc close").css_classes(["caption", "dim-label"]).build());
    let dialog = adw::Dialog::builder().title("Quick Open").content_width(620).content_height(480).child(&b).build();

    let shown: Rc<std::cell::RefCell<Vec<Cand>>> = Rc::default();
    let refill = {
        let (all, list, shown) = (all.clone(), list.clone(), shown.clone());
        move |q: &str| {
            let scored = rank(q, &all, 60);
            while let Some(c) = list.first_child() {
                list.remove(&c);
            }
            let mut sh = shown.borrow_mut();
            sh.clear();
            for c in scored {
                let row = gtk::Box::builder().spacing(10).margin_top(3).margin_bottom(3).build();
                row.append(&gtk::Image::builder().icon_name(c.icon.as_str()).pixel_size(18).build());
                let t = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
                t.append(&gtk::Label::builder().label(&c.title).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::Middle).build());
                t.append(&gtk::Label::builder().label(&c.detail).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::Middle).css_classes(["caption", "dim-label"]).build());
                row.append(&t);
                list.append(&row);
                sh.push(c.clone());
            }
            if let Some(r) = list.row_at_index(0) {
                list.select_row(Some(&r));
            }
        }
    };
    refill(initial);
    let r = refill.clone();
    entry.connect_search_changed(move |e| r(&e.text()));

    let activate = {
        let (ctx, dialog, shown, list) = (ctx.clone(), dialog.clone(), shown.clone(), list.clone());
        move || {
            let Some(i) = list.selected_row().map(|r| r.index()) else { return };
            let Some(c) = shown.borrow().get(i as usize).cloned() else { return };
            dialog.close();
            go(&ctx, &c.target);
        }
    };
    let a = activate.clone();
    entry.connect_activate(move |_| a());
    // Escape closes (a search field would only clear itself).
    let d = dialog.clone();
    entry.connect_stop_search(move |_| {
        d.close();
    });
    let a = activate.clone();
    list.connect_row_activated(move |_, _| a());
    // Arrow keys move through the list while typing.
    // Arrow keys move through the list while the focus stays in the search field.
    let keys = gtk::EventControllerKey::new();
    let (l, sc) = (list.clone(), scroll.clone());
    keys.connect_key_pressed(move |_, key, _, _| {
        let step = match key {
            gdk::Key::Down => 1,
            gdk::Key::Up => -1,
            _ => return glib::Propagation::Proceed,
        };
        let cur = l.selected_row().map(|r| r.index()).unwrap_or(-1);
        if let Some(r) = l.row_at_index((cur + step).max(0)) {
            l.select_row(Some(&r));
            if let Some(b) = r.compute_bounds(&l) {
                sc.vadjustment().clamp_page(b.y() as f64, (b.y() + b.height()) as f64);
            }
        }
        glib::Propagation::Stop
    });
    entry.add_controller(keys);
    dialog.present(ctx.toasts.root().as_ref());
    let e = entry.clone();
    glib::idle_add_local_once(move || {
        e.grab_focus();
        e.set_position(-1);
    });
}

// ---- Quick Select -------------------------------------------------------------------------

pub fn quick_select(ctx: &Rc<Ctx>) {
    let Some(tab) = ctx.active_tab() else { return };
    let d = adw::AlertDialog::builder().heading("Select by Pattern").body("Patterns like *.php or img-??.jpg; several separated by spaces.").build();
    let entry = gtk::Entry::builder().placeholder_text("*.log").activates_default(true).build();
    let mode = gtk::DropDown::from_strings(&["Select only these", "Add to selection", "Remove from selection"]);
    let count = gtk::Label::builder().css_classes(["caption", "dim-label"]).xalign(0.0).build();
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).build();
    b.append(&entry);
    b.append(&mode);
    b.append(&count);
    d.set_extra_child(Some(&b));
    d.add_responses(&[("cancel", "Cancel"), ("select", "Select")]);
    d.set_response_appearance("select", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("select"));
    d.set_close_response("cancel");
    let entries = tab.entries();
    let (c, dd) = (count.clone(), d.clone());
    entry.connect_changed(move |e| {
        let n = entries.iter().filter(|x| matches(&e.text(), &x.name)).count();
        c.set_label(&format!("{n} match{}", if n == 1 { "" } else { "es" }));
        dd.set_response_enabled("select", !e.text().trim().is_empty());
    });
    d.set_response_enabled("select", false);
    let ctx = ctx.clone();
    glib::spawn_future_local(async move {
        if d.choose_future(ctx.toasts.root().as_ref()).await != "select" {
            return;
        }
        let p = entry.text().to_string();
        let n = tab.select_where(mode.selected() as u8, |e| matches(&p, &e.name));
        ctx.toast(&format!("{n} item{} matched “{p}”", if n == 1 { "" } else { "s" }));
        tab_focus(&ctx);
    });
}

