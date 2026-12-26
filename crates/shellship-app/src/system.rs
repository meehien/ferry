//! What shellship-ui asks of the desktop: GIO, the clipboard, the keyring, and GTK's windows for files.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use shellship_ui::system::{FORMS, FileKind, Forms, LocalFuture, Offer, Owner, Program};
use shellship_ui::{Executor, System, words};

use crate::{keyring, window};

/// GLib's main loop.
pub struct Loop;

impl Executor for Loop {
    fn spawn_local(&self, f: LocalFuture<()>) {
        glib::spawn_future_local(f);
    }
    fn after(&self, d: Duration, f: Box<dyn FnOnce()>) {
        glib::timeout_add_local_once(d, f);
    }
    fn every(&self, d: Duration, mut f: Box<dyn FnMut() -> bool>) {
        glib::timeout_add_local(d, move || if f() { glib::ControlFlow::Continue } else { glib::ControlFlow::Break });
    }
}

pub struct Desktop;

fn clipboard() -> gdk::Clipboard {
    gdk::Display::default().expect("a display").clipboard()
}

fn told<T>(r: Result<T, glib::Error>) -> Result<T, String> {
    r.map_err(|e| e.message().to_string())
}

fn chosen(r: Result<gio::File, glib::Error>) -> Option<PathBuf> {
    r.ok().and_then(|f| f.path())
}

fn files(all: &[PathBuf]) -> gdk::ContentProvider {
    let all: Vec<gio::File> = all.iter().map(gio::File::for_path).collect();
    gdk::ContentProvider::for_value(&gdk::FileList::from_array(&all).to_value())
}

impl System for Desktop {
    /// GTK gives each text its size by its style sheet, from this one.
    fn text_sizes(&self) -> (f32, f32) {
        let font = gtk::Settings::default().and_then(|s| s.gtk_font_name()).map(|f| gtk::pango::FontDescription::from_string(&f));
        let size = font.map_or(10.0, |f| f.size() as f32 / gtk::pango::SCALE as f32) * 96.0 / 72.0;
        (size, size * 0.86)
    }
    fn file_kind(&self, name: &str, _: Option<&Path>) -> Option<FileKind> {
        let form = gio::content_type_guess(Some(name), None).0;
        (!gio::content_type_is_unknown(&form)).then(|| FileKind { kind: gio::content_type_get_description(&form).into(), form: form.into(), icon: String::new() })
    }
    fn mono(&self) -> &'static str {
        "monospace"
    }

    fn devices(&self) -> Vec<(PathBuf, String)> {
        let all = gio::VolumeMonitor::get().mounts();
        std::iter::once(("/".into(), words::FILE_SYSTEM.into())).chain(all.iter().filter(|m| !m.is_shadowed()).filter_map(|m| Some((m.root().path()?, m.name().into())))).collect()
    }
    fn is_removable(&self, device: &Path) -> bool {
        gio::VolumeMonitor::get().mounts().iter().any(|m| m.root().path().as_deref() == Some(device) && (m.can_eject() || m.can_unmount()))
    }
    fn open(&self, path: &Path) -> Result<(), String> {
        told(gio::AppInfo::launch_default_for_uri(&gio::File::for_path(path).uri(), gio::AppLaunchContext::NONE))
    }
    fn trash(&self, path: &Path) -> Result<(), String> {
        told(gio::File::for_path(path).trash(gio::Cancellable::NONE))
    }
    fn programs(&self, _: &[String]) -> Option<Vec<Program>> {
        None
    }

    fn store(&self) -> &'static str {
        "the keyring"
    }
    fn keeps_secrets(&self) -> bool {
        keyring::available()
    }
    fn secret(&self, owner: &Owner) -> Option<String> {
        keyring::get(owner).inspect_err(|e| eprintln!("shellship: keyring: {e}")).ok().flatten()
    }
    fn keep_secret(&self, owner: &Owner, secret: &str) -> Result<(), String> {
        keyring::set(owner, secret)
    }

    fn copy_text(&self, text: &str) {
        clipboard().set_text(text);
    }
    fn offer(&self, o: Offer) -> bool {
        let forms: Vec<_> = o.forms.into_iter().map(|(form, text)| gdk::ContentProvider::for_bytes(form, &glib::Bytes::from_owned(text.into_bytes()))).collect();
        clipboard().set_content(Some(&gdk::ContentProvider::new_union(&forms))).is_ok()
    }
    fn read_clipboard(&self, then: Box<dyn FnOnce(Forms)>) {
        glib::spawn_future_local(async move {
            let (board, mut found) = (clipboard(), HashMap::new());
            let there = board.formats();
            for form in FORMS.iter().copied().filter(|f| there.contain_mime_type(f)) {
                if let Some(text) = read(&board, form).await {
                    found.insert(form, text);
                }
            }
            then(Box::new(move |form: &str| found.get(form).cloned()));
        });
    }
    fn clear_clipboard(&self) {
        // It fails when it is not ours any more: then there is nothing to clear.
        let _ = clipboard().set_content(gdk::ContentProvider::NONE);
    }

    fn drag(&self, all: Vec<PathBuf>) -> Result<(), String> {
        let w = window::window();
        let (surface, seat) = (w.win.surface(), gdk::Display::default().and_then(|d| d.default_seat()));
        let (Some(surface), Some(pointer)) = (surface, seat.and_then(|s| s.pointer())) else { return Ok(()) };
        if let Some(d) = gdk::Drag::begin(&surface, &pointer, &files(&all), gdk::DragAction::COPY, 0.0, 0.0) {
            gtk::DragIcon::set_from_paintable(&d, &gtk::IconTheme::for_display(&surface.display()).lookup_icon("shellship-file", &[], 32, w.win.scale_factor(), gtk::TextDirection::None, gtk::IconLookupFlags::empty()), 0, 0);
            // It lives until it is over.
            let keep = Rc::new(RefCell::new(Some(d.clone())));
            let k = keep.clone();
            d.connect_dnd_finished(move |_| drop(k.take()));
            d.connect_cancel(move |_, _| drop(keep.take()));
        }
        Ok(())
    }

    fn choose_kind(&self, title: &str, kind: (&str, &str)) -> LocalFuture<Option<PathBuf>> {
        let (d, w) = (only(kind).title(title).build(), window::window().in_front());
        Box::pin(async move { chosen(d.open_future(Some(&w)).await) })
    }
    fn save_kind(&self, title: &str, name: &str, kind: (&str, &str)) -> LocalFuture<Option<PathBuf>> {
        let (d, w) = (only(kind).title(title).initial_name(name).build(), window::window().in_front());
        Box::pin(async move { chosen(d.save_future(Some(&w)).await) })
    }
    fn choose(&self, title: &str, folder: bool, from: Option<&Path>) -> LocalFuture<Option<PathBuf>> {
        let d = gtk::FileDialog::builder().title(title).build();
        if let Some(f) = from {
            d.set_initial_folder(Some(&gio::File::for_path(f)));
        }
        let w = window::window().in_front();
        Box::pin(async move { chosen(if folder { d.select_folder_future(Some(&w)).await } else { d.open_future(Some(&w)).await }) })
    }
    fn save(&self, title: &str, name: &str) -> LocalFuture<Option<PathBuf>> {
        let d = gtk::FileDialog::builder().title(title).initial_name(name).build();
        let w = window::window().in_front();
        Box::pin(async move { chosen(d.save_future(Some(&w)).await) })
    }
}

/// A window that shows these files alone.
fn only((name, ending): (&str, &str)) -> gtk::builders::FileDialogBuilder {
    let these = gtk::FileFilter::new();
    these.set_name(Some(name));
    these.add_pattern(&format!("*.{ending}"));
    gtk::FileDialog::builder().default_filter(&these)
}

/// One form of what is in the clipboard. A text goes the usual way, which knows its other names.
async fn read(board: &gdk::Clipboard, form: &str) -> Option<String> {
    if form.starts_with("text/plain") {
        return board.read_text_future().await.ok().flatten().map(Into::into);
    }
    let (stream, _) = board.read_future(&[form], glib::Priority::DEFAULT).await.ok()?;
    let all = gio::MemoryOutputStream::new_resizable();
    all.splice_future(&stream, gio::OutputStreamSpliceFlags::CLOSE_SOURCE | gio::OutputStreamSpliceFlags::CLOSE_TARGET, glib::Priority::DEFAULT).await.ok()?;
    Some(String::from_utf8_lossy(&all.steal_as_bytes()).into_owned())
}
