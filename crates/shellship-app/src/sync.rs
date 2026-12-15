//! Compare and Sync: the two panes' folders, recursively. The differences
//! are listed with what ShellShip will do for each (copy →, copy ←, delete),
//! each can be unticked, and Sync queues the rest as ordinary jobs.

use std::collections::BTreeMap;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::fmt;
use crate::jobs::{self, Item, Op};
use crate::pane::Ctx;
use crate::vfs::Location;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Meta {
    pub is_dir: bool,
    pub size: u64,
    pub mtime: Option<i64>,
}

/// Relative path ("a/b.txt") → metadata. Symbolic links are left out.
pub type Tree = BTreeMap<String, Meta>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    LeftToRight,
    RightToLeft,
    Both,
}

#[derive(Clone, Copy, Debug)]
pub struct Opts {
    pub mode: Mode,
    pub delete_orphans: bool,
    pub size_only: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    CopyRight,
    CopyLeft,
    DeleteRight,
    DeleteLeft,
    Conflict,
}

#[derive(Clone, Debug)]
pub struct Diff {
    pub rel: String,
    pub action: Action,
    pub is_dir: bool,
    pub left: Option<Meta>,
    pub right: Option<Meta>,
    pub reason: &'static str,
}

fn same(a: &Meta, b: &Meta, size_only: bool) -> bool {
    if a.size != b.size {
        return false;
    }
    match (size_only, a.mtime, b.mtime) {
        // FAT and some servers keep 2-second times.
        (false, Some(x), Some(y)) => (x - y).abs() <= 2,
        _ => true,
    }
}

/// What to do to make the folders agree.
pub fn compare(left: &Tree, right: &Tree, o: &Opts) -> Vec<Diff> {
    let mut keys: Vec<&String> = left.keys().chain(right.keys()).collect();
    keys.sort();
    keys.dedup();
    let mut out = Vec::new();
    // Folders copied or deleted whole: their contents need no entries.
    let mut covered: Vec<String> = Vec::new();
    for rel in keys {
        if covered.iter().any(|c| rel.starts_with(&format!("{c}/"))) {
            continue;
        }
        let (l, r) = (left.get(rel).copied(), right.get(rel).copied());
        let diff = |action, reason| Diff { rel: rel.clone(), action, is_dir: l.or(r).is_some_and(|m| m.is_dir), left: l, right: r, reason };
        let d = match (l, r, o.mode) {
            (Some(_), None, Mode::LeftToRight | Mode::Both) => Some(diff(Action::CopyRight, "only on the left")),
            (None, Some(_), Mode::RightToLeft | Mode::Both) => Some(diff(Action::CopyLeft, "only on the right")),
            (Some(_), None, Mode::RightToLeft) => o.delete_orphans.then(|| diff(Action::DeleteLeft, "not on the right")),
            (None, Some(_), Mode::LeftToRight) => o.delete_orphans.then(|| diff(Action::DeleteRight, "not on the left")),
            (Some(a), Some(b), _) if a.is_dir != b.is_dir => Some(diff(Action::Conflict, "a file on one side, a folder on the other")),
            (Some(a), Some(b), _) if a.is_dir || same(&a, &b, o.size_only) => None,
            (Some(a), Some(b), mode) => {
                let newer_left = a.mtime.unwrap_or(0) > b.mtime.unwrap_or(0);
                match mode {
                    Mode::LeftToRight => Some(diff(Action::CopyRight, if newer_left { "newer on the left" } else { "differs" })),
                    Mode::RightToLeft => Some(diff(Action::CopyLeft, if !newer_left { "newer on the right" } else { "differs" })),
                    Mode::Both if a.mtime == b.mtime => Some(diff(Action::Conflict, "same date, different size")),
                    Mode::Both if newer_left => Some(diff(Action::CopyRight, "newer on the left")),
                    Mode::Both => Some(diff(Action::CopyLeft, "newer on the right")),
                }
            }
            (None, None, _) => None,
        };
        if let Some(d) = d {
            if d.is_dir && d.action != Action::Conflict {
                covered.push(rel.clone());
            }
            out.push(d);
        }
    }
    out
}

// ---- scanning -----------------------------------------------------------------------------

fn keep(name: &str, hidden: bool) -> bool {
    hidden || !name.starts_with('.')
}

fn scan_local(root: &std::path::Path, recursive: bool, hidden: bool) -> Result<Tree, String> {
    let mut tree = Tree::new();
    let mut dirs = vec![String::new()];
    while let Some(rel) = dirs.pop() {
        let dir = if rel.is_empty() { root.to_path_buf() } else { root.join(&rel) };
        let rd = std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Ok(m) = e.path().symlink_metadata() else { continue };
            if !keep(&name, hidden) || m.file_type().is_symlink() {
                continue;
            }
            let child = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            let mtime = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64);
            tree.insert(child.clone(), Meta { is_dir: m.is_dir(), size: if m.is_dir() { 0 } else { m.len() }, mtime });
            if m.is_dir() && recursive {
                dirs.push(child);
            }
        }
    }
    Ok(tree)
}

async fn scan_remote(session: shellship_core::sftp::Session, root: String, recursive: bool, hidden: bool) -> anyhow::Result<Tree> {
    let mut tree = Tree::new();
    let mut tasks = tokio::task::JoinSet::new();
    let mut queue = vec![String::new()];
    let join = |rel: &str| if rel.is_empty() { root.clone() } else { format!("{}/{rel}", root.trim_end_matches('/')) };
    loop {
        // Up to 16 listings in flight.
        while tasks.len() < 16 {
            let Some(rel) = queue.pop() else { break };
            let (s, path) = (session.clone(), join(&rel));
            tasks.spawn(async move { (rel, s.read_dir(&path).await) });
        }
        let Some(done) = tasks.join_next().await else { break };
        let (rel, entries) = done?;
        for e in entries? {
            if !keep(&e.name, hidden) || e.attrs.is_symlink() {
                continue;
            }
            let child = if rel.is_empty() { e.name.clone() } else { format!("{rel}/{}", e.name) };
            let is_dir = e.attrs.is_dir();
            tree.insert(child.clone(), Meta { is_dir, size: if is_dir { 0 } else { e.attrs.size.unwrap_or(0) }, mtime: e.attrs.mtime.map(i64::from) });
            if is_dir && recursive {
                queue.push(child);
            }
        }
    }
    Ok(tree)
}

pub async fn scan(loc: &Location, recursive: bool, hidden: bool) -> Result<Tree, String> {
    match loc {
        Location::Local(p) => {
            let p = p.clone();
            crate::rt::blocking(move || scan_local(&p, recursive, hidden)).await
        }
        Location::Remote { server, path } => {
            let conn = crate::conn::get(server).await?;
            let (s, root) = (conn.session.clone(), path.clone());
            crate::rt::run(scan_remote(s, root, recursive, hidden)).await.map_err(|e| format!("{e:#}"))
        }
    }
}

// ---- the dialog -------------------------------------------------------------------------------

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
    let hidden = gtk::CheckButton::builder().label("Hidden files").active(ctx.show_hidden.get()).build();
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
        let item = |root: &Location, d: &Diff, m: Option<Meta>| Item { src: root.join(&d.rel), is_dir: d.is_dir, size: m.map(|m| m.size).unwrap_or(0), target_name: d.rel.clone() };
        let pick = |a: Action| chosen.iter().filter(|d| d.action == a).cloned().collect::<Vec<_>>();
        let to_right: Vec<Item> = pick(Action::CopyRight).iter().map(|d| item(&left, d, d.left)).collect();
        let to_left: Vec<Item> = pick(Action::CopyLeft).iter().map(|d| item(&right, d, d.right)).collect();
        let del_right: Vec<Item> = pick(Action::DeleteRight).iter().map(|d| item(&right, d, d.right)).collect();
        let del_left: Vec<Item> = pick(Action::DeleteLeft).iter().map(|d| item(&left, d, d.left)).collect();
        if !to_right.is_empty() {
            jobs::add(Op::Copy, to_right, Some(right.clone()), false);
        }
        if !to_left.is_empty() {
            jobs::add(Op::Copy, to_left, Some(left.clone()), false);
        }
        // Local deletions go to the Trash.
        if !del_right.is_empty() {
            jobs::add(Op::Delete, del_right, None, right.server().is_none());
        }
        if !del_left.is_empty() {
            jobs::add(Op::Delete, del_left, None, left.server().is_none());
        }
        dialog2.close();
        // Show the transfers panel.
        if let Some(a) = ctx2.toasts.root().and_downcast::<gtk::ApplicationWindow>().and_then(|w| w.lookup_action("show-transfers")) {
            a.change_state(&true.to_variant());
        }
    });
    dialog.present(ctx.toasts.root().as_ref());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(items: &[(&str, bool, u64, i64)]) -> Tree {
        items.iter().map(|(p, d, s, m)| (p.to_string(), Meta { is_dir: *d, size: *s, mtime: Some(*m) })).collect()
    }

    #[test]
    fn mirror_and_both_ways() {
        let left = t(&[("a.txt", false, 1, 100), ("dir", true, 0, 0), ("dir/x", false, 5, 100), ("new", true, 0, 0), ("new/y", false, 1, 1), ("same", false, 3, 50), ("conf", false, 1, 1)]);
        let right = t(&[("a.txt", false, 2, 200), ("dir", true, 0, 0), ("dir/x", false, 5, 101), ("old.txt", false, 1, 1), ("same", false, 3, 51), ("conf", true, 0, 0)]);
        let o = Opts { mode: Mode::LeftToRight, delete_orphans: true, size_only: false };
        let d = compare(&left, &right, &o);
        let got: Vec<(String, Action)> = d.iter().map(|d| (d.rel.clone(), d.action)).collect();
        assert_eq!(
            got,
            [
                ("a.txt".to_string(), Action::CopyRight),
                ("conf".into(), Action::Conflict),
                ("new".into(), Action::CopyRight),
                ("old.txt".into(), Action::DeleteRight),
            ]
        );
        // new/y is covered by copying "new" whole; dir/x and same are within 2 s.
        let both = compare(&left, &right, &Opts { mode: Mode::Both, delete_orphans: true, size_only: false });
        let a = both.iter().find(|d| d.rel == "a.txt").unwrap();
        assert_eq!(a.action, Action::CopyLeft);
        assert!(both.iter().any(|d| d.rel == "old.txt" && d.action == Action::CopyLeft));
    }

    #[test]
    fn local_scan() {
        let base = std::env::temp_dir().join(format!("shellship-sync-{}", std::process::id()));
        std::fs::create_dir_all(base.join("d/e")).unwrap();
        std::fs::write(base.join("d/e/f.txt"), b"abc").unwrap();
        std::fs::write(base.join(".hidden"), b"").unwrap();
        let tree = scan_local(&base, true, false).unwrap();
        assert_eq!(tree.keys().cloned().collect::<Vec<_>>(), ["d", "d/e", "d/e/f.txt"]);
        assert_eq!(tree["d/e/f.txt"].size, 3);
        assert_eq!(scan_local(&base, false, true).unwrap().len(), 2);
        std::fs::remove_dir_all(base).unwrap();
    }
}
