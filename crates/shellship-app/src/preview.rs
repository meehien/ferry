//! Preview (Space): images, text (first 512 KB) or file details, for local
//! files and server files (downloaded to the cache, up to 50 MB).

use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, glib};

use crate::pane::Ctx;
use crate::vfs::{FileEntry, Location};

const MAX_REMOTE: u64 = 50_000_000;
const MAX_TEXT: usize = 512 * 1024;

fn is_image(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "tif", "tiff", "ico", "avif"].iter().any(|e| n.ends_with(&format!(".{e}")))
}

/// The text of a file if it looks like text (no NUL bytes early on), and whether it was cut.
fn text_of(path: &Path) -> Option<(String, bool)> {
    let data = std::fs::read(path).ok()?;
    if data.iter().take(8192).any(|&b| b == 0) {
        return None;
    }
    let cut = data.len() > MAX_TEXT;
    Some((String::from_utf8_lossy(&data[..data.len().min(MAX_TEXT)]).into_owned(), cut))
}

fn show(ctx: &Rc<Ctx>, path: &Path, e: &FileEntry, place: &str) {
    let body: gtk::Widget = if is_image(&e.name) {
        gtk::Picture::builder().file(&gtk::gio::File::for_path(path)).content_fit(gtk::ContentFit::Contain).can_shrink(true).vexpand(true).build().upcast()
    } else if let Some((text, cut)) = text_of(path) {
        let view = gtk::TextView::builder().editable(false).monospace(true).wrap_mode(gtk::WrapMode::WordChar).top_margin(10).bottom_margin(10).left_margin(12).right_margin(12).build();
        let mut t = text;
        if cut {
            t.push_str("\n… (showing the first 512 KB)");
        }
        view.buffer().set_text(&t);
        gtk::ScrolledWindow::builder().child(&view).vexpand(true).build().upcast()
    } else {
        adw::StatusPage::builder()
            .icon_name(crate::filetype::icon_for(&e.name, false, e.executable()))
            .title(glib::markup_escape_text(&e.name))
            .description(format!("{} · no preview for this kind of file", crate::fmt::human_size(e.size)))
            .build()
            .upcast()
    };
    let header = adw::HeaderBar::builder().title_widget(&adw::WindowTitle::new(&e.name, &format!("{place} · {}", crate::fmt::human_size(e.size)))).build();
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(&body));
    let dialog = adw::Dialog::builder().title(e.name.as_str()).content_width(900).content_height(680).child(&view).build();
    // Space closes again, as in Finder and ForkLift.
    let keys = gtk::EventControllerKey::new();
    let d = dialog.clone();
    keys.connect_key_pressed(move |_, key, _, _| {
        if key == gdk::Key::space {
            d.close();
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    dialog.add_controller(keys);
    dialog.present(ctx.toasts.root().as_ref());
}

pub fn preview(ctx: &Rc<Ctx>) {
    let Some(tab) = ctx.active_tab() else { return };
    let Some(e) = tab.selected_entries().into_iter().find(|e| !e.is_dir) else {
        ctx.toast("Select a file to preview");
        return;
    };
    let dir = tab.loc.borrow().clone();
    match dir.join(&e.name) {
        Location::Local(p) => show(ctx, &p, &e, &dir.display()),
        Location::Remote { server, path } => {
            if e.size > MAX_REMOTE {
                ctx.toast("Too large to preview from the server (over 50 MB)");
                return;
            }
            let ctx = ctx.clone();
            let local: PathBuf = glib::user_cache_dir().join("shellship").join("preview").join(server.label()).join(path.trim_start_matches('/'));
            glib::spawn_future_local(async move {
                let r: Result<(), String> = async {
                    let conn = crate::conn::get(&server).await?;
                    let (p, l) = (path.clone(), local.clone());
                    crate::rt::run(async move {
                        if let Some(d) = l.parent() {
                            std::fs::create_dir_all(d)?;
                        }
                        let pool = shellship_core::transfer::Pool::open(conn.master.clone(), 1).await?;
                        shellship_core::transfer::get_file(&pool, &p, &l, &Default::default(), &Default::default()).await.map(|_| ())
                    })
                    .await
                    .map_err(|e| format!("{e:#}"))
                }
                .await;
                match r {
                    Ok(()) => show(&ctx, &local, &e, &dir.display()),
                    Err(err) => ctx.toast(&format!("Can't preview: {err}")),
                }
            });
        }
    }
}
