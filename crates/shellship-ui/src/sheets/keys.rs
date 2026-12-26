//! SSH Keys: the keys, the connections that use them, the agent, the encrypted key store and the keys of the
//! servers in known_hosts.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use shellship_model::exec::spawn_local;
use shellship_model::fileops::{MOVE_TO_TRASH, TRASH};
use shellship_model::keys::{self, Key, KeyType, KnownHost};
use shellship_model::keystore::{self, State};
use shellship_model::{offer, places, rt};
use shellship_model::vfs::Server;

use crate::app::{SHEETS, app};
use crate::menu::Item;
use crate::sheet::{At, Col, Line, Row, RowKind, Sheet, Side, View, btn, col, sign};
use crate::sheets::ask::{failed, sure};
use crate::sheets::form::{Check, Fields, Values, fill, get};
use crate::system::{Owner, system, who};

const IMPORT: &str = "Import a Private Key";
const FORGET_HOST: &str = "Forget Host Key";

#[derive(Default)]
struct Window {
    hosts_page: Cell<bool>,
    keys: RefCell<Vec<Key>>,
    /// The fingerprints of the keys in the agent; None: it does not run.
    agent: RefCell<Option<Vec<String>>>,
    /// The key files whose passphrase is saved.
    saved: RefCell<HashSet<PathBuf>>,
    /// Of each key, the connections that offer it.
    used: RefCell<Vec<String>>,
    hosts: RefCell<Vec<KnownHost>>,
    filter: RefCell<String>,
    chosen: Cell<Option<usize>>,
    busy: Cell<bool>,
}

/// `what`: the action of the menu that opened it.
pub fn open(what: &'static str) {
    let w = Rc::new(Window::default());
    let o = super::show(w.clone(), "");
    let me = w.clone();
    w.read(move || {
        o.select(first());
        match what {
            "new-key" => me.new_key(),
            "import-key" => me.choose_import(),
            "known-hosts" => me.side(1),
            _ => {}
        }
    });
}

fn owner(key: &Path) -> Owner {
    Owner::Key(key.display().to_string())
}

fn toast(text: &str) {
    app().toast(text);
}

/// What is chosen in a fresh list: Qt's begins with nothing.
fn first() -> std::ops::Range<usize> {
    0..usize::from(!crate::qt())
}

impl Window {
    /// Look at the files and ask the agent, without holding up the window.
    fn read(self: &Rc<Self>, then: impl FnOnce() + 'static) {
        let me = self.clone();
        self.busy.set(true);
        app().change(SHEETS);
        spawn_local(async move {
            let (all, agent, hosts) = rt::blocking(|| {
                let hosts = std::fs::read_to_string(keys::known_hosts_file()).unwrap_or_default();
                (keys::all_keys(), keys::agent_fingerprints(), keys::parse_known_hosts(&hosts))
            })
            .await;
            me.used.replace(all.iter().map(offer::offered_to).collect());
            let locked: Vec<PathBuf> = all.iter().filter(|k| k.encrypted == Some(true)).map(|k| k.private.clone()).collect();
            me.keys.replace(all);
            me.agent.replace(agent);
            me.hosts.replace(hosts);
            me.busy.set(false);
            then();
            app().change(SHEETS);
            // The keyring can ask for its password first: the keys are there already.
            let saved = rt::blocking(move || locked.into_iter().filter(|k| system().secret(&owner(k)).is_some()).collect()).await;
            me.saved.replace(saved);
            app().change(SHEETS);
        });
    }

    /// Do something, say what happened and look again.
    fn work(self: &Rc<Self>, what: impl Future<Output = Result<String, String>> + 'static) {
        self.work_on("", what);
    }

    /// `title`: of the window that says what went wrong.
    fn work_on(self: &Rc<Self>, title: &'static str, what: impl Future<Output = Result<String, String>> + 'static) {
        let me = self.clone();
        spawn_local(async move {
            match what.await {
                Ok(t) if t.is_empty() => {}
                Err(e) if !title.is_empty() => failed(title, &e),
                Ok(t) | Err(t) => toast(&t),
            }
            me.read(|| {});
        });
    }

    fn key_now(&self) -> Option<Key> {
        self.keys.borrow().get(self.chosen.get()?).cloned()
    }
    fn is_loaded(&self, k: &Key) -> bool {
        self.agent.borrow().as_ref().is_some_and(|a| a.contains(&k.fingerprint))
    }

    fn found(&self) -> Vec<KnownHost> {
        let f = self.filter.borrow().to_lowercase();
        let has = |h: &&KnownHost| host_name(h).to_lowercase().contains(&f) || h.fingerprint.to_lowercase().contains(&f);
        self.hosts.borrow().iter().filter(has).cloned().collect()
    }

    fn key_menu(self: &Rc<Self>) -> Vec<Item> {
        let Some(k) = self.key_now() else { return Vec::new() };
        let item = |label: &str, f: fn(&Rc<Window>, Key)| {
            let (me, k) = (self.clone(), k.clone());
            Item::new(label, move || f(&me, k.clone()))
        };
        let mut m = Vec::new();
        let private = k.encrypted.is_some();
        // Qt's menu has these for every key: grey when there is no private key for them.
        if private || crate::qt() {
            let locked = k.encrypted == Some(true);
            m.push(item(if self.is_loaded(&k) { "Remove from Agent" } else { "Add to Agent" }, Window::agent).when(private && self.agent.borrow().is_some()).pictured("dialog-password"));
            if !k.in_store {
                m.push(item(if locked { "Change Passphrase…" } else { "Set Passphrase…" }, Window::passphrase).when(private).pictured("document-encrypt"));
            }
            if self.saved.borrow().contains(&k.private) {
                m.push(item("Forget Saved Passphrase", Window::forget).pictured("edit-clear"));
            } else if locked {
                m.push(item("Save Passphrase…", Window::save_passphrase).pictured("document-save"));
            }
        }
        let last = if k.in_store {
            m.push(item("Export…", Window::export).pictured("document-encrypt"));
            item("Delete…", Window::remove)
        } else {
            if k.is_usable() && !k.own {
                m.push(item("Import…", |w, k| w.import(k.private)).pictured("document-import"));
            }
            item(&format!("{MOVE_TO_TRASH}…"), Window::trash)
        };
        // What removes it stands alone in Qt's menu.
        match (crate::qt(), k.encrypted) {
            (true, _) => m.push(Item::line()),
            (false, Some(_)) => m.insert(m.len() - usize::from(k.in_store || k.is_usable() && !k.own), Item::line()),
            (false, None) => {}
        }
        m.push(last.pictured("user-trash"));
        m
    }

    fn agent(self: &Rc<Self>, k: Key) {
        let loaded = self.is_loaded(&k);
        self.work(async move {
            rt::blocking(move || if loaded { keys::agent_remove(&k.private) } else { keys::agent_add(&k.private) }).await?;
            Ok(if loaded { "Removed from the agent" } else { "Added to the agent" }.into())
        });
    }

    fn forget(self: &Rc<Self>, k: Key) {
        self.work(async move {
            rt::blocking(move || system().keep_secret(&owner(&k.private), "")).await?;
            Ok("Saved passphrase forgotten".into())
        });
    }

    fn save_passphrase(self: &Rc<Self>, k: Key) {
        let me = self.clone();
        spawn_local(async move {
            let mut wrong = String::new();
            loop {
                let mut f = Fields::new(&format!("Save the Passphrase of {}", k.name()), "Save", |_| vec![Row::new(RowKind::Password, "pass", "Passphrase")]);
                f.button = f.button.pictured("document-save");
                f.check = not_again("pass", wrong.clone(), "Wrong passphrase");
                let Some(v) = fill(f, Values::from([("pass", wrong)]), "pass").await else { return };
                let (path, pass) = (k.private.clone(), get(&v, "pass").to_string());
                let known = rt::blocking(move || shellship_core::native::keys::open(&path, &pass).is_ok()).await;
                wrong = get(&v, "pass").into();
                if known {
                    break;
                }
            }
            me.work(async move { rt::blocking(move || system().keep_secret(&owner(&k.private), &wrong)).await.map(|()| "Passphrase saved".into()) });
        });
    }

    fn passphrase(self: &Rc<Self>, k: Key) {
        let me = self.clone();
        spawn_local(async move {
            let old = k.encrypted == Some(true);
            let title = if crate::qt() { "Passphrase".into() } else { format!("Passphrase of {}", k.name()) };
            let Some((old, new)) = new_password(&title, "", "Change", old.then_some("Current passphrase"), true).await else { return };
            me.work(async move {
                rt::blocking(move || {
                    keys::change_passphrase(&k.private, &old, &new).map_err(|e| format!("Not changed: {e}"))?;
                    // A saved copy of the old one would be wrong now.
                    let had = system().secret(&owner(&k.private)).is_some();
                    system().keep_secret(&owner(&k.private), "")?;
                    Ok(if had { "Passphrase changed; the saved one was forgotten" } else { "Passphrase changed" }.into())
                })
                .await
            });
        });
    }

    fn trash(self: &Rc<Self>, k: Key) {
        let me = self.clone();
        spawn_local(async move {
            let text = "Servers that only accept this key will refuse you.";
            if sure((MOVE_TO_TRASH, "question"), &format!("Move {} to the {TRASH}?", k.name()), text, btn("trash", MOVE_TO_TRASH).danger().or_yes()).await {
                let files = k.files();
                me.work_on(MOVE_TO_TRASH, async move { rt::blocking(move || files.iter().try_for_each(|p| system().trash(p).map_err(|e| format!("{}: {e}", p.display())))).await.map(|()| String::new()) });
            }
        });
    }

    fn remove(self: &Rc<Self>, k: Key) {
        let me = self.clone();
        spawn_local(async move {
            let text = "The key can't be restored unless you exported it. Servers that only accept this key will refuse you.";
            if sure(("Delete Key", "question"), &format!("Delete {}?", k.name()), text, btn("delete", "Delete").danger().or_yes()).await {
                me.work(async move { keystore::remove(k.id()).await.map(|()| "Deleted from the key store".into()) });
            }
        });
    }

    fn export(self: &Rc<Self>, k: Key) {
        let me = self.clone();
        spawn_local(async move {
            let title = if crate::qt() { "Export Private Key".into() } else { format!("Export {}", k.name()) };
            let Some((_, pass)) = new_password(&title, "The file gets its own passphrase.", "Choose File…", None, true).await else { return };
            let Some(path) = system().save("Export Private Key", "exported_key").await else { return };
            let text = format!("Exported to {}", path.display());
            me.work(async move { keystore::export(k.id(), path, pass).await.map(|()| text) });
        });
    }

    fn choose_import(self: &Rc<Self>) {
        let me = self.clone();
        spawn_local(async move {
            if let Some(f) = system().choose(IMPORT, false, Some(&keys::ssh_dir())).await {
                me.import(f);
            }
        });
    }

    fn import(self: &Rc<Self>, path: PathBuf) {
        let me = self.clone();
        spawn_local(async move {
            let locked = {
                let path = path.clone();
                match rt::blocking(move || keystore::look_at(&path)).await {
                    Ok(l) => l,
                    Err(e) => return failed(IMPORT, &e),
                }
            };
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            // The master password takes the place of the passphrase.
            let keeps = locked && matches!(keystore::state(), State::Off | State::New);
            let mut v = Values::from([("pass", String::new()), ("save", "false".into())]);
            let mut problem = String::new();
            let new = loop {
                let mut f = Fields::new(&format!("Import {name}"), "Import", move |v| {
                    let mut rows = vec![Row::new(RowKind::Password, "pass", "Passphrase")];
                    if keeps {
                        rows.push(Row::new(RowKind::Switch, "save", "Save the passphrase").on(get(v, "save") == "true"));
                    }
                    rows
                });
                f.button = f.button.pictured("document-import");
                f.check = not_again("pass", if problem.is_empty() { String::new() } else { get(&v, "pass").into() }, &problem);
                if locked {
                    let Some(now) = fill(f, v, "pass").await else { return };
                    v = now;
                }
                match keystore::import(path.clone(), get(&v, "pass").into(), get(&v, "save") == "true").await {
                    Ok(new) => break new,
                    Err(e) if locked => problem = e,
                    Err(e) => return failed(IMPORT, &e),
                }
            };
            toast(&format!("Imported {name}"));
            let w = me.clone();
            me.read(move || {
                let at = w.keys.borrow().iter().position(|k| k.private == new);
                if let (Some(at), Some(o)) = (at, app().sheets.of(&w)) {
                    o.select([at]);
                }
            });
        });
    }

    /// The key goes to every connection, or only to those that choose it.
    fn for_all(self: &Rc<Self>) {
        let Some(k) = self.key_now() else { return };
        if let Err(e) = offer::set_for_all(&k.private, !offer::for_all(&k.private)) {
            toast(&e);
        }
        self.read(|| {});
    }

    fn install(self: &Rc<Self>) {
        let Some(k) = self.key_now() else { return };
        spawn_local(async move {
            let mut servers: Vec<Server> = app().tab().loc().server().cloned().into_iter().collect();
            for s in places::servers() {
                if !servers.contains(&s) {
                    servers.push(s);
                }
            }
            let names: Vec<(String, String)> = servers.iter().map(|s| (s.label(), s.label())).collect();
            let first = names.first().map(|n| n.0.clone()).unwrap_or_default();
            let kind = if names.is_empty() { RowKind::Text } else { RowKind::Combo };
            let title = if crate::qt() { "Install on a Server".into() } else { format!("Install {} on a Server", k.name()) };
            // The name of Qt's window says what the field is.
            let field = if crate::qt() { "" } else { "Server" };
            let mut f = Fields::new(&title, "Install", move |_| vec![Row::new(kind, "server", field).hint("alias, host or user@host[:port]").choices(names.clone())]);
            f.wide = true;
            f.check = Box::new(|v| Server::parse(get(v, "server")).is_none().then(String::new));
            let Some(server) = fill(f, Values::from([("server", first)]), "server").await.and_then(|v| Server::parse(get(&v, "server"))) else { return };
            toast(&format!("Installing on {}…", server.label()));
            toast(&match keys::install(&server, &k).await {
                Ok(()) => format!("Installed {} on {}", k.name(), server.label()),
                Err(e) => format!("Not installed: {e}"),
            });
        });
    }

    fn new_key(self: &Rc<Self>) {
        let me = self.clone();
        spawn_local(async move {
            let store = matches!(keystore::state(), State::Locked | State::Unlocked);
            let kinds: Vec<(String, String)> = KeyType::ALL.iter().map(|k| (k.file().into(), k.label().into())).collect();
            let mut f = Fields::new("New SSH Key", "Create", move |v| {
                let mut rows = vec![Row::new(RowKind::Choice, "kind", "Type").choices(kinds.clone())];
                if store {
                    rows.push(Row::new(RowKind::Choice, "place", "Keep it in").choices(vec![("file".into(), "File in ~/.ssh".into()), ("store".into(), "Encrypted key store".into())]));
                }
                let own = get(v, "place") == "file";
                if own {
                    rows.push(Row::new(RowKind::Text, "file", "File in ~/.ssh"));
                }
                rows.push(Row::new(RowKind::Text, "comment", "Comment"));
                if own {
                    rows.push(Row::new(RowKind::Password, "first", "Passphrase").hint("recommended"));
                    rows.push(if crate::qt() { Row::new(RowKind::Password, "again", "").hint("again") } else { Row::new(RowKind::Password, "again", "Again") });
                }
                rows
            });
            f.wide = true;
            f.changed = Box::new(|id, v| {
                if id == "kind" {
                    let name = free_name(get(v, "kind"));
                    v.insert("file", name);
                }
            });
            f.check = Box::new(|v| {
                let name = get(v, "file");
                let no = |t: &str| Some(t.to_string());
                match () {
                    () if get(v, "place") == "store" => (get(v, "kind") == KeyType::Ed25519Sk.file()).then(|| "Keys on a security key can't be kept in the key store".into()),
                    () if name.is_empty() || name.contains(['/', '\\', ':']) => no("Enter a file name (no folders)"),
                    () if keys::ssh_dir().join(name).exists() => no("A key with this file name exists"),
                    () if get(v, "first") != get(v, "again") => no("The passphrases differ"),
                    () => None,
                }
            });
            let first = KeyType::Ed25519.file();
            let values = Values::from([("kind", first.into()), ("place", "file".into()), ("file", free_name(first)), ("comment", who()), ("first", String::new()), ("again", String::new())]);
            let Some(v) = fill(f, values, "").await else { return };
            let Some(kind) = KeyType::ALL.into_iter().find(|k| k.file() == get(&v, "kind")) else { return };
            let comment = get(&v, "comment").to_string();
            if get(&v, "place") == "store" {
                return me.work(async move { keystore::generate(kind, comment).await.map(|()| "Created in the key store".into()) });
            }
            if kind == KeyType::Ed25519Sk {
                toast("Touch your security key when it blinks");
            }
            let (path, pass) = (keys::ssh_dir().join(get(&v, "file")), get(&v, "first").to_string());
            me.work(async move {
                rt::blocking(move || keys::generate(kind, &path, &comment, &pass).map(|()| format!("Created {}", path.display())).map_err(|e| format!("Can't create the key: {e}"))).await
            });
        });
    }

    fn forget_host(self: &Rc<Self>) {
        let Some(h) = self.chosen.get().and_then(|n| self.found().into_iter().nth(n)) else { return };
        let me = self.clone();
        spawn_local(async move {
            let name = host_name(&h);
            let text = "The next connection will show its key again and ask whether to trust it.";
            if sure((FORGET_HOST, "question"), &format!("Forget the key of {name}?"), text, btn("forget", "Forget").danger().or_yes()).await {
                me.work_on(FORGET_HOST, async move { keys::remove_known_host_lines(&keys::known_hosts_file(), &[h.line]).map(|()| if crate::qt() { String::new() } else { format!("Forgot {name}") }) });
            }
        });
    }
}

fn host_name(h: &KnownHost) -> String {
    h.hosts.clone().unwrap_or_else(|| "Hashed host name".into())
}

fn free_name(base: &str) -> String {
    let dir = keys::ssh_dir();
    let free = |n: &String| !dir.join(n).exists() && !dir.join(format!("{n}.pub")).exists();
    (1..).map(|n| if n == 1 { base.to_string() } else { format!("{base}_{n}") }).find(free).unwrap_or_default()
}

/// Something has to be in the field, and not `wrong`, for which there is `text`.
fn not_again(id: &'static str, wrong: String, text: &str) -> Check {
    let text = text.to_string();
    Box::new(move |v| match get(v, id) {
        "" => Some(String::new()),
        now if now == wrong => Some(text.clone()),
        _ => None,
    })
}

/// Ask for a new password twice, and maybe for the present one: (present, new).
async fn new_password(title: &str, text: &str, button: &str, old: Option<&'static str>, may_be_empty: bool) -> Option<(String, String)> {
    // The titles of Qt's fields are short, beside them.
    let (old, now) = match (crate::qt(), old.is_some(), may_be_empty) {
        (true, true, _) => (Some("Current"), "New"),
        (true, false, true) => (None, "Passphrase"),
        (_, _, true) => (old, "New passphrase"),
        (_, _, false) => (old, "Master password"),
    };
    let hint = match () {
        () if !may_be_empty => "",
        () if now == "Passphrase" => "recommended",
        () => "empty for none",
    };
    let mut f = Fields::new(title, button, move |_| {
        let mut rows: Vec<Row> = old.map(|t| Row::new(RowKind::Password, "old", t)).into_iter().collect();
        rows.push(Row::new(RowKind::Password, "new", now).hint(hint));
        rows.push(Row::new(RowKind::Password, "again", "Again"));
        rows
    });
    f.text = text.into();
    f.check = Box::new(move |v| match (get(v, "new"), get(v, "again")) {
        ("", "") if !may_be_empty => Some(String::new()),
        // Nothing is wrong while the second one is typed.
        (new, again) if new != again => Some(if new.starts_with(again) { "" } else { "They differ" }.into()),
        _ => None,
    });
    let first = Values::from([("old", String::new()), ("new", String::new()), ("again", String::new())]);
    let v = fill(f, first, if old.is_some() { "old" } else { "new" }).await?;
    Some((get(&v, "old").into(), get(&v, "new").into()))
}

// ---- the key store, in Settings ------------------------------------------------------------------

/// Its state, and the buttons to change it.
#[must_use]
pub fn store_rows() -> Vec<Row> {
    let buttons = keystore::controls().into_iter().map(|(id, label)| btn(id, label)).collect();
    if crate::qt() {
        return vec![Row { detail: keystore::describe(), ..Row::new(RowKind::Buttons, "store", "Encrypted key store").help(keystore::HINT).buttons(buttons) }];
    }
    vec![Row::new(RowKind::Value, "", "Encrypted key store").value(keystore::describe()).help(keystore::HINT), Row::new(RowKind::Buttons, "store", "").buttons(buttons)]
}

/// One of them was pressed.
pub fn change_store(button: &str) {
    let button = button.to_string();
    spawn_local(async move {
        let done = match &*button {
            "set-up" => match new_password("Set Up the Key Store", &keystore::set_up(), "Set Up", None, false).await {
                Some((_, new)) => keystore::create(new).await.map(|()| "The key store is ready"),
                None => return,
            },
            "password" => match new_password("Change Master Password", "", "Change", Some("Current password"), false).await {
                Some((old, new)) => keystore::change_password(old, new).await.map(|()| "Master password changed"),
                None => return,
            },
            "unlock" => keystore::unlock().await.map(|_| ""),
            "lock" => {
                keystore::lock();
                Ok("")
            }
            on => keystore::turn(on == "on").map(|()| ""),
        };
        match done {
            Ok("") => {}
            Ok(t) => toast(t),
            Err(t) => toast(&t),
        }
        app().change(SHEETS);
    });
}

impl Sheet for Window {
    fn size(&self) -> &'static str {
        "keys"
    }

    fn view(&self) -> View {
        let hosts = self.hosts_page.get();
        let page = |title: &str, icon: &str, on: bool| Side { title: title.into(), icon: icon.into(), on, ..Side::blank() };
        let v = View {
            title: "SSH Keys".into(),
            side: Some(vec![page("Keys", if crate::qt() { "dialog-password" } else { "key" }, !hosts), page("Known Hosts", if crate::qt() { "network-server" } else { "server" }, hosts)]),
            tabs: crate::qt(),
            side_width: 20.0,
            busy: self.busy.get(),
            right: vec![btn("close", "Close")],
            ..View::default()
        };
        let one = self.chosen.get().is_some();
        if hosts {
            let (all, found) = (self.hosts.borrow().len(), self.found().len());
            let parts = if crate::qt() { [1.0, 0.0, 1.0] } else { [1.3, 0.7, 2.0] };
            let none = if all == 0 { "No known hosts yet" } else if found == 0 { "No matches" } else { "" };
            return View {
                find: Some(("Filter by host or fingerprint".into(), self.filter.borrow().clone())),
                columns: vec![col("Host", parts[0]), col("Type", parts[1]), Col { mono: !crate::qt(), ..col("Fingerprint", parts[2]) }],
                count: found,
                empty: if all == 0 { none } else { "" }.into(),
                status: if crate::qt() { "" } else { none }.into(),
                left: vec![btn("forget", "Forget This Key…").when(one && found > 0).pictured("edit-delete")],
                ..v
            };
        }
        let count = self.keys.borrow().len();
        let agent = match self.agent.borrow().as_ref().map(Vec::len) {
            None => "ssh-agent is not running".to_string(),
            Some(1) => "ssh-agent has 1 key".into(),
            Some(n) => format!("ssh-agent has {n} keys"),
        };
        let tools = vec![btn("import", "Import…").pictured("document-import"), btn("new", "New Key…").pictured("list-add"), sign("more", "more", "More").opens().when(one).worded("overflow-menu")];
        if crate::qt() {
            // Who gets it is among the details of the key.
            return View { columns: vec![col("Key", 1.0), col("Status", 0.0)], count, tall: true, empty: if self.busy.get() { String::new() } else { "No keys yet".into() }, status: agent, left: tools, ..v };
        }
        View {
            columns: vec![col("Key", 1.6), col("Status", 0.9), col("Offered To", 0.9)],
            count,
            tall: true,
            status: match () {
                () if self.busy.get() => String::new(),
                () if count == 0 => format!("No keys yet · {agent}"),
                () => agent,
            },
            left: tools,
            ..v
        }
    }

    fn line(&self, n: usize) -> Line {
        if self.hosts_page.get() {
            let Some(h) = self.found().into_iter().nth(n) else { return Line::blank() };
            let kind = h.marker.iter().map(String::as_str).chain([keys::type_label(&h.kind)]).collect::<Vec<_>>().join(" · ");
            let icon = if crate::qt() { "network-server" } else { "" };
            return Line { tip: h.fingerprint.clone(), cells: vec![host_name(&h), kind, h.fingerprint], icon: icon.into(), ..Line::blank() };
        }
        let all = self.keys.borrow();
        let Some(k) = all.get(n) else { return Line::blank() };
        let mut status = Vec::new();
        if self.is_loaded(k) {
            status.push("In agent");
        }
        status.push(k.protection());
        if self.saved.borrow().contains(&k.private) {
            status.push("Passphrase saved");
        }
        let about: Vec<&str> = [keys::type_label(&k.kind), &k.comment, &k.fingerprint].into_iter().filter(|t| !t.is_empty()).collect();
        let used = self.used.borrow().get(n).cloned().unwrap_or_default();
        if crate::qt() {
            let (first, last) = about.split_at(about.len() - usize::from(!k.fingerprint.is_empty()));
            let mut detail: Vec<String> = [first.join(" · "), last.concat()].into_iter().filter(|t| !t.is_empty()).collect();
            if !used.is_empty() {
                detail.push(format!("Offered to: {used}"));
            }
            return Line { cells: vec![k.name(), status.join(" · ")], detail: detail.join("\n"), icon: "dialog-password".into(), tip: k.private.display().to_string(), ..Line::blank() };
        }
        Line { cells: vec![k.name(), status.join(" · "), used], detail: about.join(" · "), icon: "key".into(), tip: k.fingerprint.clone(), ..Line::blank() }
    }

    fn side(self: Rc<Self>, n: usize) {
        self.hosts_page.set(n == 1);
        self.chosen.set(None);
        if let Some(o) = app().sheets.of(&self) {
            o.select(first());
        }
    }
    fn find(self: Rc<Self>, text: &str) {
        self.filter.replace(text.into());
        app().change(SHEETS);
    }
    fn selected(self: Rc<Self>, lines: &[usize]) {
        self.chosen.set(lines.first().copied());
    }
    fn menu(self: Rc<Self>, lines: &[usize]) -> Vec<Item> {
        if lines.is_empty() {
            return Vec::new();
        }
        let item = |id: &'static str, label: &str| {
            let me = self.clone();
            Item::new(label, move || me.clone().button(id, (0.0, 0.0)))
        };
        if self.hosts_page.get() {
            return vec![item("forget", "Forget This Key…")];
        }
        let usable = self.key_now().is_some_and(|k| k.is_usable());
        let mut m = vec![item("all", "Offer to All Connections").when(usable).on(self.key_now().is_some_and(|k| offer::for_all(&k.private))), Item::line(), item("copy", "Copy Public Key").pictured("edit-copy"), item("install", "Install on Server…").pictured("network-server"), Item::line()];
        m.extend(self.key_menu());
        m
    }

    fn button(self: Rc<Self>, id: &str, at: At) {
        match id {
            "import" => self.choose_import(),
            "new" => self.new_key(),
            "all" => self.for_all(),
            "copy" => {
                if let Some(k) = self.key_now() {
                    crate::files::copy_text(&k.public_line);
                    toast("Public key copied");
                }
            }
            "install" => self.install(),
            "more" => {
                let lines: Vec<usize> = self.chosen.get().into_iter().collect();
                crate::menu::open(self.menu(&lines), at, 0.0, 0.0);
            }
            "forget" => self.forget_host(),
            _ => app().sheets.close_this(&self),
        }
    }
}
