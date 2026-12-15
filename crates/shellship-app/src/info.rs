//! Get Info (Ctrl+I): size (folders counted in the background), dates,
//! owner, and permissions with an editable grid, applied locally or on the
//! server (and to enclosed items if asked).

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::fmt;
use crate::pane::Ctx;
use crate::vfs::{FileEntry, Location};

fn mode_string(m: u32) -> String {
    FileEntry { mode: Some(m), ..Default::default() }.perms()[1..].to_string()
}

async fn chmod(target: &Location, mode: u32, recursive: bool) -> Result<(), String> {
    match target {
        Location::Local(p) => {
            let p = p.clone();
            crate::rt::blocking(move || -> Result<(), String> {
                use std::os::unix::fs::PermissionsExt;
                fn walk(p: &std::path::Path, mode: u32, rec: bool) -> std::io::Result<()> {
                    let m = p.symlink_metadata()?;
                    if m.file_type().is_symlink() {
                        return Ok(());
                    }
                    // Folders keep their x bits where the file mode has r (as chmod -R X would).
                    let eff = if m.is_dir() { mode | ((mode & 0o444) >> 2) } else { mode };
                    std::fs::set_permissions(p, std::fs::Permissions::from_mode(if rec { eff } else { mode }))?;
                    if rec && m.is_dir() {
                        for e in std::fs::read_dir(p)? {
                            walk(&e?.path(), mode, true)?;
                        }
                    }
                    Ok(())
                }
                walk(&p, mode, recursive).map_err(|e| format!("{}: {e}", p.display()))
            })
            .await
        }
        Location::Remote { server, path } => {
            let conn = crate::conn::get(server).await?;
            let path = path.clone();
            crate::rt::run(async move {
                if recursive {
                    let cmd = format!("chmod -R {:o} -- {}", mode, shellship_core::ssh::shell_quote(&path));
                    conn.master.exec(&cmd).await.map(|_| ())
                } else {
                    let attrs = shellship_core::sftp::Attrs { permissions: Some(mode), ..Default::default() };
                    shellship_core::sftp::expect_ok(conn.session.send_setstat(&path, &attrs)?.wait().await?)
                }
            })
            .await
            .map_err(|e| format!("{e:#}"))
        }
    }
}

pub fn dialog(ctx: &Rc<Ctx>) {
    let Some(tab) = ctx.active_tab() else { return };
    let dir = tab.loc.borrow().clone();
    let mut entries = tab.selected_entries();
    let this_folder = entries.is_empty();
    if this_folder {
        // Nothing selected: the folder itself.
        entries.push(FileEntry { name: dir.name(), is_dir: true, ..Default::default() });
    }
    let targets: Vec<Location> = if this_folder { vec![dir.clone()] } else { entries.iter().map(|e| dir.join(&e.name)).collect() };

    let page = adw::PreferencesPage::new();
    let general = adw::PreferencesGroup::new();
    let row = |title: &str, value: &str| {
        let r = adw::ActionRow::builder().title(title).subtitle(glib::markup_escape_text(value)).subtitle_selectable(true).css_classes(["property"]).build();
        general.add(&r);
        r
    };
    let title = match entries.as_slice() {
        [one] => one.name.clone(),
        many => format!("{} items", many.len()),
    };
    row("Where", &if this_folder { dir.parent().map(|p| p.display()).unwrap_or_default() } else { dir.display() });
    if let [one] = entries.as_slice()
        && !this_folder {
            row("Modified", &fmt::time(one.mtime));
            if let Some(o) = &one.owner {
                row("Owner", o);
            }
        }
    let size_row = row("Size", "Counting…");
    page.add(&general);

    // Size in the background (folders can be large).
    let files: u64 = entries.iter().filter(|e| !e.is_dir).map(|e| e.size).sum();
    let dirs: Vec<Location> = targets.iter().zip(&entries).filter(|(_, e)| e.is_dir).map(|(t, _)| t.clone()).collect();
    let weak = size_row.downgrade();
    glib::spawn_future_local(async move {
        let mut total = Some(files);
        let local: Vec<std::path::PathBuf> = dirs.iter().filter_map(|d| match d { Location::Local(p) => Some(p.clone()), _ => None }).collect();
        if !local.is_empty() {
            let n = crate::rt::blocking(move || shellship_core::ops::local_size(&local.iter().map(|p| p.as_path()).collect::<Vec<_>>())).await;
            total = total.map(|t| t + n);
        }
        for d in &dirs {
            if let Location::Remote { server, path } = d {
                let r = match crate::conn::get(server).await {
                    Ok(c) => {
                        let p = vec![path.clone()];
                        crate::rt::run(async move { shellship_core::ops::remote_size(&c.master, &p).await }).await
                    }
                    Err(_) => None,
                };
                total = match (total, r) {
                    (Some(t), Some(n)) => Some(t + n),
                    _ => None,
                };
            }
        }
        if let Some(r) = weak.upgrade() {
            r.set_subtitle(&match total {
                Some(t) => format!("{} ({t} bytes)", fmt::human_size(t)),
                None => "Unknown (the server has no du)".into(),
            });
        }
    });

    // Permissions grid.
    let start = entries.iter().find_map(|e| e.mode).or(if this_folder { None } else { Some(0o644) });
    let perms = adw::PreferencesGroup::builder().title("Permissions").build();
    let mode = Rc::new(Cell::new(start.unwrap_or(0o755)));
    let grid = gtk::Grid::builder().column_spacing(18).row_spacing(6).margin_top(6).margin_bottom(6).halign(gtk::Align::Center).build();
    for (c, h) in ["Read", "Write", "Execute"].iter().enumerate() {
        grid.attach(&gtk::Label::builder().label(*h).css_classes(["caption", "dim-label"]).build(), c as i32 + 1, 0, 1, 1);
    }
    let octal = gtk::Label::builder().css_classes(["monospace"]).build();
    let mut checks = Vec::new();
    for (r, who) in ["Owner", "Group", "Others"].iter().enumerate() {
        grid.attach(&gtk::Label::builder().label(*who).xalign(0.0).build(), 0, r as i32 + 1, 1, 1);
        for c in 0..3 {
            let bit = 1u32 << (8 - (r * 3 + c));
            let check = gtk::CheckButton::builder().active(mode.get() & bit != 0).halign(gtk::Align::Center).build();
            let (m, o) = (mode.clone(), octal.clone());
            check.connect_toggled(move |b| {
                m.set(if b.is_active() { m.get() | bit } else { m.get() & !bit });
                o.set_label(&format!("{:o}  {}", m.get() & 0o777, mode_string(m.get())));
            });
            grid.attach(&check, c as i32 + 1, r as i32 + 1, 1, 1);
            checks.push(check);
        }
    }
    octal.set_label(&format!("{:o}  {}", mode.get() & 0o777, mode_string(mode.get())));
    grid.attach(&octal, 0, 4, 4, 1);
    perms.add(&grid);
    let recursive = adw::SwitchRow::builder().title("Apply to enclosed items").subtitle("Folders keep their search (x) permission").visible(entries.iter().any(|e| e.is_dir)).build();
    perms.add(&recursive);
    if start.is_none() {
        perms.set_description(Some("The current permissions are not known; choose them and Apply."));
    }
    page.add(&perms);

    let apply = gtk::Button::builder().label("Apply").css_classes(["suggested-action"]).build();
    let header = adw::HeaderBar::new();
    header.pack_end(&apply);
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&page));
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(&toasts));
    let dialog = adw::Dialog::builder().title(title).content_width(460).content_height(620).child(&view).build();

    let (ctx2, dialog2) = (ctx.clone(), dialog.clone());
    apply.connect_clicked(move |b| {
        let (m, rec, targets, ctx, dialog, toasts, b) = (mode.get() & 0o7777, recursive.is_active(), targets.clone(), ctx2.clone(), dialog2.clone(), toasts.clone(), b.clone());
        b.set_sensitive(false);
        glib::spawn_future_local(async move {
            let mut errors = Vec::new();
            for t in &targets {
                if let Err(e) = chmod(t, m, rec).await {
                    errors.push(e);
                }
            }
            b.set_sensitive(true);
            if errors.is_empty() {
                if let Some(t) = ctx.active_tab() {
                    t.reload();
                }
                dialog.close();
            } else {
                toasts.add_toast(adw::Toast::new(&glib::markup_escape_text(&errors.join("; "))));
            }
        });
    });
    dialog.present(ctx.toasts.root().as_ref());
}
