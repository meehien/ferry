//! Preview (Space): images, text (first 512 KB) or file details, for local
//! files and server files (downloaded to the cache, up to 50 MB).

use std::path::Path;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, glib};

use crate::layout;
use crate::pane::Ctx;
use crate::vfs::FileEntry;
use shellship_model::preview::{is_image, text_of};


fn show(ctx: &Rc<Ctx>, path: &Path, e: &FileEntry, place: &str) {
    let body: gtk::Widget = if is_image(&e.name) {
        gtk::Picture::builder().file(&gtk::gio::File::for_path(path)).content_fit(gtk::ContentFit::Contain).can_shrink(true).vexpand(true).build().upcast()
    } else if let Some((text, cut)) = text_of(path) {
        let view = gtk::TextView::builder().editable(false).monospace(true).wrap_mode(gtk::WrapMode::WordChar).top_margin(layout::units(2)).bottom_margin(layout::units(2)).left_margin(layout::units(2)).right_margin(layout::units(2)).build();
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
    let dialog = adw::Dialog::builder().title(e.name.as_str()).child(&view).build();
    layout::size(&dialog, "preview");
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
    let ctx = ctx.clone();
    glib::spawn_future_local(async move {
        match shellship_model::preview::fetch(&dir.join(&e.name), e.size).await {
            Ok(local) => show(&ctx, &local, &e, &dir.display()),
            Err(err) => ctx.toast(&format!("Can't preview: {err}")),
        }
    });
}
