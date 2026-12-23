//! File operations started from the panes: copy and move to the other pane
//! (F5, F6, drag and drop) with a conflict dialog, delete (F8, Delete), new
//! folder (F7) and rename (F2). Copies, moves and deletes go through the job
//! queue; new folder and rename are immediate.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::layout;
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
    let d = adw::Dialog::builder().title(title).child(&view).default_widget(&copy).build();
    layout::size(&d, "form");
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

/// Ctrl+F5, Ctrl+F6: into a folder that is typed or chosen.
pub fn copy_to(ctx: &Rc<Ctx>, is_move: bool) {
    let Some(tab) = ctx.active_tab() else { return };
    let items = items_of(&tab, &tab.selected_entries());
    if items.is_empty() {
        return ctx.toast("Select files or folders first");
    }
    let tabs = ctx.other().current().into_iter().chain(ctx.all_tabs()).map(|t| t.loc.borrow().clone()).collect();
    crate::toolwin::present(ctx, shellship_model::copyto::CopyTo::open(&tab.loc.borrow(), items, tabs, is_move));
}

/// Choose the program for the selected files.
pub fn open_with(ctx: &Rc<Ctx>) {
    let Some(tab) = ctx.active_tab() else { return };
    let files: Vec<_> = tab.selected_entries().iter().filter(|e| !e.is_dir).map(|e| tab.loc.borrow().join(&e.name)).collect();
    if files.is_empty() {
        return ctx.toast("Select a file first");
    }
    crate::toolwin::present(ctx, shellship_model::programs::OpenWith::open(files));
}

/// Copy or move `items` into `dest`, asking first about names already there.
pub fn transfer(ctx: &Rc<Ctx>, items: Vec<Item>, dest: Location, taken: HashSet<String>, is_move: bool) {
    start(ctx, items, dest, taken, is_move, None);
}

fn start(ctx: &Rc<Ctx>, items: Vec<Item>, dest: Location, taken: HashSet<String>, is_move: bool, form: Option<&Form>) {
    started(ctx, shellship_model::fileops::transfer(items, &dest, taken, is_move, form));
}

/// Say why nothing started, or ask about names that are taken.
fn started(ctx: &Rc<Ctx>, start: Start) {
    let q = match start {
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
async fn ask_name(ctx: &Ctx, tab: &Tab, heading: &str, button: &str, initial: &str, rename: bool, stem: bool, taken: &HashSet<String>) -> Option<String> {
    let d = adw::AlertDialog::builder().heading(heading).build();
    let entry = gtk::Entry::builder().text(initial).activates_default(true).build();
    let note = gtk::Label::builder().css_classes(["error", "caption"]).xalign(0.0).visible(false).build();
    let b = layout::column(1);
    b.append(&entry);
    b.append(&note);
    d.set_extra_child(Some(&b));
    d.add_responses(&[("cancel", "Cancel"), ("ok", button)]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("ok"));
    d.set_close_response("cancel");
    let check = {
        let (d, note, dir, taken, initial) = (d.clone(), note.clone(), tab.loc.borrow().clone(), taken.clone(), initial.to_string());
        move |e: &gtk::Entry| {
            let t = e.text();
            let problem = shellship_model::fileops::name_problem(&dir, &t, &initial, rename, &taken);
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
    create(ctx, "New Folder", shellship_model::fileops::new_folder_name, |tab, name| Box::pin(async move { shellship_model::fileops::make_folder(&tab.loc.borrow().join(&name)).await }));
}

/// Shift+F7.
pub fn new_file(ctx: &Rc<Ctx>) {
    create(ctx, "New File", shellship_model::fileops::new_file_name, |tab, name| Box::pin(async move { shellship_model::fileops::make_file(&tab.loc.borrow().join(&name)).await }));
}

/// Ctrl+Shift+N: the selected files go into a new folder.
pub fn new_folder_with(ctx: &Rc<Ctx>) {
    let Some(tab) = ctx.active_tab() else { return };
    let items = items_of(&tab, &tab.selected_entries());
    if items.is_empty() {
        return ctx.toast("Select files or folders first");
    }
    create(ctx, "New Folder With Selection", shellship_model::fileops::new_folder_name, move |tab, name| Box::pin(async move { shellship_model::fileops::make_folder_with(&tab.loc.borrow(), &name, items).await }));
}

type Made = std::pin::Pin<Box<dyn Future<Output = Result<(), String>>>>;

/// Ask for a name in the active folder, and make what has it.
fn create(ctx: &Rc<Ctx>, heading: &'static str, suggest: fn(&Location, &HashSet<String>) -> String, make: impl FnOnce(Rc<Tab>, String) -> Made + 'static) {
    let Some(tab) = ctx.active_tab() else { return };
    let ctx = ctx.clone();
    glib::spawn_future_local(async move {
        let taken = tab.all_names();
        let name = suggest(&tab.loc.borrow(), &taken);
        let Some(name) = ask_name(&ctx, &tab, heading, "Create", &name, false, false, &taken).await else { return };
        match make(tab.clone(), name.clone()).await {
            Ok(()) => tab.reload_selecting(&name),
            Err(e) => ctx.toast(&format!("Can't create “{name}”: {e}")),
        }
    });
}

/// A symbolic link in the active folder, to the item if one is selected.
pub fn new_link(ctx: &Rc<Ctx>) {
    let Some(tab) = ctx.active_tab() else { return };
    let dir = tab.loc.borrow().clone();
    let to = match tab.selected_entries().as_slice() {
        [one] => Some(dir.join(&one.name)),
        _ => None,
    };
    crate::toolwin::present(ctx, shellship_model::links::Link::new(&dir, to.as_ref(), tab.all_names()));
}

/// Pack the selected items into an archive.
pub fn compress(ctx: &Rc<Ctx>) {
    let Some(tab) = ctx.active_tab() else { return };
    let entries = tab.selected_entries();
    if entries.is_empty() {
        ctx.toast("Select files or folders first");
        return;
    }
    crate::toolwin::present(ctx, shellship_model::archives::Compress::open(&tab.loc.borrow(), entries, tab.all_names()));
}

/// Extract the selected archives into their folder.
pub fn extract(ctx: &Rc<Ctx>) {
    let Some(tab) = ctx.active_tab() else { return };
    let dir = tab.loc.borrow().clone();
    if !shellship_model::archives::extract(&dir, &tab.selected_entries()) {
        ctx.toast("Select an archive first");
    }
}

/// The link that is selected alone.
fn selected_link(ctx: &Rc<Ctx>) -> Option<(Rc<Tab>, String)> {
    let tab = ctx.active_tab()?;
    match tab.selected_entries().as_slice() {
        [one] if one.is_link => Some((tab.clone(), one.name.clone())),
        _ => {
            ctx.toast("Select a symbolic link first");
            None
        }
    }
}

pub fn change_link(ctx: &Rc<Ctx>) {
    let Some((tab, name)) = selected_link(ctx) else { return };
    let (ctx, dir) = (ctx.clone(), tab.loc.borrow().clone());
    glib::spawn_future_local(async move {
        match shellship_model::fileops::link_target(&dir.join(&name)).await {
            Ok(target) => crate::toolwin::present(&ctx, shellship_model::links::Link::change(&dir, &name, target)),
            Err(e) => ctx.toast(&format!("Can't read “{name}”: {e}")),
        }
    });
}

pub fn show_original(ctx: &Rc<Ctx>) {
    let Some((tab, name)) = selected_link(ctx) else { return };
    let (ctx, link) = (ctx.clone(), tab.loc.borrow().join(&name));
    glib::spawn_future_local(async move {
        match shellship_model::fileops::original(&link).await {
            Ok((dir, name)) => tab.navigate_selecting(dir, &name),
            Err(e) => ctx.toast(&e),
        }
    });
}

/// Two files in the program that compares them.
pub fn compare(ctx: &Rc<Ctx>) {
    let (Some(a), b) = (ctx.active_tab(), ctx.other().current()) else { return };
    let files = |t: &Tab| t.selected_entries().iter().filter(|e| !e.is_dir).map(|e| t.loc.borrow().join(&e.name)).collect::<Vec<_>>();
    let there = b.as_ref().map(|t| files(t)).unwrap_or_default();
    let same = |name: &str| b.as_ref().filter(|t| t.file_names().contains(name)).map(|t| t.loc.borrow().join(name));
    match shellship_model::edit::pair(&files(&a), &there, same) {
        Ok(two) => crate::edit::open(ctx, two, crate::edit::With::Compare),
        Err(why) => ctx.toast(why),
    }
}

fn clipboard() -> gtk::gdk::Clipboard {
    gtk::gdk::Display::default().expect("display").clipboard()
}

/// Ctrl+C and Ctrl+X: the selected files, also for other programs.
pub fn to_clipboard(ctx: &Rc<Ctx>, cut: bool) {
    let Some(tab) = ctx.active_tab() else { return };
    let items = items_of(&tab, &tab.selected_entries());
    if items.is_empty() {
        return ctx.toast("Select files or folders first");
    }
    let all: Vec<_> = shellship_model::clipboard::offer(&items, cut).into_iter().map(|(form, text)| gtk::gdk::ContentProvider::for_bytes(form, &glib::Bytes::from_owned(text.into_bytes()))).collect();
    if clipboard().set_content(Some(&gtk::gdk::ContentProvider::new_union(&all))).is_ok() {
        let what = if let [one] = items.as_slice() { format!("“{}”", one.target_name) } else { format!("{} items", items.len()) };
        ctx.toast(&format!("{} {what}. Paste with Ctrl+V", if cut { "Cut" } else { "Copied" }));
    }
}

/// Ctrl+V: files into the active folder, or go to a path or URL.
pub fn paste(ctx: &Rc<Ctx>) {
    use shellship_model::clipboard::{FORMS, Pasted};
    let Some(tab) = ctx.active_tab() else { return };
    let ctx = ctx.clone();
    glib::spawn_future_local(async move {
        let board = clipboard();
        let mut found = std::collections::HashMap::new();
        for form in FORMS {
            let text = if form == "text/plain" {
                board.read_text_future().await.ok().flatten().map(|t| t.to_string())
            } else if board.formats().contain_mime_type(form) {
                match board.read_future(&[form], glib::Priority::DEFAULT).await {
                    Ok((stream, _)) => read_all(&stream).await,
                    Err(_) => None,
                }
            } else {
                None
            };
            if let Some(t) = text {
                found.insert(form, t);
            }
        }
        let here = tab.loc.borrow().clone();
        match shellship_model::clipboard::paste(|f| found.get(f).cloned(), &here) {
            Pasted::Items(items, cut) => {
                let start = shellship_model::clipboard::insert(items, cut, &here, tab.all_names());
                // What was cut is moved once.
                if cut && matches!(start, Start::Queued | Start::Ask(_)) {
                    let _ = board.set_content(None::<&gtk::gdk::ContentProvider>);
                }
                started(&ctx, start);
            }
            Pasted::Place(place) => match shellship_model::clipboard::resolve(place).await {
                Ok((dir, Some(name))) => tab.navigate_selecting(dir, &name),
                Ok((dir, None)) => tab.navigate(dir),
                Err(e) => ctx.toast(&e),
            },
            Pasted::Nothing => ctx.toast("The clipboard has no files, path or URL"),
        }
    });
}

async fn read_all(stream: &gtk::gio::InputStream) -> Option<String> {
    let mut all = Vec::new();
    loop {
        let part = stream.read_bytes_future(64 << 10, glib::Priority::DEFAULT).await.ok()?;
        if part.is_empty() {
            return String::from_utf8(all).ok();
        }
        all.extend_from_slice(&part);
    }
}

/// F2: rename the selected item, or several at once.
pub fn rename(ctx: &Rc<Ctx>) {
    let Some(tab) = ctx.active_tab() else { return };
    let entries = tab.selected_entries();
    let [entry] = entries.as_slice() else {
        if entries.is_empty() {
            ctx.toast("Select a file or folder to rename");
        } else {
            crate::toolwin::present(ctx, shellship_model::renames::Renames::open(&tab.loc.borrow(), entries, tab.all_names()));
        }
        return;
    };
    let old = entry.name.clone();
    let is_dir = entry.is_dir;
    let ctx = ctx.clone();
    glib::spawn_future_local(async move {
        let taken = tab.all_names();
        let Some(new) = ask_name(&ctx, &tab, &format!("Rename “{old}”"), "Rename", &old, true, !is_dir, &taken).await else { return };
        let dir = tab.loc.borrow().clone();
        match shellship_model::fileops::rename(&dir, &old, &new).await {
            Ok(()) => tab.reload_selecting(&new),
            Err(e) => ctx.toast(&format!("Can't rename “{old}”: {e}")),
        }
    });
}
