//! Edit in your editor, and Open in VS Code: shellship_model::edit does the work;
//! this is its GTK side (toasts, the "changed on the server" dialog, GIO
//! folder monitoring, the desktop's default application).

use std::cell::RefCell;
use std::ffi::OsStr;
use std::path::Path;
use std::rc::{Rc, Weak};

use adw::prelude::*;
use shellship_model::commands::{self, CommandUi, Item, Output};
use shellship_model::edit::{Changed, EditUi};
use shellship_model::secrets::LocalFuture;
use gtk::{gio, glib};

use crate::pane::Ctx;
use crate::vfs::Location;

pub use shellship_model::edit::With;

struct Ui {
    ctx: Weak<Ctx>,
}

impl EditUi for Ui {
    fn toast(&self, text: &str) {
        if let Some(c) = self.ctx.upgrade() {
            c.toast(text);
        }
    }

    fn refresh(&self, folder: &Location) {
        if let Some(c) = self.ctx.upgrade() {
            c.refresh(folder);
        }
    }

    fn ask_changed(&self, name: String, server: String) -> LocalFuture<Changed> {
        let root = self.ctx.upgrade().and_then(|c| c.toasts.root());
        Box::pin(async move {
            let d = adw::AlertDialog::builder()
                .heading(format!("“{name}” Changed on {server}"))
                .body("Someone changed the server copy after you opened it. Overwrite it with your version, or replace your version with the server's?")
                .build();
            d.add_responses(&[("later", "Decide Later"), ("server", "Use Server Version"), ("mine", "Overwrite Server")]);
            d.set_response_appearance("mine", adw::ResponseAppearance::Destructive);
            d.set_close_response("later");
            match d.choose_future(root.as_ref()).await.as_str() {
                "mine" => Changed::Overwrite,
                "server" => Changed::UseServer,
                _ => Changed::Later,
            }
        })
    }

    fn watch_dir(&self, dir: &Path, changed: Box<dyn Fn(&OsStr)>) -> Option<Box<dyn std::any::Any>> {
        let monitor = gio::File::for_path(dir).monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, None::<&gio::Cancellable>).ok()?;
        monitor.connect_changed(move |_, file, other, event| {
            let relevant = matches!(event, gio::FileMonitorEvent::ChangesDoneHint | gio::FileMonitorEvent::Created | gio::FileMonitorEvent::MovedIn | gio::FileMonitorEvent::Renamed | gio::FileMonitorEvent::Changed);
            if !relevant {
                return;
            }
            for f in std::iter::once(file).chain(other) {
                if let Some(name) = f.basename() {
                    changed(name.as_os_str());
                }
            }
        });
        Some(Box::new(monitor))
    }

    fn open_default(&self, path: &Path) {
        let launcher = gtk::FileLauncher::new(Some(&gio::File::for_path(path)));
        let Some(ctx) = self.ctx.upgrade() else { return };
        let window = ctx.toasts.root().and_downcast::<gtk::Window>();
        glib::spawn_future_local(async move {
            if let Err(e) = launcher.launch_future(window.as_ref()).await
                && !e.matches(gtk::DialogError::Dismissed) {
                    ctx.toast(&format!("Can't open the file: {}", e.message()));
                }
        });
    }
}

impl CommandUi for Ui {
    fn output(&self, title: &str, stop: Box<dyn Fn()>) -> Box<dyn Output> {
        let window = self.ctx.upgrade().and_then(|c| c.toasts.root()).and_downcast::<gtk::Window>();
        Box::new(crate::commands::Window::open(title, window.as_ref(), stop))
    }
}

thread_local! {
    /// One for the window, kept alive while edit sessions watch their files.
    static UI: RefCell<Option<Rc<Ui>>> = const { RefCell::new(None) };
}

fn ui(ctx: &Rc<Ctx>) -> Rc<Ui> {
    UI.with(|u| u.borrow_mut().get_or_insert_with(|| Rc::new(Ui { ctx: Rc::downgrade(ctx) })).clone())
}

/// Open files with the editor or the default application. A server file is
/// downloaded to a working copy first, and saves are uploaded either way.
pub fn open(ctx: &Rc<Ctx>, files: Vec<Location>, with: With) {
    let ui: Rc<dyn EditUi> = ui(ctx);
    shellship_model::edit::open(&ui, files, with);
}

/// Run one of the user's commands on what is selected.
pub fn run_command(ctx: &Rc<Ctx>, id: &str) {
    let Some(t) = ctx.active_tab() else { return };
    let dir = t.loc.borrow().clone();
    let items = t.selected_entries().iter().map(|e| Item { place: dir.join(&e.name), is_dir: e.is_dir }).collect();
    let ui: Rc<dyn CommandUi> = ui(ctx);
    commands::run(&ui, id, &dir, items);
}

/// "Open in VS Code": the current folder; on servers with Remote-SSH.
pub fn open_folder_in_vscode(ctx: &Rc<Ctx>, loc: &Location) {
    if let Err(e) = shellship_model::edit::open_folder_in_vscode(loc) {
        ctx.toast(&e);
    }
}
