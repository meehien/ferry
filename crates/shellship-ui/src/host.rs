//! What shellship-model asks of a front end: the trash, the passwords' store,
//! questions, and the windows of commands.

use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::path::Path;
use std::rc::{Rc, Weak};

use shellship_model::askpass::Prompts;
use shellship_model::commands::{CommandUi, Output};
use shellship_model::edit::{Changed, EditUi};
use shellship_model::exec;
use shellship_model::platform::{App as Program, Platform};
use shellship_model::rt;
use shellship_model::secrets::{LocalFuture, Owner, SecretStore};
use shellship_model::vfs::Location;

use crate::app::app;
use crate::sheet::btn;
use crate::sheets::ask::{Ask, Field, ask};
use crate::system::system;

pub struct Desk;

impl Platform for Desk {
    fn trash(&self, path: &Path) -> Result<(), String> {
        system().trash(path)
    }
    fn programs(&self, names: &[String]) -> Option<Vec<Program>> {
        system().programs(names)
    }
}

/// Windows' Credential Manager, macOS's keychain.
pub struct Store;

impl SecretStore for Store {
    fn lookup(&self, owner: Owner) -> LocalFuture<Option<String>> {
        Box::pin(async move { rt::blocking(move || system().secret(&owner)).await })
    }
    fn store(&self, owner: Owner, secret: String) -> LocalFuture<Result<(), String>> {
        Box::pin(async move { rt::blocking(move || system().keep_secret(&owner, &secret)).await })
    }
}

/// The questions while a connection is made.
pub struct Questions;

impl Prompts for Questions {
    fn notice(&self, host: &str, text: &str) {
        let (host, text) = (host.to_string(), text.to_string());
        exec::spawn_local(async move {
            ask(Ask::new(&host, &text, vec![btn("ok", "OK").primary()]).within(&host, "information").short().passing()).await;
        });
    }

    fn confirm(&self, host: String, text: String) -> LocalFuture<bool> {
        Box::pin(async move { ask(Ask::new(&host, &text, vec![btn("deny", "Deny"), btn("allow", "Allow").primary()]).within(&host, "question").short().calm()).await.is_some_and(|a| a.button == "allow") })
    }

    fn host_key(&self, host: String, text: String) -> LocalFuture<bool> {
        Box::pin(async move {
            let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.contains("continue connecting")).collect();
            let mut words = "ShellShip has not connected to this server before. Compare the fingerprint of its key with the one from the server's administrator.".to_string();
            if crate::qt() {
                // The rest is behind a button there.
                let finger = lines.iter().find(|l| l.contains("fingerprint is")).map_or("", |l| l.trim_end_matches('.'));
                words = format!("ShellShip has not connected to this server before. Compare the key fingerprint with the one your server administrator gave you. Once trusted, it is saved in your known_hosts file.\n\n{finger}");
            }
            let mut q = Ask::new(&format!("Trust {host}?"), &words, vec![btn("cancel", "Cancel"), btn("trust", "Trust and Connect").primary()]).within("Unknown Server", "question").calm();
            q.code = lines.join("\n");
            ask(q).await.is_some_and(|a| a.button == "trust")
        })
    }

    fn secret(&self, host: String, prompt: String, can_remember: bool, for_key: bool) -> LocalFuture<Option<(String, bool)>> {
        Box::pin(async move {
            let lower = prompt.to_ascii_lowercase();
            let store = lower.contains("master password");
            let title = match () {
                () if store => "Unlock the Key Store".to_string(),
                () if lower.contains("passphrase") => "Unlock SSH Key".to_string(),
                () if lower.contains("password") => format!("Password for {host}"),
                () => host.clone(),
            };
            let mut q = Ask::new(&title, prompt.trim().trim_end_matches(':').trim(), vec![btn("cancel", "Cancel"), btn("ok", if store { "Unlock" } else { "Connect" }).primary()]).within(&title, "");
            q.field = Some(Field { secret: true, ..Field::default() });
            let place = system().store();
            if can_remember && !place.is_empty() {
                let servers = if crate::qt() { " (all servers)" } else { "" };
                q.tick = Some((if for_key { format!("Remember for this key in {place}{servers}") } else { format!("Remember in {place}") }, false));
            }
            ask(q).await.filter(|a| a.button == "ok").map(|a| (a.text, a.on))
        })
    }
}

/// Programs that edit files, and commands.
pub struct Hands;

pub fn hands() -> Rc<Hands> {
    thread_local! {
        static HANDS: Rc<Hands> = Rc::new(Hands);
    }
    HANDS.with(Rc::clone)
}

impl EditUi for Hands {
    fn toast(&self, text: &str) {
        app().toast(text);
    }
    fn refresh(&self, folder: &Location) {
        app().refresh(folder);
    }

    fn ask_changed(&self, name: String, server: String) -> LocalFuture<Changed> {
        Box::pin(async move {
            let text = if crate::qt() {
                "Someone changed the server copy after you opened it. Overwrite it with your version, or replace your version with the server's?"
            } else {
                "Someone changed the copy on the server after you opened it."
            };
            let buttons = vec![btn("later", "Decide Later"), btn("server", "Use Server Version"), btn("mine", "Overwrite Server").danger()];
            let q = Ask::new(&format!("“{name}” Changed on {server}"), text, buttons).within("File Changed on Server", "warning");
            match ask(q).await.map(|a| a.button).as_deref() {
                Some("mine") => Changed::Overwrite,
                Some("server") => Changed::UseServer,
                _ => Changed::Later,
            }
        })
    }

    fn watch_dir(&self, dir: &Path, changed: Box<dyn Fn(&OsStr)>) -> Option<Box<dyn std::any::Any>> {
        use shellship_core::watch::Change;
        let (tell, mut hear) = tokio::sync::mpsc::unbounded_channel();
        let watch = shellship_core::watch::folder(dir, move |c| {
            let _ = tell.send(c);
        })
        .ok()?;
        // It ends with the watch, which holds the other end.
        exec::spawn_local(async move {
            while let Some(c) = hear.recv().await {
                match c {
                    Change::At(name) | Change::Renamed(_, name) => changed(OsStr::new(&name)),
                    Change::Lost => {}
                }
            }
        });
        Some(Box::new(watch))
    }

    fn open_default(&self, path: &Path) {
        if let Err(e) = system().open(path) {
            app().toast(&format!("Can't open the file: {e}"));
        }
    }
}

impl CommandUi for Hands {
    fn output(&self, title: &str, stop: Box<dyn Fn()>) -> Box<dyn Output> {
        let p = Printed::new(title, stop);
        app().show_output(&p);
        Box::new(Writer(Rc::downgrade(&p)))
    }
}

/// What a command prints: a part of the panel at the bottom.
pub struct Printed {
    pub title: String,
    pub text: RefCell<String>,
    pub running: Cell<bool>,
    pub stop: Box<dyn Fn()>,
}

impl Printed {
    fn new(title: &str, stop: Box<dyn Fn()>) -> Rc<Printed> {
        Rc::new(Printed { title: title.into(), text: RefCell::default(), running: Cell::new(true), stop })
    }
}

struct Writer(Weak<Printed>);

impl Output for Writer {
    fn add(&self, text: &str) {
        if let Some(p) = self.0.upgrade() {
            p.text.borrow_mut().push_str(text);
            app().printed(&p);
        }
    }
    fn finished(&self, how: &str) {
        if let Some(p) = self.0.upgrade() {
            {
                let mut t = p.text.borrow_mut();
                if !t.is_empty() && !t.ends_with('\n') {
                    t.push('\n');
                }
                t.push_str(how);
            }
            p.running.set(false);
            app().printed(&p);
        }
    }
}
