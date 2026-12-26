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

use crate::{Front, desktop, front};
use crate::app::{SHEETS, app};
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
        // GNOME has no color on a button that only closes.
        let ok = btn("ok", "OK");
        let mut q = Ask::new(host, text, vec![if front() == Front::Gtk { ok } else { ok.primary() }]).within(host, "information").short();
        if !desktop() {
            // ssh does not say when it is over.
            q = q.passing();
        }
        exec::spawn_local(async move {
            ask(q).await;
        });
    }

    fn confirm(&self, host: String, text: String) -> LocalFuture<bool> {
        Box::pin(async move { ask(Ask::new(&host, &text, vec![btn("deny", "Deny"), btn("allow", "Allow").primary()]).within(&host, "question").short().calm()).await.is_some_and(|a| a.button == "allow") })
    }

    fn host_key(&self, host: String, text: String) -> LocalFuture<bool> {
        Box::pin(async move {
            let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.contains("continue connecting")).collect();
            // GTK and Qt have room for what comes of it.
            let text = if desktop() { "ShellShip has not connected to this server before. Compare the fingerprint of its key with the one from the server's administrator." } else { "ShellShip has not connected to this server before. Compare the key fingerprint with the one your server administrator gave you. Once trusted, it is saved in your known_hosts file." };
            let mut q = Ask::new(&format!("Trust {host}?"), text, vec![btn("cancel", "Cancel"), btn("trust", "Trust and Connect").primary()]).within("Unknown Server", "question");
            q.code = lines.join("\n");
            if !desktop() {
                // What is to be compared alone, and nothing is trusted by a Return too many.
                q.more = std::mem::take(&mut q.code);
                let finger = lines.iter().find(|l| l.contains("fingerprint is")).map_or("", |l| l.trim_end_matches('.'));
                // Qt: a part of the text.
                if crate::qt() { q.text += &format!("\n\n{finger}") } else { q.code = finger.into() }
                q.buttons[0].usual = true;
            }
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
            if can_remember && rt::blocking(|| system().keeps_secrets()).await {
                let place = system().store();
                // Only for a key it is not plain that it is asked for once.
                q.tick = Some((if for_key { format!("Remember for this key in {place}{}", if desktop() { "" } else { " (all servers)" }) } else { format!("Remember in {place}") }, false));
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
            // GTK and Qt have room for what the answers do.
            let text = if desktop() { "Someone changed the copy on the server after you opened it." } else { "Someone changed the server copy after you opened it. Overwrite it with your version, or replace your version with the server's?" };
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

/// What a command prints: a part of the panel at the bottom, or in a window.
pub struct Printed {
    pub title: String,
    pub text: RefCell<String>,
    pub running: Cell<bool>,
    /// It was told to end.
    pub stopped: Cell<bool>,
    /// How it ended.
    pub end: RefCell<String>,
    pub stop: Box<dyn Fn()>,
}

impl Printed {
    fn new(title: &str, stop: Box<dyn Fn()>) -> Rc<Printed> {
        Rc::new(Printed { title: title.into(), text: RefCell::default(), running: Cell::new(true), stopped: Cell::new(false), end: RefCell::default(), stop })
    }

    pub fn end(&self) {
        self.stopped.set(true);
        (self.stop)();
        app().change(SHEETS);
    }

    fn changed(self: &Rc<Self>) {
        // GTK and Qt show it in a window.
        if desktop() { app().printed(self) } else { app().change(SHEETS) }
    }
}

/// So much of what a command prints stays in its window.
const KEPT: usize = 2_000_000;

struct Writer(Weak<Printed>);

impl Output for Writer {
    fn add(&self, text: &str) {
        if let Some(p) = self.0.upgrade() {
            let mut t = p.text.borrow_mut();
            t.push_str(&text.replace('\0', "␀"));
            // GTK's view of a text becomes slow with more.
            if front() == Front::Gtk && t.len() > KEPT {
                // Whole lines, and not again with the next one.
                let from = t.ceil_char_boundary(t.len() - KEPT / 4 * 3);
                let from = t[from..].find('\n').map_or(from, |n| from + n + 1);
                t.drain(..from);
            }
            drop(t);
            p.changed();
        }
    }
    fn finished(&self, how: &str) {
        if let Some(p) = self.0.upgrade() {
            // GTK says it at the bottom of the window.
            if front() != Front::Gtk {
                let mut t = p.text.borrow_mut();
                if !t.is_empty() && !t.ends_with('\n') {
                    t.push('\n');
                }
                t.push_str(how);
            }
            p.end.replace(how.into());
            p.running.set(false);
            p.changed();
        }
    }
}
