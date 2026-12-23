//! SSH Keys: the keys, the agent, the encrypted key store and the keys of the
//! servers in known_hosts.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;

use shellship_model::exec::spawn_local;
use shellship_model::fileops::{MOVE_TO_TRASH, TRASH};
use shellship_model::keys::{self, Key, KeyType, KnownHost};
use shellship_model::keystore::{self, State};
use shellship_model::places;
use shellship_model::rt;
use shellship_model::vfs::Server;

use crate::app::{SHEETS, app};
use crate::menus::Item;
use crate::sheet::{At, Col, Line, Row, Sheet, Side, View, btn, col, sign};
use crate::sheets::ask::sure;
use crate::sheets::form::{Fields, Values, fill, get};
use crate::system;

#[derive(Default)]
struct Window {
    hosts_page: Cell<bool>,
    keys: RefCell<Vec<Key>>,
    /// The fingerprints of the keys in the agent; None: it does not run.
    agent: RefCell<Option<Vec<String>>>,
    /// The key files whose passphrase is saved.
    saved: RefCell<HashSet<PathBuf>>,
    store: RefCell<String>,
    hosts: RefCell<Vec<KnownHost>>,
    filter: RefCell<String>,
    chosen: Cell<Option<usize>>,
    busy: Cell<bool>,
}

pub fn open() {
    let w = Rc::new(Window::default());
    let o = super::show(w.clone(), "");
    w.read(move || o.select([0]));
}

fn account(k: &Key) -> String {
    format!("key | {}", k.private.display())
}

fn toast(text: &str) {
    app().toast(text);
}

impl Window {
    /// Look at the files and ask the agent, without holding up the window.
    fn read(self: &Rc<Self>, then: impl FnOnce() + 'static) {
        let me = self.clone();
        self.busy.set(true);
        app().change(SHEETS);
        spawn_local(async move {
            let (all, agent, saved, hosts) = rt::blocking(|| {
                let all = keys::all_keys();
                let saved: HashSet<PathBuf> = all.iter().filter(|k| k.encrypted == Some(true) && system::secret(&account(k)).is_some()).map(|k| k.private.clone()).collect();
                let hosts = std::fs::read_to_string(keys::known_hosts_file()).unwrap_or_default();
                (all, keys::agent_fingerprints(), saved, keys::parse_known_hosts(&hosts))
            })
            .await;
            me.keys.replace(all);
            me.agent.replace(agent);
            me.saved.replace(saved);
            me.hosts.replace(hosts);
            me.store.replace(keystore::describe());
            me.busy.set(false);
            then();
            app().change(SHEETS);
        });
    }

    /// Do something, say what happened and look again.
    fn work(self: &Rc<Self>, what: impl Future<Output = Result<String, String>> + 'static) {
        let me = self.clone();
        spawn_local(async move {
            match what.await {
                Ok(t) if t.is_empty() => {}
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
        if let Some(locked) = k.encrypted {
            m.push(item(if self.is_loaded(&k) { "Remove from Agent" } else { "Add to Agent" }, Window::agent).when(self.agent.borrow().is_some()));
            m.push(item(if locked { "Change Passphrase…" } else { "Set Passphrase…" }, Window::passphrase));
            m.push(item("Forget Saved Passphrase", Window::forget).when(self.saved.borrow().contains(&k.private)));
            m.push(Item::line());
        }
        if k.in_store {
            m.push(item("Export…", Window::export));
            m.push(item("Delete…", Window::remove));
        } else {
            if k.encrypted.is_some() && matches!(keystore::state(), State::Locked | State::Unlocked) {
                m.push(item("Copy to Key Store", |w, k| w.import(k.private)));
            }
            m.push(item(&format!("{MOVE_TO_TRASH}…"), Window::trash));
        }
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
            rt::blocking(move || system::keep_secret(&account(&k), "")).await?;
            Ok("Saved passphrase forgotten".into())
        });
    }

    fn passphrase(self: &Rc<Self>, k: Key) {
        let me = self.clone();
        spawn_local(async move {
            let old = k.encrypted == Some(true);
            let title = format!("Passphrase of {}", k.name());
            let Some((old, new)) = new_password(&title, "", "Change", old.then_some("Current passphrase"), true).await else { return };
            me.work(async move {
                rt::blocking(move || {
                    keys::change_passphrase(&k.private, &old, &new).map_err(|e| format!("Not changed: {e}"))?;
                    // A saved copy of the old one would be wrong now.
                    let had = system::secret(&account(&k)).is_some();
                    system::keep_secret(&account(&k), "")?;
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
            if sure(&format!("Move {} to the {TRASH}?", k.name()), text, btn("trash", MOVE_TO_TRASH).danger()).await {
                let files: Vec<PathBuf> = [k.private.clone(), k.private.with_extension("pub")].into_iter().filter(|p| p.exists()).collect();
                me.work(async move { rt::blocking(move || files.iter().try_for_each(|p| system::trash(p).map_err(|e| format!("{}: {e}", p.display())))).await.map(|()| String::new()) });
            }
        });
    }

    fn remove(self: &Rc<Self>, k: Key) {
        let me = self.clone();
        spawn_local(async move {
            let text = "The key can't be restored unless you exported it. Servers that only accept this key will refuse you.";
            if sure(&format!("Delete {}?", k.name()), text, btn("delete", "Delete").danger()).await {
                me.work(async move { keystore::remove(k.id()).await.map(|()| "Deleted from the key store".into()) });
            }
        });
    }

    fn export(self: &Rc<Self>, k: Key) {
        let me = self.clone();
        spawn_local(async move {
            let Some((_, pass)) = new_password(&format!("Export {}", k.name()), "The file gets its own passphrase.", "Choose File…", None, true).await else { return };
            let Some(file) = rfd::AsyncFileDialog::new().set_title("Export Private Key").set_file_name("exported_key").save_file().await else { return };
            let path = file.path().to_path_buf();
            let text = format!("Exported to {}", path.display());
            me.work(async move { keystore::export(k.id(), path, pass).await.map(|()| text) });
        });
    }

    fn import(self: &Rc<Self>, path: PathBuf) {
        let text = format!("Copied into the key store. {} is still there", path.display());
        self.work(async move { keystore::import(path).await.map(|()| text) });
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
            let kind = if names.is_empty() { "text" } else { "combo" };
            let mut f = Fields::new(&format!("Install {} on a Server", k.name()), "Install", move |_| vec![Row::new(kind, "server", "Server").hint("alias, host or user@host[:port]").choices(names.clone())]);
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
                let mut rows = vec![Row::new("choice", "kind", "Type").choices(kinds.clone())];
                if store {
                    rows.push(Row::new("choice", "place", "Keep it in").choices(vec![("file".into(), "File in ~/.ssh".into()), ("store".into(), "Encrypted key store".into())]));
                }
                let own = get(v, "place") == "file";
                if own {
                    rows.push(Row::new("text", "file", "File in ~/.ssh"));
                }
                rows.push(Row::new("text", "comment", "Comment"));
                if own {
                    rows.push(Row::new("password", "first", "Passphrase").hint("recommended"));
                    rows.push(Row::new("password", "again", "Again"));
                }
                rows
            });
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
            let values = Values::from([("kind", first.into()), ("place", "file".into()), ("file", free_name(first)), ("comment", system::who()), ("first", String::new()), ("again", String::new())]);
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

    // ---- the key store ---------------------------------------------------------------------------

    fn store_button() -> &'static str {
        match keystore::state() {
            State::Off if keystore::exists() => "Turn On",
            State::Off | State::New => "Set Up…",
            State::Locked => "Unlock…",
            State::Unlocked => "Lock",
        }
    }

    fn change_store(self: &Rc<Self>) {
        match keystore::state() {
            State::Off if keystore::exists() => self.work(async { keystore::turn(true).map(|()| String::new()) }),
            State::Off | State::New => {
                let me = self.clone();
                spawn_local(async move {
                    if let Some((_, new)) = new_password("Set Up the Key Store", &keystore::set_up(), "Set Up", None, false).await {
                        me.work(async move { keystore::create(new).await.map(|()| "The key store is ready".into()) });
                    }
                });
            }
            State::Locked => self.work(async { keystore::unlock().await.map(|_| String::new()) }),
            State::Unlocked => {
                keystore::lock();
                self.read(|| {});
            }
        }
    }

    fn store_menu(self: &Rc<Self>) -> Vec<Item> {
        let (a, b, c) = (self.clone(), self.clone(), self.clone());
        vec![
            Item::new("Import Key File…", move || {
                let me = a.clone();
                spawn_local(async move {
                    let d = rfd::AsyncFileDialog::new().set_title("Import a Private Key").set_directory(keys::ssh_dir());
                    if let Some(f) = d.pick_file().await {
                        me.import(f.path().to_path_buf());
                    }
                });
            }),
            Item::new("Change Master Password…", move || {
                let me = b.clone();
                spawn_local(async move {
                    if let Some((old, new)) = new_password("Change Master Password", "", "Change", Some("Current password"), false).await {
                        me.work(async move { keystore::change_password(old, new).await.map(|()| "Master password changed".into()) });
                    }
                });
            }),
            Item::new("Turn Off", move || c.work(async { keystore::turn(false).map(|()| String::new()) })),
        ]
    }

    fn forget_host(self: &Rc<Self>) {
        let Some(h) = self.chosen.get().and_then(|n| self.found().into_iter().nth(n)) else { return };
        let me = self.clone();
        spawn_local(async move {
            let name = host_name(&h);
            if sure(&format!("Forget the key of {name}?"), "The next connection will show its key again and ask whether to trust it.", btn("forget", "Forget").danger()).await {
                me.work(async move { keys::remove_known_host_lines(&keys::known_hosts_file(), &[h.line]).map(|()| format!("Forgot {name}")) });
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

/// Ask for a new password twice, and maybe for the present one: (present, new).
async fn new_password(title: &str, text: &str, button: &str, old: Option<&'static str>, may_be_empty: bool) -> Option<(String, String)> {
    let mut f = Fields::new(title, button, move |_| {
        let mut rows: Vec<Row> = old.map(|t| Row::new("password", "old", t)).into_iter().collect();
        rows.push(Row::new("password", "new", if may_be_empty { "New passphrase" } else { "Master password" }).hint(if may_be_empty { "empty for none" } else { "" }));
        rows.push(Row::new("password", "again", "Again"));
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

impl Sheet for Window {
    fn size(&self) -> &'static str {
        "keys"
    }

    fn view(&self) -> View {
        let hosts = self.hosts_page.get();
        let page = |title: &str, icon: &str, on: bool| Side { title: title.into(), icon: icon.into(), on, ..Side::default() };
        let v = View {
            title: "SSH Keys".into(),
            side: Some(vec![page("Keys", "key", !hosts), page("Known Hosts", "server", hosts)]),
            side_width: 20.0,
            busy: self.busy.get(),
            right: vec![btn("close", "Close")],
            ..View::default()
        };
        let one = self.chosen.get().is_some();
        if hosts {
            let (all, found) = (self.hosts.borrow().len(), self.found().len());
            return View {
                find: Some(("Filter by host or fingerprint".into(), self.filter.borrow().clone())),
                columns: vec![col("Host", 1.3), col("Type", 0.7), Col { mono: true, ..col("Fingerprint", 2.0) }],
                count: found,
                status: if all == 0 { "No known hosts yet" } else if found == 0 { "No matches" } else { "" }.into(),
                left: vec![btn("forget", "Forget This Key…").when(one && found > 0)],
                ..v
            };
        }
        let mut store = Row::new("item", "store", "Encrypted key store").value(self.store.borrow().as_str());
        store.icon = "lock";
        store.buttons = vec![btn("change", Window::store_button())];
        if matches!(keystore::state(), State::Locked | State::Unlocked) {
            store.buttons.push(sign("more", "more", "More"));
        }
        let count = self.keys.borrow().len();
        let agent = match self.agent.borrow().as_ref().map(Vec::len) {
            None => "ssh-agent is not running".to_string(),
            Some(1) => "ssh-agent has 1 key".into(),
            Some(n) => format!("ssh-agent has {n} keys"),
        };
        View {
            rows: vec![store],
            columns: vec![col("Key", 1.6), col("Status", 1.0)],
            count,
            tall: true,
            status: match () {
                () if self.busy.get() => String::new(),
                () if count == 0 => format!("No keys yet · {agent}"),
                () => agent,
            },
            left: vec![btn("new", "New Key…"), btn("copy", "Copy Public Key").when(one), btn("install", "Install on Server…").when(one), sign("more", "more", "More").when(one)],
            ..v
        }
    }

    fn line(&self, n: usize) -> Line {
        if self.hosts_page.get() {
            let Some(h) = self.found().into_iter().nth(n) else { return Line::default() };
            let kind = h.marker.iter().map(String::as_str).chain([keys::type_label(&h.kind)]).collect::<Vec<_>>().join(" · ");
            return Line { tip: h.fingerprint.clone(), cells: vec![host_name(&h), kind, h.fingerprint], ..Line::default() };
        }
        let all = self.keys.borrow();
        let Some(k) = all.get(n) else { return Line::default() };
        let mut status = Vec::new();
        if self.is_loaded(k) {
            status.push("In agent");
        }
        status.push(match k.encrypted {
            Some(true) => "Passphrase",
            Some(false) => "No passphrase",
            None if k.in_store => "Key store",
            None => "Public key only",
        });
        if self.saved.borrow().contains(&k.private) {
            status.push("Passphrase saved");
        }
        let about: Vec<&str> = [keys::type_label(&k.kind), &k.comment, &k.fingerprint].into_iter().filter(|t| !t.is_empty()).collect();
        Line { cells: vec![k.name(), status.join(" · ")], detail: about.join(" · "), icon: "key", tip: k.fingerprint.clone(), ..Line::default() }
    }

    fn side(self: Rc<Self>, n: usize) {
        self.hosts_page.set(n == 1);
        self.chosen.set(None);
        if let Some(o) = app().sheets.of(&self) {
            o.select([0]);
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
        let mut m = vec![item("copy", "Copy Public Key"), item("install", "Install on Server…"), Item::line()];
        m.extend(self.key_menu());
        m
    }

    fn press(self: Rc<Self>, _id: &str, button: &str, at: At) {
        match button {
            "change" => self.change_store(),
            _ => app().menus.open(self.store_menu(), at, 0.0, 0.0),
        }
    }

    fn button(self: Rc<Self>, id: &str, at: At) {
        match id {
            "new" => self.new_key(),
            "copy" => {
                if let Some(k) = self.key_now() {
                    crate::files::copy_text(&k.public_line);
                    toast("Public key copied");
                }
            }
            "install" => self.install(),
            "more" => app().menus.open(self.key_menu(), at, 0.0, 0.0),
            "forget" => self.forget_host(),
            _ => app().sheets.close_this(&self),
        }
    }
}
