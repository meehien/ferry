//! File operations started from the panes: copy and move to the other pane
//! (F5, F6, drag and drop) with a conflict dialog, delete (F8, Delete), new
//! folder (F7) and rename (F2). Copies, moves and deletes go through the job
//! queue; new folder and rename are immediate.

use std::collections::HashSet;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::jobs::{self, Item, Op};
use crate::pane::{Ctx, Tab};
use crate::settings;
use crate::vfs::{FileEntry, Location};

fn window(ctx: &Ctx) -> Option<gtk::Widget> {
    ctx.toasts.root().map(|r| r.upcast())
}

pub fn items_of(tab: &Tab, entries: &[FileEntry]) -> Vec<Item> {
    let dir = tab.loc.borrow().clone();
    entries.iter().map(|e| Item { src: dir.join(&e.name), is_dir: e.is_dir, size: e.size, target_name: e.name.clone() }).collect()
}

/// Is `inner` the same as or inside `outer` (same machine)?
fn inside(inner: &Location, outer: &Location) -> bool {
    let (a, b) = (inner.path_string(), outer.path_string());
    inner.server() == outer.server() && (a == b || a.starts_with(&format!("{}/", b.trim_end_matches('/'))))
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

/// Copy or move `items` into `dest`, asking first about names already there.
pub fn transfer(ctx: &Rc<Ctx>, mut items: Vec<Item>, dest: Location, taken: HashSet<String>, is_move: bool) {
    if dest.server().is_some_and(|_| matches!(&dest, Location::Remote { path, .. } if path.is_empty())) {
        ctx.toast("Wait until the server's folder has opened");
        return;
    }
    if let Some(i) = items.iter().find(|i| i.is_dir && inside(&dest, &i.src)) {
        ctx.toast(&format!("Can't copy “{}” into itself", i.target_name));
        return;
    }
    items.retain(|i| i.src.parent().as_ref() != Some(&dest) || !is_move);
    if items.is_empty() {
        return;
    }
    let same_folder = items.iter().all(|i| i.src.parent().as_ref() == Some(&dest));
    let clashes: Vec<String> = items.iter().filter(|i| taken.contains(&i.target_name)).map(|i| i.target_name.clone()).collect();
    let op = if is_move { Op::Move } else { Op::Copy };
    if clashes.is_empty() {
        jobs::add(op, items, Some(dest), false);
        return;
    }
    if same_folder {
        // Duplicating in place: always "Keep Both".
        keep_both(&mut items, &taken);
        jobs::add(op, items, Some(dest), false);
        return;
    }
    let ctx = ctx.clone();
    glib::spawn_future_local(async move {
        let heading = match clashes.as_slice() {
            [one] => format!("“{one}” Already Exists"),
            many => format!("{} Items Already Exist", many.len()),
        };
        let mut names = clashes.iter().take(6).cloned().collect::<Vec<_>>().join(", ");
        if clashes.len() > 6 {
            names.push_str(&format!(" and {} more", clashes.len() - 6));
        }
        let body = format!("In “{}”: {names}.\n\nReplace overwrites files and merges folders.", dest.name());
        let d = adw::AlertDialog::builder().heading(heading).body(body).build();
        d.add_responses(&[("cancel", "Cancel"), ("skip", "Skip"), ("keep", "Keep Both"), ("replace", "Replace")]);
        d.set_response_appearance("replace", adw::ResponseAppearance::Destructive);
        d.set_default_response(Some("keep"));
        d.set_close_response("cancel");
        let answer = d.choose_future(window(&ctx).as_ref()).await;
        match answer.as_str() {
            "skip" => items.retain(|i| !taken.contains(&i.target_name)),
            "keep" => keep_both(&mut items, &taken),
            "replace" => {}
            _ => return,
        }
        if !items.is_empty() {
            jobs::add(op, items, Some(dest), false);
        }
    });
}

fn keep_both(items: &mut [Item], taken: &HashSet<String>) {
    let mut used = taken.clone();
    for i in items.iter_mut() {
        if used.contains(&i.target_name) {
            i.target_name = jobs::keep_both_name(&i.target_name, &used);
        }
        used.insert(i.target_name.clone());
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
    let remote = tab.loc.borrow().server().is_some();
    let trash = !remote && !permanent;
    if trash && !settings::get().confirm_delete {
        jobs::add(Op::Delete, items, None, true);
        return;
    }
    let what = match entries.as_slice() {
        [one] => format!("“{}”", one.name),
        many => format!("{} items", many.len()),
    };
    let (heading, body, button) = if trash {
        (format!("Move {what} to the Trash?"), "You can restore it from the Trash.".to_string(), "Move to Trash")
    } else if remote {
        (format!("Delete {what}?"), format!("This deletes it on {} permanently. Folders are deleted with everything in them.", tab.loc.borrow().server().map(|s| s.label()).unwrap_or_default()), "Delete")
    } else {
        (format!("Delete {what} permanently?"), "It will not go to the Trash.".to_string(), "Delete")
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
            let problem = if t.is_empty() || t == "." || t == ".." {
                Some("Enter a name.")
            } else if t.contains('/') {
                Some("Names can't contain “/”.")
            } else if !(rename && t.as_str() == initial) && taken.contains(t.as_str()) {
                Some("That name is already taken.")
            } else {
                None
            };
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
        let suggestion = if taken.contains("New Folder") { jobs::keep_both_name("New Folder", &taken) } else { "New Folder".into() };
        // An empty "initial" keeps the button enabled for the suggestion.
        let Some(name) = ask_name(&ctx, "New Folder", "Create", &suggestion, false, false, &taken).await else { return };
        let loc = tab.loc.borrow().join(&name);
        let result = match &loc {
            Location::Local(p) => std::fs::create_dir(p).map_err(|e| e.to_string()),
            Location::Remote { server, path } => match crate::conn::get(server).await {
                Ok(c) => {
                    let path = path.clone();
                    crate::rt::run(async move { c.session.mkdir(&path).await }).await.map_err(|e| format!("{e:#}"))
                }
                Err(e) => Err(e),
            },
        };
        match result {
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
        let result = match (dir.join(&old), dir.join(&new)) {
            (Location::Local(a), Location::Local(b)) => std::fs::rename(a, b).map_err(|e| e.to_string()),
            (Location::Remote { server, path: a }, Location::Remote { path: b, .. }) => match crate::conn::get(&server).await {
                Ok(c) => crate::rt::run(async move { c.session.rename(&a, &b).await }).await.map_err(|e| format!("{e:#}")),
                Err(e) => Err(e),
            },
            _ => unreachable!("same folder"),
        };
        match result {
            Ok(()) => tab.reload_selecting(&new),
            Err(e) => ctx.toast(&format!("Can't rename “{old}”: {e}")),
        }
    });
}

// ---- drag and drop ---------------------------------------------------------------------

/// ShellShip's own drag payload: one line per item, "D|size|location" or "F|size|location".
pub fn encode_drag(items: &[Item]) -> String {
    let mut s = String::from("shellship-items\n");
    for i in items {
        s.push_str(&format!("{}|{}|{}\n", if i.is_dir { 'D' } else { 'F' }, i.size, i.src.encode()));
    }
    s
}

pub fn decode_drag(s: &str) -> Option<Vec<Item>> {
    let mut lines = s.lines();
    if lines.next()? != "shellship-items" {
        return None;
    }
    lines
        .map(|l| {
            let (kind, rest) = l.split_once('|')?;
            let (size, loc) = rest.split_once('|')?;
            let src = Location::decode(loc)?;
            Some(Item { target_name: src.name(), is_dir: kind == "D", size: size.parse().ok()?, src })
        })
        .collect()
}

/// Items for local files dropped from another application.
pub fn items_from_files(files: &[std::path::PathBuf]) -> Vec<Item> {
    files
        .iter()
        .filter_map(|p| {
            let m = std::fs::metadata(p).ok()?;
            let src = Location::Local(p.clone());
            Some(Item { target_name: src.name(), is_dir: m.is_dir(), size: m.len(), src })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vfs::Server;

    #[test]
    fn drag_round_trip() {
        let items = vec![
            Item { src: Location::Local("/tmp/a b".into()), is_dir: false, size: 12, target_name: "a b".into() },
            Item { src: Location::Remote { server: Server::new("h"), path: "/srv/x".into() }, is_dir: true, size: 0, target_name: "x".into() },
        ];
        let back = decode_drag(&encode_drag(&items)).unwrap();
        assert_eq!(back.len(), 2);
        assert_eq!(back[0].src, items[0].src);
        assert!(back[1].is_dir);
        assert_eq!(back[1].target_name, "x");
        assert!(decode_drag("something else").is_none());
    }

    #[test]
    fn nesting() {
        let a = Location::Local("/home/u/a".into());
        assert!(inside(&Location::Local("/home/u/a/b".into()), &a));
        assert!(inside(&a, &a));
        assert!(!inside(&Location::Local("/home/u/ab".into()), &a));
        let r = Location::Remote { server: Server::new("h"), path: "/home/u/a/b".into() };
        assert!(!inside(&r, &a));
    }
}
