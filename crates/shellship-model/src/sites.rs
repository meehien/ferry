//! Connections: what belongs to one server, set where the connection is made
//! ("Connect to Server"). What is general, or shared between connections, is
//! in options.rs.
//!
//! A connection is known by its server's label ("user@host:port", or an alias
//! from ~/.ssh/config), and has values in [server:LABEL] of settings.ini.
//! Connections that were saved, and the aliases, are in the lists; for others
//! ShellShip only remembers the values for the next time.

use std::collections::BTreeMap;

use crate::options::{self, Row, Shape};
use crate::proxy::Proxy;
use crate::signs::Sign;
use crate::settings::{self, Change};
use crate::vfs::{Location, Server};

type Pairs = Vec<(String, String)>;
type Values = BTreeMap<String, String>;

/// Set for connections that the user saved.
const SAVED: &str = "saved";
/// Set for those that are always in the menu of connections.
const PINNED: &str = "favorite";

enum Kind {
    Text { hint: &'static str },
    /// With a button to choose one.
    File { hint: &'static str, folder: bool },
    /// The same, with ShellShip's keys and those of ~/.ssh to choose from.
    Key { hint: &'static str },
    Choice(fn() -> Pairs),
    Icon,
    /// An option from Settings that a server can have its own value for.
    Shared,
}

struct Field {
    id: &'static str,
    section: &'static str,
    title: &'static str,
    help: &'static str,
    kind: Kind,
    /// The value as it is stored, or why it can't be.
    check: fn(&str) -> Result<String, String>,
    /// It is used when connecting: an open connection is closed for a new value.
    connects: bool,
}

const fn field(id: &'static str, section: &'static str, title: &'static str, help: &'static str, kind: Kind, check: fn(&str) -> Result<String, String>, connects: bool) -> Field {
    Field { id, section, title, help, kind, check, connects }
}

/// The address: not values of the connection, but what it is known by.
const ADDRESS: [Field; 3] = [
    field("host", "Connection", "Host", "", Kind::Text { hint: "server.example" }, line, true),
    field("port", "Connection", "Port", "", Kind::Text { hint: "22, or from ~/.ssh/config" }, line, true),
    field("user", "Connection", "User", "", Kind::Text { hint: "as in ~/.ssh/config" }, line, true),
];

const FIELDS: [Field; 26] = [
    field("name", "Connection", "Name", "", Kind::Text { hint: "" }, line, false),
    field("group", "Connection", "Group", "", Kind::Text { hint: "" }, line, false),
    field("icon", "Connection", "Icon", "", Kind::Icon, icon, false),
    field("colour", "Connection", "Color", "", Kind::Choice(colours), choice_of_colour, false),
    field("note", "Connection", "Note", "", Kind::Text { hint: "" }, line, false),
    field("protocol", "Files", "Protocol", crate::protocol::HINT, Kind::Choice(|| pairs(crate::protocol::CHOICES)), |v| one_of(crate::protocol::CHOICES, v), true),
    field("remote-folder", "Files", "Start in", "", Kind::Text { hint: "the login folder" }, remote_folder, false),
    field("local-folder", "Files", "Local folder", "Opens in the other pane when you connect", Kind::File { hint: "", folder: true }, local_folder, false),
    field("temporary-names", "Files", "", "", Kind::Shared, |v| shared("temporary-names", v), false),
    field("verify-copies", "Files", "", "", Kind::Shared, |v| shared("verify-copies", v), false),
    field("tar-folders", "Files", "", "", Kind::Shared, |v| shared("tar-folders", v), false),
    field("leave-out", "Files", "", "", Kind::Shared, |v| shared("leave-out", v), false),
    field("upload-file-mode", "Files", "", "", Kind::Shared, |v| shared("upload-file-mode", v), false),
    field("upload-folder-mode", "Files", "", "", Kind::Shared, |v| shared("upload-folder-mode", v), false),
    field("upload-on-save", "Files", "", "", Kind::Shared, |v| shared("upload-on-save", v), false),
    field("encoding", "Files", "File name encoding", "For servers whose file names look garbled",
          Kind::Choice(|| pairs(crate::encoding::CHARSETS)), |v| one_of(crate::encoding::CHARSETS, v), true),
    field("sftp-server", "Files", "SFTP server command", "To work as another user, for example sudo -n /usr/lib/openssh/sftp-server. sudo can't ask for a password here",
          Kind::Text { hint: "the server's own" }, line, true),
    field("key-file", "SSH", "SSH key", "", Kind::Key { hint: "any of your keys" }, key_file, true),
    field("ssh-engine", "SSH", "", "", Kind::Shared, |v| shared("ssh-engine", v), true),
    field("compression", "SSH", "Compression", "", Kind::Choice(|| pairs(COMPRESSION)), |v| one_of(COMPRESSION, v), true),
    field("keepalive", "SSH", "Keep the connection alive", "", Kind::Choice(|| pairs(KEEPALIVE)), |v| one_of(KEEPALIVE, v), true),
    field("jump", "Network", "Jump host", "Several are separated by commas", Kind::Text { hint: "user@gateway.example" }, jump, true),
    field("proxy", "Network", "Proxy", "", Kind::Text { hint: "socks5:// or http://host:port" }, proxy, true),
    field("address-family", "Network", "Internet protocol", "", Kind::Choice(|| pairs(FAMILY)), |v| one_of(FAMILY, v), true),
    // Not shown.
    field(SAVED, "", "", "", Kind::Shared, |v| one_of(&[("true", "")], v), false),
    field(PINNED, "", "", "", Kind::Shared, |v| one_of(&[("true", "")], v), false),
];

const COMPRESSION: &[(&str, &str)] = &[("", "As in ~/.ssh/config"), ("yes", "On"), ("no", "Off")];
const KEEPALIVE: &[(&str, &str)] = &[("", "As in ~/.ssh/config"), ("15", "Every 15 seconds"), ("30", "Every 30 seconds"), ("60", "Every minute"), ("300", "Every 5 minutes")];
const FAMILY: &[(&str, &str)] = &[("", "IPv4 and IPv6"), ("inet", "IPv4 only"), ("inet6", "IPv6 only")];

fn pairs(p: &[(&str, &str)]) -> Pairs {
    p.iter().map(|(v, l)| (v.to_string(), l.to_string())).collect()
}

fn colours() -> Pairs {
    let mut all = pairs(&[("", "None")]);
    all.extend(pairs(crate::tags::COLOURS));
    all
}

// ---- what a value can be -----------------------------------------------------------------------

fn line(v: &str) -> Result<String, String> {
    if v.contains(char::is_control) { Err("It has characters that can't be shown.".into()) } else { Ok(v.trim().into()) }
}

fn one_of(all: &[(&str, &str)], v: &str) -> Result<String, String> {
    if v.is_empty() || all.iter().any(|(id, _)| *id == v) { Ok(v.into()) } else { Err(format!("“{v}” is not possible.")) }
}

fn icon(v: &str) -> Result<String, String> {
    if v.is_empty() || crate::signs::label(v).is_some() { Ok(v.into()) } else { Err(format!("“{v}” is not possible.")) }
}

fn choice_of_colour(v: &str) -> Result<String, String> {
    one_of(crate::tags::COLOURS, v)
}

fn shared(id: &str, v: &str) -> Result<String, String> {
    if v.is_empty() || options::possible(id, v) { Ok(v.into()) } else { Err(format!("“{v}” is not possible.")) }
}

fn remote_folder(v: &str) -> Result<String, String> {
    let v = line(v)?;
    if v.is_empty() || v.starts_with('/') || v == "~" || v.starts_with("~/") {
        // "/" stays.
        return Ok(if v.len() > 1 { v.trim_end_matches('/').into() } else { v });
    }
    Err("Enter a full path on the server, like /var/www or ~/projects.".into())
}

fn local_folder(v: &str) -> Result<String, String> {
    let v = line(v)?;
    if v.is_empty() || crate::places::expand_home(&v).is_absolute() { Ok(v) } else { Err(crate::places::FULL_PATH.into()) }
}

fn key_file(v: &str) -> Result<String, String> {
    let v = line(v)?;
    if v.contains("${") { Err("Enter the key's path, like ~/.ssh/id_ed25519.".into()) } else { Ok(v) }
}

/// Before it is used: the key is there, and one that ssh reads.
fn key_problem(v: &str) -> Option<String> {
    let path = crate::places::expand(v);
    let mut start = [0; 24];
    let n = match std::fs::File::open(&path).and_then(|mut f| std::io::Read::read(&mut f, &mut start)) {
        Ok(n) => n,
        Err(e) => return Some(format!("Can't read {}: {e}", path.display())),
    };
    start[..n].starts_with(b"PuTTY-User-Key-File").then(|| "This is a PuTTY key, which ssh can't read. Import it in SSH Keys, and choose the new one here.".into())
}

fn jump(v: &str) -> Result<String, String> {
    let hosts: Vec<&str> = v.split(',').map(str::trim).filter(|h| !h.is_empty()).collect();
    match hosts.iter().find(|h| !host_is_plain(h)) {
        Some(h) => Err(format!("“{h}” is not a host.")),
        None => Ok(hosts.join(",")),
    }
}

/// It can be a word of ssh's command line and of its options.
fn host_is_plain(h: &str) -> bool {
    !h.is_empty() && !h.starts_with('-') && !h.contains(|c: char| c.is_whitespace() || c.is_control() || "'\"\\$`,;|&<>(){}*?!#".contains(c))
}

fn proxy(v: &str) -> Result<String, String> {
    if v.trim().is_empty() {
        return Ok(String::new());
    }
    Proxy::parse(v).map(|p| p.to_string()).ok_or_else(|| "Enter a proxy as socks5://host:port or http://host:port.".into())
}

/// From the settings file: only what the form would accept too.
pub(crate) fn is_value(id: &str, value: &str) -> bool {
    !value.is_empty() && FIELDS.iter().any(|f| f.id == id && (f.check)(value).as_deref() == Ok(value))
}

// ---- the values in use --------------------------------------------------------------------------

/// A server's own value ("" = none).
pub fn value(label: &str, id: &str) -> String {
    settings::peek(|s| s.servers.get(label).and_then(|m| m.get(id)).cloned()).unwrap_or_default()
}

/// The name to show for a server.
pub fn title(server: &Server) -> String {
    let label = server.label();
    Some(value(&label, "name")).filter(|n| !n.is_empty()).unwrap_or(label)
}

/// Options for ssh ("Key=Value", as after -o), from the connection's values.
pub(crate) fn ssh_options(label: &str) -> Vec<String> {
    let get = |id| Some(value(label, id)).filter(|v| !v.is_empty());
    let mut out = Vec::new();
    if let Some(k) = get("key-file") {
        // Only this one: neither those of the agent, nor the usual names in ~/.ssh.
        out.extend(["IdentitiesOnly=yes".into(), crate::offer::identity(&crate::places::expand(&k))]);
    }
    if let Some(p) = get("proxy").and_then(|p| Proxy::parse(&p)) {
        out.push(format!("ProxyCommand={}", p.command()));
    }
    for (id, key) in [("jump", "ProxyJump"), ("address-family", "AddressFamily"), ("compression", "Compression"), ("keepalive", "ServerAliveInterval")] {
        out.extend(get(id).map(|v| format!("{key}={v}")));
    }
    out
}

/// Where a new tab on the server starts; `home` is the login folder.
pub fn start_folder(server: &Server, home: &str) -> String {
    let folder = value(&server.label(), "remote-folder");
    match folder.strip_prefix('~') {
        Some(rest) => format!("{}{rest}", home.trim_end_matches('/')),
        None if folder.is_empty() => home.into(),
        None => folder,
    }
}

// ---- the list --------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Site {
    pub server: Server,
    pub label: String,
    /// Its name, or its label.
    pub title: String,
    pub group: String,
    pub sign: Sign,
    pub note: String,
    /// It can be deleted here. Others are in ~/.ssh/config.
    pub saved: bool,
    /// Always in the menu of connections.
    pub pinned: bool,
}

impl Site {
    /// Every word (in lower case) is somewhere in it.
    pub fn matches(&self, words: &[String]) -> bool {
        let text = format!("{} {} {} {}", self.title, self.label, self.group, self.note).to_lowercase();
        words.iter().all(|w| text.contains(w.as_str()))
    }
}

/// The group of the aliases that have no other.
pub const SSH_CONFIG: &str = "~/.ssh/config";

/// Saved connections and the hosts of ~/.ssh/config: those without a group,
/// the groups, then the rest of ~/.ssh/config.
pub fn all() -> Vec<Site> {
    let aliases = crate::sshconfig::hosts();
    let site = |label: &str, own: Option<&Values>, alias: bool| {
        let get = |id: &str| own.and_then(|m| m.get(id)).cloned().unwrap_or_default();
        let name = get("name");
        let group = get("group").split('/').map(str::trim).filter(|p| !p.is_empty()).collect::<Vec<_>>().join("/");
        Some(Site {
            server: if alias { Server::new(label) } else { Server::parse(label)? },
            label: label.into(),
            title: if name.is_empty() { label.into() } else { name },
            group: if group.is_empty() && alias { SSH_CONFIG.into() } else { group },
            sign: Sign { icon: Some(get("icon")).filter(|i| !i.is_empty()).unwrap_or_else(|| "server".into()), colour: get("colour") },
            note: get("note"),
            saved: !alias,
            pinned: !get(PINNED).is_empty(),
        })
    };
    let mut out: Vec<Site> = settings::peek(|s| {
        let saved = s.servers.iter().filter(|(l, m)| m.contains_key(SAVED) && !aliases.contains(l)).filter_map(|(l, m)| site(l, Some(m), false));
        saved.chain(aliases.iter().filter_map(|a| site(a, s.servers.get(a), true))).collect()
    });
    // Stable: the aliases keep the order of the file.
    out.sort_by_key(|s| {
        let last = s.group == SSH_CONFIG;
        (last, s.group.to_lowercase(), if last { String::new() } else { s.title.to_lowercase() })
    });
    out
}

/// A part of the lists of connections: a group, or a connection.
#[derive(Clone, Debug, PartialEq)]
pub enum Branch {
    /// Its name, its place ("Work/Web") and what is in it.
    Group(String, String, Vec<Branch>),
    One(Site),
}

/// The connections in their groups. A "/" in the name of a group makes one in another. Groups come first, and
/// ~/.ssh/config at the end.
pub fn branches(sites: Vec<Site>) -> Vec<Branch> {
    fn put(to: &mut Vec<Branch>, path: &str, parts: &[&str], site: Site) {
        let Some((first, rest)) = parts.split_first() else { return to.push(Branch::One(site)) };
        let path = if path.is_empty() { (*first).to_string() } else { format!("{path}/{first}") };
        let at = to.iter().position(|b| matches!(b, Branch::Group(_, p, _) if *p == path)).unwrap_or_else(|| {
            let at = to.iter().take_while(|b| matches!(b, Branch::Group(..))).count();
            to.insert(at, Branch::Group((*first).into(), path.clone(), Vec::new()));
            at
        });
        if let Branch::Group(_, _, inside) = &mut to[at] {
            put(inside, &path, rest, site);
        }
    }
    let (config, own): (Vec<Site>, Vec<Site>) = sites.into_iter().partition(|s| s.group == SSH_CONFIG);
    let mut out = Vec::new();
    for s in own {
        let group = s.group.clone();
        let parts: Vec<&str> = group.split('/').filter(|p| !p.is_empty()).collect();
        put(&mut out, "", &parts, s);
    }
    if !config.is_empty() {
        out.push(Branch::Group(SSH_CONFIG.into(), SSH_CONFIG.into(), config.into_iter().map(Branch::One).collect()));
    }
    out
}

/// A line of the list in the window for connections.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub depth: usize,
    pub title: String,
    /// None: a group.
    pub site: Option<Site>,
    /// A group's place, for [`fold`], and whether it is open.
    pub group: String,
    pub open: bool,
}

/// The lines for connections with these words in them (any without words). A search opens all groups.
pub fn lines(search: &str) -> Vec<Line> {
    fn add(from: Vec<Branch>, depth: usize, folded: &[String], out: &mut Vec<Line>) {
        for b in from {
            match b {
                Branch::Group(title, group, inside) => {
                    let open = !folded.contains(&group);
                    out.push(Line { depth, title, site: None, group, open });
                    if open {
                        add(inside, depth + 1, folded, out);
                    }
                }
                Branch::One(s) => out.push(Line { depth, title: s.title.clone(), site: Some(s), group: String::new(), open: false }),
            }
        }
    }
    let words: Vec<String> = search.split_whitespace().map(str::to_lowercase).collect();
    let folded = if words.is_empty() { settings::peek(|s| s.folded.clone()) } else { Vec::new() };
    let mut out = Vec::new();
    add(branches(all().into_iter().filter(|s| s.matches(&words)).collect()), 0, &folded, &mut out);
    out
}

/// Close or open a group in the list.
pub fn fold(group: &str, closed: bool) {
    settings::update(Change::Session, |s| {
        s.folded.retain(|g| g != group);
        if closed {
            s.folded.push(group.into());
        }
    });
}

/// What the list shows of a connection beside its title.
pub fn tip(s: &Site) -> String {
    let label = if s.title == s.label { "" } else { s.label.as_str() };
    [label, s.note.as_str()].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n")
}

/// So many are in the menu itself. More are only there when they are pinned.
const TOP: usize = 5;
/// After so many seconds a use counts half.
const HALF: f64 = 30.0 * 24.0 * 3600.0;

fn score((score, at): (f64, i64), now: i64) -> f64 {
    score * 0.5f64.powf((now - at).max(0) as f64 / HALF)
}

/// The user has connected to it.
pub(crate) fn visited(label: &str) {
    let now = crate::fmt::now_secs();
    settings::update(Change::Session, |s| {
        let v = s.visits.entry(label.into()).or_insert((0.0, now));
        *v = (score(*v, now) + 1.0, now);
    });
}

/// The pinned ones by name, and the others.
fn split() -> (Vec<Site>, Vec<Site>) {
    let (mut pinned, others): (Vec<Site>, Vec<Site>) = all().into_iter().partition(|s| s.pinned);
    pinned.sort_by_key(|s| s.title.to_lowercase());
    (pinned, others)
}

#[must_use]
pub fn pinned() -> Vec<Site> {
    split().0
}

/// Those of the menu itself: the pinned ones by name, then the most used ones while there is room.
#[must_use]
pub fn top() -> Vec<Site> {
    let (mut pinned, others) = split();
    let now = crate::fmt::now_secs();
    let (visits, recent) = settings::peek(|s| (s.visits.clone(), s.recent.clone()));
    // Without a count, the folders that were open last say something.
    let recent: Vec<String> = recent.iter().filter_map(|r| Some(Location::decode(r)?.server()?.label())).collect();
    let mut used: Vec<(f64, usize, Site)> = others
        .into_iter()
        .filter_map(|s| {
            let last = recent.iter().position(|r| *r == s.label);
            let often = visits.get(&s.label).map(|v| score(*v, now));
            (often.is_some() || last.is_some()).then(|| (often.unwrap_or(0.0), last.unwrap_or(usize::MAX), s))
        })
        .collect();
    used.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    let room = TOP.saturating_sub(pinned.len());
    pinned.extend(used.into_iter().take(room).map(|(_, _, s)| s));
    pinned
}

/// Ways to show the groups in the menu All Connections. The first is the usual one.
pub const GROUP_STYLES: &[(&str, &str)] = &[("shaded", "Shaded names"), ("tree", "Tree"), ("blocks", "Blocks")];

/// The chosen one.
#[must_use]
pub fn group_style() -> &'static str {
    settings::peek(|s| GROUP_STYLES.iter().find(|(id, _)| *id == s.connection_groups).unwrap_or(&GROUP_STYLES[0]).0)
}

/// A group's name as a heading: "Work / Web".
#[must_use]
pub fn heading(group: &str) -> String {
    if group == SSH_CONFIG { group.into() } else { group.replace('/', " / ") }
}

/// A connection stays in the menu, or no longer. One that was not saved is saved with it.
pub fn pin(server: &Server, on: bool) {
    let label = server.label();
    let alias = crate::sshconfig::hosts().contains(&label);
    change_values(&label, |m| {
        if !on {
            m.remove(PINNED);
            return;
        }
        m.insert(PINNED.into(), "true".into());
        if !alias {
            m.insert(SAVED.into(), "true".into());
        }
    });
}

fn change_values(label: &str, f: impl FnOnce(&mut Values)) {
    settings::update(Change::Favorites, |s| {
        let mut m = s.servers.remove(label).unwrap_or_default();
        f(&mut m);
        if !m.is_empty() {
            s.servers.insert(label.into(), m);
        }
    });
}

// ---- keys and the connections that use them ------------------------------------------------------

fn uses(label: &str, key: &std::path::Path) -> bool {
    let v = value(label, "key-file");
    !v.is_empty() && crate::places::expand(&v) == key
}

/// The connections that use a key file.
pub fn with_key(key: &std::path::Path) -> Vec<Site> {
    all().into_iter().filter(|s| uses(&s.label, key)).collect()
}

/// No connection has the key chosen any more.
pub(crate) fn no_key(key: &std::path::Path) {
    for s in with_key(key) {
        change_values(&s.label, |m| drop(m.remove("key-file")));
    }
}

/// The colour and the icon of a connection, from one of its tabs.
pub(crate) fn set_sign(label: &str, sign: &Sign) {
    let new = [("colour", &sign.colour), ("icon", &sign.icon)];
    if new.iter().any(|(id, v)| value(label, id) != **v) {
        change_values(label, |m| {
            for (id, v) in new {
                if v.is_empty() { m.remove(id) } else { m.insert(id.into(), v.clone()) };
            }
        });
    }
}

/// Key files have another path now: (from, to).
pub(crate) fn keys_moved(files: &[(std::path::PathBuf, std::path::PathBuf)]) {
    crate::offer::moved(files);
    let all: Vec<String> = settings::peek(|s| s.servers.keys().cloned().collect());
    for (from, to) in files {
        for label in all.iter().filter(|l| uses(l, from)) {
            change_values(label, |m| drop(m.insert("key-file".into(), crate::places::shorten(to))));
        }
    }
}

/// Remove a saved connection and all its values.
pub fn remove(label: &str) {
    settings::update(Change::Favorites, |s| {
        s.servers.remove(label);
        s.visits.remove(label);
    });
}

// ---- the form ---------------------------------------------------------------------------------------

/// What saving did.
#[derive(Debug, PartialEq)]
pub struct Saved {
    pub server: Server,
    /// The connection was closed because values that it uses changed. Tabs on
    /// it have to read their folders again.
    pub closed: bool,
    /// The folder for the other pane.
    pub local_folder: Option<std::path::PathBuf>,
}

/// Which field is wrong, and why.
#[derive(Debug, PartialEq)]
pub struct Problem {
    pub id: &'static str,
    pub text: String,
}

/// A connection while it is edited. Nothing is checked before it is used, so
/// that a field can be wrong while the user types in it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    /// The label it has in the settings; None: a new one.
    old: Option<String>,
    values: Values,
    /// `values` as they were loaded.
    before: Values,
}

impl Draft {
    /// A new connection, or the values of one that ShellShip knows or is connected to.
    pub fn load(label: Option<&str>) -> Draft {
        let Some(label) = label else { return Draft::default() };
        let mut values = settings::peek(|s| s.servers.get(label).cloned()).unwrap_or_default();
        if let Some(s) = Server::parse(label) {
            let (user, host) = split_user(&s.host);
            values.insert("host".into(), host.into());
            values.insert("user".into(), user.into());
            values.insert("port".into(), s.port.map(|p| p.to_string()).unwrap_or_default());
        } else {
            values.insert("host".into(), label.into());
        }
        values.retain(|_, v| !v.is_empty());
        Draft { old: Some(label.into()), before: values.clone(), values }
    }

    /// The same values for another server.
    pub fn duplicate(&self) -> Draft {
        let mut d = Draft { old: None, ..self.clone() };
        if let Some(n) = d.values.get_mut("name") {
            n.push_str(" (copy)");
        }
        d.values.remove(SAVED);
        d.values.remove(PINNED);
        d.before = Values::new();
        d
    }

    /// The label of the connection that is edited.
    pub fn label(&self) -> Option<&str> {
        self.old.as_deref()
    }

    /// There is something in it to make another one of.
    pub fn can_be_copied(&self) -> bool {
        self.old.is_some() || !self.get("host").trim().is_empty()
    }

    /// It can be deleted here.
    pub fn saved(&self) -> bool {
        self.old.is_some() && self.before.contains_key(SAVED)
    }

    /// What its window calls it.
    pub fn title(&self) -> String {
        match (self.get("name").trim(), &self.old) {
            ("", Some(label)) => label.clone(),
            ("", None) => "New Connection".into(),
            (name, _) => name.into(),
        }
    }

    pub fn get(&self, id: &str) -> &str {
        self.values.get(id).map_or("", String::as_str)
    }

    pub fn set(&mut self, id: &str, value: &str) {
        if value.trim().is_empty() {
            self.values.remove(id);
        } else {
            self.values.insert(id.into(), value.into());
        }
    }

    /// It differs from what is saved.
    pub fn changed(&self) -> bool {
        self.values != self.before
    }

    /// One row, to show it again after a change.
    pub fn row_of(&self, id: &str) -> Option<Row> {
        ADDRESS.iter().chain(&FIELDS).find(|f| f.id == id).map(|f| self.row(f))
    }

    pub fn rows(&self) -> Vec<Row> {
        // The name comes first, then the address.
        FIELDS[..1].iter().chain(&ADDRESS).chain(&FIELDS[1..]).filter(|f| !f.section.is_empty()).map(|f| self.row(f)).collect()
    }

    /// Of the small window: what is needed to get to a server.
    pub fn quick_rows(&self) -> Vec<Row> {
        let few = ADDRESS.iter().chain(FIELDS.iter().filter(|f| f.id == "key-file"));
        few.map(|f| Row { section: String::new(), changed: false, ..self.row(f) }).collect()
    }

    fn row(&self, f: &Field) -> Row {
        let value = self.get(f.id).to_string();
        let mut row = Row {
            id: f.id.into(),
            page: "connection".into(),
            section: f.section.into(),
            title: f.title.into(),
            help: f.help.into(),
            kind: match &f.kind {
                Kind::Text { hint } => Shape::Text { hint: hint.to_string(), empty: String::new() },
                Kind::File { hint, folder } => Shape::File { hint: hint.to_string(), folder: *folder, keys: false },
                Kind::Key { hint } => Shape::File { hint: hint.to_string(), folder: false, keys: true },
                Kind::Choice(all) => Shape::Choice(all()),
                Kind::Icon => Shape::Icon { usual: "server".into() },
                Kind::Shared => Shape::Choice(Pairs::new()),
            },
            // Only what has a default to go back to; the first section is the connection itself.
            changed: f.section != "Connection" && !value.is_empty(),
            enabled: true,
            value,
        };
        if matches!(f.kind, Kind::Shared)
            && let Some((title, help, shape)) = options::for_one_server(f.id)
        {
            (row.title, row.help, row.kind) = (title, help, shape);
        }
        row
    }

    /// The server that the address names.
    pub fn server(&self) -> Result<Server, Problem> {
        let wrong = |id, text: &str| Problem { id, text: text.into() };
        // An alias can have spaces.
        if self.get("user").is_empty() && self.get("port").is_empty() && crate::sshconfig::hosts().iter().any(|h| h == self.get("host")) {
            return Ok(Server::new(self.get("host")));
        }
        // The whole address can be pasted into the first field.
        let typed = Server::parse(self.get("host")).ok_or_else(|| wrong("host", "Enter a host name, an address, or a Host from ~/.ssh/config."))?;
        let (user, host) = split_user(&typed.host);
        let own = self.get("user").trim();
        let user = if own.is_empty() { user } else { own };
        // Port and folder of a pasted URL are not names.
        if !host_is_plain(host) || host.contains('/') {
            return Err(wrong("host", "This is not a host name."));
        }
        if !user.is_empty() && !host_is_plain(user) {
            return Err(wrong("user", "This is not a user name."));
        }
        let port = match self.get("port").trim() {
            "" => typed.port,
            p => Some(p.parse::<u16>().ok().filter(|p| *p > 0).ok_or_else(|| wrong("port", "The port must be a number from 1 to 65535."))?),
        };
        Ok(Server { host: if user.is_empty() { host.into() } else { format!("{user}@{host}") }, port })
    }

    /// Keep the values for its server. `list`: show it among the connections
    /// from now on. Others stay as they were: listed or not.
    pub fn save(&mut self, list: bool) -> Result<Saved, Problem> {
        // What the menus and tabs changed meanwhile (a pin, a color) stays, unless it was changed here as well.
        if let Some(now) = self.old.as_ref().and_then(|old| settings::peek(|s| s.servers.get(old).cloned())) {
            for f in FIELDS.iter().filter(|f| !matches!(f.id, "host" | "user" | "port")) {
                if self.values.get(f.id) == self.before.get(f.id) {
                    match now.get(f.id) {
                        Some(v) => self.values.insert(f.id.into(), v.clone()),
                        None => self.values.remove(f.id),
                    };
                }
            }
        }
        let server = self.server()?;
        let label = server.label();
        let mut new = Values::new();
        for f in &FIELDS {
            let v = (f.check)(self.get(f.id)).map_err(|text| Problem { id: f.id, text })?;
            if !v.is_empty() {
                new.insert(f.id.into(), v);
            }
        }
        if new.contains_key("jump") && new.contains_key("proxy") {
            return Err(Problem { id: "proxy", text: "ssh can't use a jump host and a proxy together. Leave one of them empty.".into() });
        }
        if let Some(text) = new.get("key-file").and_then(|k| key_problem(k)) {
            return Err(Problem { id: "key-file", text });
        }
        if let Some(k) = new.get_mut("key-file") {
            *k = crate::places::shorten(&crate::places::expand(k));
        }
        let moved = self.old.as_deref().filter(|old| *old != label).map(String::from);
        let alias = crate::sshconfig::hosts().contains(&label);
        if (list || moved.is_some()) && self.old.as_deref() != Some(&label) && (alias || !value(&label, SAVED).is_empty()) {
            return Err(Problem { id: "host", text: format!("“{}” is already a connection to this server.", title(&server)) });
        }
        // An alias stays in ~/.ssh/config: another address makes another connection.
        let from_alias = moved.as_ref().is_some_and(|old| crate::sshconfig::hosts().contains(old));
        if (list || from_alias) && !alias {
            new.insert(SAVED.into(), "true".into());
        }
        let connects = |m: &Values| FIELDS.iter().filter(|f| f.connects).map(|f| m.get(f.id).cloned().unwrap_or_default()).collect::<Vec<_>>();
        let before = settings::peek(|s| s.servers.get(&label).cloned()).unwrap_or_default();
        // Typed anew to connect: what is not in the form stays as it is known.
        if !list && self.old.as_deref() != Some(&label) {
            for (id, v) in &before {
                new.entry(id.clone()).or_insert_with(|| v.clone());
            }
        }
        settings::update(Change::Favorites, |s| {
            if let Some(old) = moved.as_ref().filter(|_| !from_alias) {
                s.servers.remove(old);
                if let Some(v) = s.visits.remove(old) {
                    s.visits.insert(label.clone(), v);
                }
                move_favorites(s, old, &server);
            }
            if new.is_empty() {
                s.servers.remove(&label);
            } else {
                s.servers.insert(label.clone(), new.clone());
            }
        });
        let closed = connects(&before) != connects(&new) && crate::conn::peek(&server).is_some();
        if closed {
            crate::conn::disconnect(&server);
        }
        let local_folder = new.get("local-folder").map(|f| crate::places::expand_home(f)).filter(|p| p.is_dir());
        *self = Draft::load(Some(&label));
        Ok(Saved { server, closed, local_folder })
    }
}

fn split_user(host: &str) -> (&str, &str) {
    host.rsplit_once('@').unwrap_or(("", host))
}

/// The window with the list and the form: it keeps what was typed for one
/// connection while the user looks at another.
#[derive(Debug, Default)]
pub struct Editor {
    /// By label; None is the new connection.
    drafts: BTreeMap<Option<String>, Draft>,
    shown: Option<String>,
}

impl Editor {
    /// Show a connection in the form (None: a new one).
    pub fn show(&mut self, label: Option<&str>) {
        self.shown = label.map(String::from);
        self.drafts.entry(self.shown.clone()).or_insert_with(|| Draft::load(label));
    }

    pub fn draft(&mut self) -> &mut Draft {
        let label = self.shown.clone();
        self.drafts.entry(self.shown.clone()).or_insert_with(|| Draft::load(label.as_deref()))
    }

    /// Pin a connection or take the pin away, also in what is being edited.
    pub fn pin(&mut self, server: &Server, on: bool) {
        self::pin(server, on);
        let label = server.label();
        let stored = [PINNED, SAVED].map(|k| (k, value(&label, k)));
        if let Some(d) = self.drafts.get_mut(&Some(label)) {
            for m in [&mut d.values, &mut d.before] {
                for (k, v) in &stored {
                    if v.is_empty() {
                        m.remove(*k);
                    } else {
                        m.insert((*k).into(), v.clone());
                    }
                }
            }
        }
    }

    /// Existing connections with changes that are not saved.
    pub fn unsaved(&self) -> usize {
        self.drafts.values().filter(|d| d.label().is_some() && d.changed()).count()
    }

    /// See [`Draft::save`]. The form then shows the saved connection.
    pub fn save(&mut self, list: bool) -> Result<Saved, Problem> {
        let done = self.draft().save(list)?;
        if let Some(d) = self.drafts.remove(&self.shown) {
            self.shown = d.label().map(String::from);
            self.drafts.insert(self.shown.clone(), d);
        }
        Ok(done)
    }

    /// A new connection with the values of the one shown.
    pub fn duplicate(&mut self) {
        let copy = self.draft().duplicate();
        self.shown = None;
        self.drafts.insert(None, copy);
    }

    /// Delete the connection shown, and show a new one.
    pub fn remove(&mut self) {
        self.drafts.remove(&self.shown);
        if let Some(label) = self.shown.take() {
            remove(&label);
        }
        self.show(None);
    }
}

/// Favorites on a server follow it to its new address.
fn move_favorites(s: &mut settings::Settings, old: &str, new: &Server) {
    let moved = |l: Location| match l {
        Location::Remote { server, path } if server.label() == old => Location::Remote { server: new.clone(), path },
        l => l,
    };
    for f in &mut s.favorites {
        let Some((loc, right)) = crate::places::decode(f) else { continue };
        let to = crate::places::encode(&moved(loc), right.map(moved).as_ref());
        if to != *f {
            for of in [&mut s.favorite_names, &mut s.favorite_icons] {
                if let Some(v) = of.remove(f) {
                    of.insert(to.clone(), v);
                }
            }
            *f = to;
        }
    }
}

/// Add connections from another program. Those that exist already stay as they are.
pub(crate) fn add_all(found: Vec<Values>) -> (usize, usize) {
    let (mut added, mut there) = (0, 0);
    let aliases = crate::sshconfig::hosts();
    settings::update(Change::Favorites, |s| {
        for values in found {
            let draft = Draft { values, ..Draft::default() };
            let Ok(server) = draft.server() else { continue };
            let label = server.label();
            if aliases.contains(&label) || s.servers.get(&label).is_some_and(|m| m.contains_key(SAVED)) {
                there += 1;
                continue;
            }
            // A value that can't be used here is left out.
            let mut new: Values = FIELDS.iter().filter_map(|f| Some((f.id.to_string(), (f.check)(draft.get(f.id)).ok().filter(|v| !v.is_empty())?))).collect();
            if new.contains_key("jump") {
                new.remove("proxy");
            }
            new.insert(SAVED.into(), "true".into());
            s.servers.insert(label, new);
            added += 1;
        }
    });
    (added, there)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// With its own settings and home folder.
    pub(crate) fn alone<T>(ssh_config: &str, f: impl FnOnce(&std::path::Path) -> T) -> T {
        let _env = settings::TEST_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let dir = shellship_core::private::new_temp_dir("shellship-sites").unwrap();
        std::fs::create_dir(dir.join(".ssh")).unwrap();
        std::fs::write(dir.join(".ssh/config"), ssh_config).unwrap();
        let variable = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
        let home = std::env::var_os(variable);
        // SAFETY: tests that set environment variables hold TEST_ENV.
        unsafe {
            std::env::set_var("SHELLSHIP_SETTINGS", dir.join("settings.ini"));
            std::env::set_var(variable, &dir);
        }
        settings::forget();
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&dir)));
        settings::forget();
        match home {
            Some(h) => unsafe { std::env::set_var(variable, h) },
            None => unsafe { std::env::remove_var(variable) },
        }
        std::fs::remove_dir_all(&dir).unwrap();
        r.unwrap_or_else(|e| std::panic::resume_unwind(e))
    }

    fn draft(values: &[(&str, &str)]) -> Draft {
        let mut d = Draft::load(None);
        for (id, v) in values {
            d.set(id, v);
        }
        d
    }

    fn problem(values: &[(&str, &str)]) -> &'static str {
        draft(values).save(true).unwrap_err().id
    }

    #[test]
    fn addresses() {
        let label = |v: &[(&str, &str)]| draft(v).server().map(|s| s.label()).map_err(|p| p.id);
        assert_eq!(label(&[("host", "box")]).unwrap(), "box");
        assert_eq!(label(&[("host", "sftp://me@box:2222/")]).unwrap(), "me@box:2222");
        assert_eq!(label(&[("host", "me@box:2222"), ("user", "you"), ("port", "23")]).unwrap(), "you@box:23");
        assert_eq!(label(&[("host", "2001:db8::1")]).unwrap(), "2001:db8::1");
        assert_eq!(label(&[("host", "::1"), ("port", "23"), ("user", "a")]).unwrap(), "a@[::1]:23");
        for (values, id) in [
            (&[("user", "x")][..], "host"),
            (&[("host", "-oProxyCommand=x")], "host"),
            (&[("host", "a b")], "host"),
            (&[("host", "box$(x)")], "host"),
            (&[("host", "box/path")], "host"),
            (&[("host", "box"), ("user", "-l")], "user"),
            (&[("host", "box"), ("port", "0")], "port"),
            (&[("host", "box"), ("port", "ssh")], "port"),
        ] {
            assert_eq!(label(values), Err(id), "{values:?}");
        }
    }

    #[test]
    fn saved_listed_moved_and_removed() {
        alone("Host web\nHost db\n", |_| {
            let mut d = draft(&[("host", "box"), ("user", "me"), ("name", "My box"), ("group", "Work"), ("keepalive", "30"), ("colour", "red")]);
            assert!(d.changed());
            d.save(true).unwrap();
            assert!(!d.changed() && d.saved() && d.label() == Some("me@box"));
            draft(&[("host", "alone")]).save(true).unwrap();
            // Connected once, not saved: remembered, not listed.
            draft(&[("host", "guest"), ("protocol", "scp")]).save(false).unwrap();
            settings::forget();
            assert_eq!(value("guest", "protocol"), "scp");
            draft(&[("host", "guest"), ("compression", "yes")]).save(false).unwrap();
            assert_eq!((value("guest", "protocol"), value("guest", "compression")), ("scp".into(), "yes".into()));
            let list = |s: &Site| format!("{}/{}/{}", s.group, s.title, s.label);
            assert_eq!(all().iter().map(list).collect::<Vec<_>>(), ["/alone/alone", "Work/My box/me@box", "~/.ssh/config/web/web", "~/.ssh/config/db/db"]);
            // Options for a host of ~/.ssh/config; it can get a group, and stays where it is.
            let mut web = Draft::load(Some("web"));
            web.set("group", "Work");
            web.set("name", "Web");
            web.save(true).unwrap();
            let web = all().into_iter().find(|s| s.label == "web").unwrap();
            assert!(!web.saved && web.group == "Work" && title(&web.server) == "Web");

            // A new address takes the favorites along.
            let fav = |host: &str| Location::Remote { server: Server::new(host), path: "/srv".into() };
            crate::places::save(None, &fav("me@box").encode(), "Files", "");
            let pair = |s: &str| crate::places::encode(&Location::Local("/a".into()), Some(&fav(s)));
            crate::places::save(None, &pair("me@box"), "Both", "nas");
            visited("me@box");
            d.set("host", "box2");
            d.save(true).unwrap();
            assert!(value("me@box", "name").is_empty());
            assert_eq!((value("me@box2", "name").as_str(), d.label()), ("My box", Some("me@box2")));
            assert_eq!(settings::get().favorites, [fav("me@box2").encode(), pair("me@box2")]);
            assert!(settings::peek(|s| s.visits.keys().eq(["me@box2"]) && s.favorite_names[&pair("me@box2")] == "Both"));
            assert_eq!(settings::get().favorite_names[&fav("me@box2").encode()], "Files");
            assert_eq!(settings::get().favorite_icons[&pair("me@box2")], "nas");
            // Not over another one.
            d.set("host", "alone");
            d.set("user", "");
            assert_eq!(d.save(true).unwrap_err().id, "host");
            assert_eq!(value("alone", "name"), "");
            assert_eq!(problem(&[("host", "web")]), "host");

            remove("me@box2");
            settings::forget();
            assert!(value("me@box2", "name").is_empty() && all().iter().all(|s| s.label != "me@box2"));
        });
    }

    #[test]
    fn groups_in_groups() {
        alone("Host web\n", |_| {
            for (host, group) in [("b", ""), ("c", "Work/Web"), ("d", "Work"), ("a", ""), ("e", "Work / Web"), ("f", "Home")] {
                draft(&[("host", host), ("group", group)]).save(true).unwrap();
            }
            let look = |words: &str| lines(words).iter().map(|l| format!("{}{}{}", " ".repeat(l.depth), l.title, if l.site.is_some() { "" } else if l.open { ":" } else { "+" })).collect::<Vec<_>>();
            assert_eq!(look(""), ["Home:", " f", "Work:", " Web:", "  c", "  e", " d", "a", "b", "~/.ssh/config:", " web"]);
            fold("Work/Web", true);
            fold(SSH_CONFIG, true);
            settings::forget();
            assert_eq!(look(""), ["Home:", " f", "Work:", " Web+", " d", "a", "b", "~/.ssh/config+"]);
            assert_eq!(look("C"), ["Work:", " Web:", "  c", "~/.ssh/config:", " web"], "a search opens them");
            fold("Work/Web", false);
            assert!(look("").contains(&"  c".to_string()));
        });
    }

    #[test]
    fn pins() {
        alone("Host web\n", |_| {
            let mut e = Editor::default();
            e.show(None);
            e.draft().set("host", "box");
            e.save(true).unwrap();
            e.draft().set("note", "typed");
            let is = |label: &str| !value(label, PINNED).is_empty();
            e.pin(&Server::new("box"), true);
            assert!(is("box") && e.unsaved() == 1);
            e.save(true).unwrap();
            assert!(is("box") && value("box", "note") == "typed");
            // One of ~/.ssh/config is no saved connection, so there is nothing to delete.
            e.show(Some("web"));
            e.pin(&Server::new("web"), true);
            assert!(is("web") && !e.draft().saved());
            // Only connected so far, and an alias.
            pin(&Server::new("guest"), true);
            pin(&Server::new("web"), true);
            settings::forget();
            let of = |f: fn(&Site) -> bool| all().into_iter().filter(f).map(|s| s.label).collect::<Vec<_>>();
            assert_eq!(of(|s| s.pinned), ["box", "guest", "web"]);
            assert_eq!(of(|s| s.saved), ["box", "guest"]);
            pin(&Server::new("web"), false);
            assert!(settings::peek(|s| !s.servers.contains_key("web")));
            assert!(Draft::load(Some("box")).duplicate().get(PINNED).is_empty());
        });
    }

    /// The menus and the tabs change a connection while the window has it open, with something typed in it.
    #[test]
    fn a_save_keeps_what_was_changed_elsewhere() {
        alone("", |_| {
            draft(&[("host", "box"), ("colour", "red"), ("note", "old")]).save(true).unwrap();
            let mut open = Draft::load(Some("box"));
            open.set("note", "new");
            pin(&Server::new("box"), true);
            set_sign("box", &Sign { icon: "nas".into(), colour: String::new() });
            open.save(true).unwrap();
            let now = |id: &str| value("box", id);
            assert_eq!((now(PINNED), now("icon"), now("colour"), now("note")), ("true".into(), "nas".into(), String::new(), "new".into()));
            // The other way round, and with another address.
            let mut open = Draft::load(Some("box"));
            open.set("host", "box2");
            pin(&Server::new("box"), false);
            open.save(true).unwrap();
            assert!(value("box2", PINNED).is_empty() && value("box2", "icon") == "nas" && value("box2", "note") == "new");
        });
    }

    #[test]
    fn what_is_in_the_menu() {
        alone("Host web\n", |_| {
            for h in ["a", "b", "c", "d", "e", "f"] {
                draft(&[("host", h)]).save(true).unwrap();
            }
            let now = || top().into_iter().map(|s| s.label).collect::<Vec<_>>().join(" ");
            assert_eq!(now(), "");
            // The last ones, until something is known about how often.
            settings::update(Change::Session, |s| s.recent = ["d", "b", "gone"].map(|h| Location::Remote { server: Server::new(h), path: "/x".into() }.encode()).to_vec());
            assert_eq!(now(), "d b");
            for h in ["a", "web", "web", "c", "c", "c", "gone"] {
                visited(h);
            }
            assert_eq!(now(), "c web a d b");
            pin(&Server::new("f"), true);
            settings::forget();
            assert_eq!(now(), "f c web a d");
            // An old use counts less.
            settings::update(Change::Session, |s| s.visits.get_mut("c").unwrap().1 -= 100 * 24 * 3600);
            assert_eq!(now(), "f web a c d");
            for h in ["a", "b", "c", "d", "e"] {
                pin(&Server::new(h), true);
            }
            assert_eq!(now(), "a b c d e f", "all that are pinned, and no others");
        });
    }

    #[test]
    fn keys_of_connections() {
        alone("Host web\n", |dir| {
            std::fs::create_dir(dir.join("keys")).unwrap();
            std::fs::write(dir.join("keys/k"), "-----BEGIN OPENSSH PRIVATE KEY-----").unwrap();
            // Relative to ShellShip's folder, however it is typed.
            for typed in ["keys/k".to_string(), "~/keys/k".into(), dir.join("keys/k").display().to_string()] {
                draft(&[("host", &format!("box{}", typed.len())), ("key-file", &typed)]).save(true).unwrap();
                let v = value(&format!("box{}", typed.len()), "key-file");
                assert!(v == "keys/k" || cfg!(windows) && v == r"keys\k", "{v}");
            }
            settings::forget();
            let key = dir.join("keys").join("k");
            assert_eq!(with_key(&key).len(), 3);
            let c = shellship_core::native::config::resolve(&crate::conn::target_for(&Server::new("box6"))).unwrap();
            assert_eq!(c.identity_files, [key.clone()]);
            let mut web = Draft::load(Some("web"));
            web.set("key-file", "keys/k");
            web.save(true).unwrap();
            assert_eq!(with_key(&key).len(), 4);
            assert_eq!(ssh_options("web")[0], "IdentitiesOnly=yes");
            crate::offer::set_for_all(&key, false).unwrap();
            keys_moved(&[(key.clone(), dir.join("k2"))]);
            assert_eq!((value("web", "key-file").as_str(), with_key(&key).len()), ("k2", 0));
            assert!(crate::offer::for_all(&key) && !crate::offer::for_all(&dir.join("k2")));
            crate::offer::forget(&dir.join("k2"));
            assert!(settings::peek(|s| !s.servers.contains_key("web")));
        });
    }

    #[test]
    fn copy_of_a_connection() {
        alone("", |_| {
            let mut d = draft(&[("host", "box"), ("name", "One"), ("keepalive", "30")]);
            d.save(true).unwrap();
            let mut c = d.duplicate();
            assert!(c.label().is_none() && !c.saved() && c.changed() && c.get("name") == "One (copy)");
            assert_eq!(c.save(true).unwrap_err().id, "host", "the same server");
            c.set("host", "other");
            c.save(true).unwrap();
            assert_eq!((value("box", "name"), value("other", "keepalive")), ("One".into(), "30".into()));
        });
    }

    #[test]
    fn the_editor_keeps_drafts() {
        alone("", |_| {
            let mut e = Editor::default();
            e.show(None);
            e.draft().set("host", "box");
            e.save(true).unwrap();
            assert_eq!(e.draft().label(), Some("box"));
            e.draft().set("note", "typed");
            e.show(None);
            assert!(e.draft().get("host").is_empty(), "a new one again");
            assert_eq!(e.draft().title(), "New Connection");
            assert_eq!(e.unsaved(), 1);
            e.show(Some("box"));
            assert_eq!((e.draft().get("note").to_string(), e.draft().title()), ("typed".into(), "box".into()));
            e.duplicate();
            let d = e.draft();
            assert_eq!((d.label(), d.get("note")), (None, "typed"));
            e.show(Some("box"));
            e.remove();
            assert!(e.unsaved() == 0 && all().is_empty() && e.draft().label().is_none());
        });
    }

    #[test]
    fn what_ssh_is_told() {
        alone("", |dir| {
            let key = if cfg!(windows) { "my key 100%" } else { "my \"key\" 100%" };
            std::fs::write(dir.join(key), "-----BEGIN OPENSSH PRIVATE KEY-----").unwrap();
            let mut d = draft(&[("host", "box"), ("key-file", &format!("~/{key}")), ("jump", "a@gate:22, second"), ("compression", "yes"), ("address-family", "inet")]);
            d.save(true).unwrap();
            let t = crate::conn::target_for(&Server::new("box"));
            assert_eq!(t.options[0], "IdentitiesOnly=yes");
            assert_eq!(t.options[2..], ["ProxyJump=a@gate:22,second", "AddressFamily=inet", "Compression=yes"]);
            let c = shellship_core::native::config::resolve(&t).unwrap();
            assert_eq!(c.identity_files, [dir.join(key)]);
            assert!(c.compression && c.ipv6 == Some(false));
            assert_eq!(c.proxy, shellship_core::native::config::Proxy::Jump(vec!["a@gate:22".into(), "second".into()]));

            d.set("proxy", "http://p:3128");
            assert_eq!(d.save(true).unwrap_err().id, "proxy");
            d.set("jump", "");
            d.save(true).unwrap();
            let c = shellship_core::native::config::resolve(&crate::conn::target_for(&Server::new("box"))).unwrap();
            let shellship_core::native::config::Proxy::Command(c) = c.proxy else { panic!("{:?}", c.proxy) };
            let q = if cfg!(windows) { '"' } else { '\'' };
            assert!(c.ends_with(&format!(" --proxy-connect http://p:3128 {q}box{q} 22")), "{c}");
        });
    }

    #[test]
    fn wrong_values() {
        alone("", |dir| {
            std::fs::write(dir.join("k.ppk"), "PuTTY-User-Key-File-3: ssh-ed25519").unwrap();
            for (id, bad) in [
                ("jump", "-oProxyCommand=x"), ("jump", "a b"), ("jump", "ok,$(x)"), ("proxy", "ftp://x"), ("proxy", "h;x"), ("remote-folder", "www"),
                ("local-folder", "www"), ("key-file", "key-that-is-not-there"), ("key-file", "~/nothing"), ("key-file", "~/k.ppk"), ("key-file", "~/${X}"),
                ("keepalive", "7"), ("compression", "maybe"), ("ssh-engine", "fast"), ("encoding", "x"), ("colour", "pink"), ("icon", "trash"), ("sftp-server", "a\nb"), ("name", "a\u{1b}b"),
            ] {
                assert_eq!(problem(&[("host", "box"), (id, bad)]), id, "{id}={bad}");
                assert!(bad.starts_with("~/") || bad.starts_with("key-") || !is_value(id, bad), "{id}={bad} from the file");
            }
            assert!(!is_value("editor", "vi") && !is_value("saved", "x") && is_value("saved", "true"));
        });
    }

    #[test]
    fn start_folders() {
        alone("", |_| {
            let s = Server::new("box");
            assert_eq!(start_folder(&s, "/home/me"), "/home/me");
            for (v, want) in [("/srv/www/", "/srv/www"), ("~", "/home/me"), ("~/a b", "/home/me/a b"), ("/", "/")] {
                draft(&[("host", "box"), ("remote-folder", v)]).save(false).unwrap();
                assert_eq!(start_folder(&s, "/home/me"), want);
            }
        });
    }

    #[test]
    fn rows_of_the_form() {
        alone("", |_| {
            let mut d = draft(&[("host", "box"), ("tar-folders", "true")]);
            let rows = d.rows();
            assert_eq!(rows.iter().take(4).map(|r| r.id.as_str()).collect::<Vec<_>>(), ["name", "host", "port", "user"]);
            assert_eq!(rows.iter().filter(|r| r.changed).map(|r| r.id.as_str()).collect::<Vec<_>>(), ["tar-folders"]);
            for (i, r) in rows.iter().enumerate() {
                assert!(!r.title.is_empty() && !r.help.ends_with('.') && r.id != SAVED && r.id != PINNED, "{r:?}");
                assert!(!rows[..i].iter().any(|o| o.id == r.id));
                // Each section in one piece.
                assert!(i == 0 || rows[i - 1].section == r.section || !rows[..i].iter().any(|o| o.section == r.section));
                if let Shape::Choice(all) = &r.kind {
                    assert_eq!(all[0].0, "", "{}: the default comes first", r.id);
                }
            }
            assert_eq!(d.quick_rows().iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["host", "port", "user", "key-file"]);
            d.save(true).unwrap();
            assert_eq!(Draft::load(Some("box")).get("tar-folders"), "true");
        });
    }
}
