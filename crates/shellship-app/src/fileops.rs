//! File operations started from the panes: copy and move to the other pane
//! (F5, F6, drag and drop) with a conflict dialog, delete (F8, Delete), new
//! folder (F7) and rename (F2). Copies, moves and deletes go through the job
//! queue; new folder and rename are immediate.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::jobs::{self, Item, Op};
use shellship_model::copying::Form;
use shellship_model::fileops::{Resolve, Start};

pub use shellship_model::fileops::{decode_drag, encode_drag, items_from_files};
use crate::pane::{Ctx, Tab};
use crate::vfs::{FileEntry, Location};

fn window(ctx: &Ctx) -> Option<gtk::Widget> {
    ctx.toasts.root().map(|r| r.upcast())
}

pub fn items_of(tab: &Tab, entries: &[FileEntry]) -> Vec<Item> {
    shellship_model::fileops::items_in(&tab.loc.borrow(), entries)
}

/// F5/F6: the active tab's selection into the other pane's folder.
pub fn copy_to_other(ctx: &Rc<Ctx>, is_move: bool) {
    let (Some(src), Some(dst)) = (ctx.active_tab(), ctx.other().current()) else { return };
    let entries = src.selected_entries();
    if entries.is_empty() {
        ctx.toast("Select files or folders to copy first");
        return;
    }
    let dest = dst.loc.borrow().clone();
    let taken = dst.all_names();
    transfer(ctx, items_of(&src, &entries), dest, taken, is_move);
}

/// Shift+F5: the same with options for this copy alone.
pub fn copy_with_options(ctx: &Rc<Ctx>) {
    let (Some(src), Some(dst)) = (ctx.active_tab(), ctx.other().current()) else { return };
    let items = items_of(&src, &src.selected_entries());
    if items.is_empty() {
        ctx.toast("Select files or folders to copy first");
        return;
    }
    let (dest, taken) = (dst.loc.borrow().clone(), dst.all_names());
    let form = Rc::new(RefCell::new(Form::new(&items, &dest)));
    let rows = crate::optrows::Rows::form(form.clone(), || {});
    let page = adw::PreferencesPage::new();
    let shown = form.borrow().rows();
    for g in rows.groups(&shown, |_| String::new()) {
        page.add(&g);
    }
    let cancel = gtk::Button::with_label("Cancel");
    let copy = gtk::Button::builder().label("Copy").css_classes(["suggested-action"]).build();
    let bar = adw::HeaderBar::builder().show_end_title_buttons(false).show_start_title_buttons(false).build();
    bar.pack_start(&cancel);
    bar.pack_end(&copy);
    let view = adw::ToolbarView::builder().content(&page).build();
    view.add_top_bar(&bar);
    let title = form.borrow().title().to_string();
    let d = adw::Dialog::builder().title(title).content_width(560).content_height(560).child(&view).default_widget(&copy).build();
    let weak = d.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(d) = weak.upgrade() {
            d.close();
        }
    });
    let (weak, c) = (d.downgrade(), ctx.clone());
    copy.connect_clicked(move |_| {
        if let Some(d) = weak.upgrade() {
            d.close();
        }
        start(&c, items.clone(), dest.clone(), taken.clone(), false, Some(&form.borrow()));
    });
    d.present(window(ctx).as_ref());
}

/// Copy or move `items` into `dest`, asking first about names already there.
pub fn transfer(ctx: &Rc<Ctx>, items: Vec<Item>, dest: Location, taken: HashSet<String>, is_move: bool) {
    start(ctx, items, dest, taken, is_move, None);
}

fn start(ctx: &Rc<Ctx>, items: Vec<Item>, dest: Location, taken: HashSet<String>, is_move: bool, form: Option<&Form>) {
    let q = match shellship_model::fileops::transfer(items, &dest, taken, is_move, form) {
        Start::Refuse(why) => return ctx.toast(&why),
        Start::Nothing | Start::Queued => return,
        Start::Ask(q) => q,
    };
    let ctx = ctx.clone();
    glib::spawn_future_local(async move {
        let d = adw::AlertDialog::builder().heading(&q.heading).body(&q.text).build();
        d.add_responses(&[("cancel", "Cancel"), ("skip", "Skip"), ("keep", "Keep Both")]);
        if q.older() {
            d.add_response("older", "Replace Older");
        }
        d.add_response("replace", "Replace");
        d.set_response_appearance("replace", adw::ResponseAppearance::Destructive);
        d.set_default_response(Some("keep"));
        d.set_close_response("cancel");
        q.answer(match d.choose_future(window(&ctx).as_ref()).await.as_str() {
            "skip" => Resolve::Skip,
            "keep" => Resolve::KeepBoth,
            "older" => Resolve::Older,
            "replace" => Resolve::Replace,
            _ => return,
        });
    });
}

/// Ctrl+Shift+D: copies of the selection beside it.
pub fn duplicate(ctx: &Rc<Ctx>) {
    let Some(tab) = ctx.active_tab() else { return };
    let items = items_of(&tab, &tab.selected_entries());
    if let Start::Refuse(why) = shellship_model::fileops::duplicate(items, &tab.loc.borrow(), tab.all_names()) {
        ctx.toast(&why);
    }
}

/// Delete the selection: local files to the trash (Shift: permanently),
/// server files permanently. Asks first unless switched off (trash only).
pub fn delete(ctx: &Rc<Ctx>, permanent: bool) {
    let Some(tab) = ctx.active_tab() else { return };
    let entries = tab.selected_entries();
    if entries.is_empty() {
        return;
    }
    let items = items_of(&tab, &entries);
    let names: Vec<String> = entries.iter().map(|e| e.name.clone()).collect();
    let (trash, question) = shellship_model::fileops::delete_plan(&names, &tab.loc.borrow(), permanent);
    let Some((heading, body, button)) = question else {
        jobs::add(Op::Delete, items, None, trash);
        return;
    };
    let ctx = ctx.clone();
    glib::spawn_future_local(async move {
        let d = adw::AlertDialog::builder().heading(heading).body(body).build();
        d.add_responses(&[("cancel", "Cancel"), ("delete", button)]);
        d.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        d.set_default_response(Some("delete"));
        d.set_close_response("cancel");
        if d.choose_future(window(&ctx).as_ref()).await == "delete" {
            jobs::add(Op::Delete, items, None, trash);
        }
    });
}

/// Ask for a name. `select_stem`: preselect the part before the extension.
/// `rename`: the name must change, and the old name is not "taken".
async fn ask_name(ctx: &Ctx, heading: &str, button: &str, initial: &str, rename: bool, stem: bool, taken: &HashSet<String>) -> Option<String> {
    let d = adw::AlertDialog::builder().heading(heading).build();
    let entry = gtk::Entry::builder().text(initial).activates_default(true).build();
    let note = gtk::Label::builder().css_classes(["error", "caption"]).xalign(0.0).visible(false).build();
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).build();
    b.append(&entry);
    b.append(&note);
    d.set_extra_child(Some(&b));
    d.add_responses(&[("cancel", "Cancel"), ("ok", button)]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("ok"));
    d.set_close_response("cancel");
    let check = {
        let (d, note, taken, initial) = (d.clone(), note.clone(), taken.clone(), initial.to_string());
        move |e: &gtk::Entry| {
            let t = e.text();
            let problem = shellship_model::fileops::name_problem(&t, &initial, rename, &taken);
            note.set_label(problem.unwrap_or(""));
            note.set_visible(problem.is_some() && !t.is_empty());
            d.set_response_enabled("ok", problem.is_none() && !(rename && t.as_str() == initial));
        }
    };
    check(&entry);
    entry.connect_changed(check);
    let e = entry.clone();
    let stem = if stem { initial.rfind('.').filter(|&i| i > 0).unwrap_or(initial.len()) } else { initial.len() };
    glib::idle_add_local_once(move || {
        // Plain grab_focus would select the whole name again.
        e.grab_focus_without_selecting();
        e.select_region(0, stem as i32);
    });
    let answer = d.choose_future(window(ctx).as_ref()).await;
    (answer == "ok").then(|| entry.text().trim().to_string()).filter(|s| !s.is_empty())
}

/// F7.
pub fn new_folder(ctx: &Rc<Ctx>) {
    let Some(tab) = ctx.active_tab() else { return };
    let ctx = ctx.clone();
    glib::spawn_future_local(async move {
        let taken = tab.all_names();
        let suggestion = shellship_model::fileops::new_folder_name(&taken);
        let Some(name) = ask_name(&ctx, "New Folder", "Create", &suggestion, false, false, &taken).await else { return };
        let loc = tab.loc.borrow().join(&name);
        match shellship_model::fileops::make_folder(&loc).await {
            Ok(()) => tab.reload_selecting(&name),
            Err(e) => ctx.toast(&format!("Can't create “{name}”: {e}")),
        }
    });
}

/// F2: rename the selected item.
pub fn rename(ctx: &Rc<Ctx>) {
    let Some(tab) = ctx.active_tab() else { return };
    let entries = tab.selected_entries();
    let [entry] = entries.as_slice() else {
        ctx.toast(if entries.is_empty() { "Select a file or folder to rename" } else { "Select one item to rename" });
        return;
    };
    let old = entry.name.clone();
    let is_dir = entry.is_dir;
    let ctx = ctx.clone();
    glib::spawn_future_local(async move {
        let taken = tab.all_names();
        let Some(new) = ask_name(&ctx, &format!("Rename “{old}”"), "Rename", &old, true, !is_dir, &taken).await else { return };
        let dir = tab.loc.borrow().clone();
        match shellship_model::fileops::rename(&dir, &old, &new).await {
            Ok(()) => tab.reload_selecting(&new),
            Err(e) => ctx.toast(&format!("Can't rename “{old}”: {e}")),
        }
    });
}
