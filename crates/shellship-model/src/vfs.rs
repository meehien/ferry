//! Locations (local or on a server) and directory listings for the panes.

use std::path::{Path, PathBuf};

use shellship_core::os;
use shellship_core::rules::{can_be_here, safe_name};

/// An SSH destination: an alias from ~/.ssh/config, `host` or `user@host`.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Server {
    pub host: String,
    pub port: Option<u16>,
}

impl Server {
    pub fn new(host: &str) -> Server {
        Server { host: host.to_string(), port: None }
    }

    /// "alias", "user@host", "user@host:2222", "::1" or "user@[::1]:2222".
    pub fn parse(s: &str) -> Option<Server> {
        let s = s.trim().trim_start_matches("sftp://").trim_start_matches("ssh://").trim_end_matches('/');
        if s.is_empty() || s.contains(char::is_whitespace) {
            return None;
        }
        if let Some((before, rest)) = s.split_once('[') {
            let (address, port) = rest.split_once(']')?;
            address.parse::<std::net::Ipv6Addr>().ok()?;
            let port = if port.is_empty() { None } else { Some(port.strip_prefix(':')?.parse().ok()?) };
            return Some(Server { host: format!("{before}{address}"), port });
        }
        match s.rsplit_once(':') {
            Some((h, p)) if !h.is_empty() && !h.contains(':') => Some(Server { host: h.into(), port: Some(p.parse().ok()?) }),
            Some(_) => {
                let address = s.rsplit_once('@').map_or(s, |(_, h)| h);
                address.parse::<std::net::Ipv6Addr>().ok().map(|_| Server::new(s))
            }
            None => Some(Server { host: s.into(), port: None }),
        }
    }

    pub fn label(&self) -> String {
        match self.port {
            Some(p) if self.host.contains(':') => match self.host.rsplit_once('@') {
                Some((user, address)) => format!("{user}@[{address}]:{p}"),
                None => format!("[{}]:{p}", self.host),
            },
            Some(p) => format!("{}:{p}", self.host),
            None => self.host.clone(),
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Location {
    Local(PathBuf),
    Remote { server: Server, path: String },
}

impl Location {
    pub fn home() -> Location {
        Location::Local(os::home())
    }

    pub fn server(&self) -> Option<&Server> {
        match self {
            Location::Remote { server, .. } => Some(server),
            Location::Local(_) => None,
        }
    }

    pub fn path_string(&self) -> String {
        match self {
            Location::Local(p) => p.to_string_lossy().into_owned(),
            Location::Remote { path, .. } => path.clone(),
        }
    }

    pub fn parent(&self) -> Option<Location> {
        match self {
            Location::Local(p) => p.parent().map(|p| Location::Local(p.to_path_buf())),
            Location::Remote { server, path } => remote_parent(path).map(|p| Location::Remote { server: server.clone(), path: p }),
        }
    }

    /// Another path on the same computer.
    pub fn at(&self, path: &str) -> Location {
        match self {
            Location::Local(_) => Location::Local(path.into()),
            Location::Remote { server, .. } => Location::Remote { server: server.clone(), path: path.into() },
        }
    }

    /// What has this name in the folder, or this path of names with “/”.
    pub fn join(&self, name: &str) -> Location {
        match self {
            Location::Local(p) if cfg!(windows) => {
                // None of them may lead elsewhere.
                let part = |n: &str| if can_be_here(n) { n.to_string() } else { safe_name(n) };
                Location::Local(name.split('/').filter(|n| !n.is_empty()).fold(p.clone(), |p, n| p.join(part(n))))
            }
            Location::Local(p) => Location::Local(p.join(name)),
            Location::Remote { server, path } => Location::Remote { server: server.clone(), path: remote_join(path, name) },
        }
    }

    /// Where a path leads that is written from this folder on.
    pub fn within(&self, path: &str) -> Location {
        match self {
            Location::Local(p) => Location::Local(p.join(path)),
            Location::Remote { .. } => self.join(path),
        }
    }

    fn is_end(&self, c: char) -> bool {
        c == '/' || cfg!(windows) && self.server().is_none() && c == '\\'
    }

    /// Is this the whole path of something on the same computer?
    pub fn is_full(&self, path: &str) -> bool {
        path.starts_with('/') || self.server().is_none() && Path::new(path).is_absolute()
    }

    /// "~" with something behind it.
    pub fn is_in_home(&self, path: &str) -> bool {
        path.strip_prefix('~').is_some_and(|r| r.starts_with(|c| self.is_end(c)))
    }

    /// A path without the separator at its end, which only a top folder has.
    pub fn without_end<'a>(&self, path: &'a str) -> &'a str {
        let short = path.trim_end_matches(|c| self.is_end(c));
        if short.is_empty() || cfg!(windows) && short.ends_with(':') { path } else { short }
    }

    /// The last name in a path.
    pub fn last_part<'a>(&self, path: &'a str) -> &'a str {
        path.trim_end_matches(|c| self.is_end(c)).rsplit(|c| self.is_end(c)).next().unwrap_or_default()
    }

    /// The folder's own name, for tab titles (the server's name while a
    /// server tab has not reached its login folder yet).
    pub fn name(&self) -> String {
        if let Location::Remote { server, path } = self
            && path.is_empty() {
                return crate::sites::title(server);
            }
        let p = self.path_string();
        match self.last_part(&p) {
            "" => "/".into(),
            n => n.to_string(),
        }
    }

    /// "server:/path" or "/path".
    pub fn display(&self) -> String {
        match self {
            Location::Local(p) => p.display().to_string(),
            Location::Remote { server, path } => format!("{}:{path}", server.label()),
        }
    }

    /// file:// or sftp://, which [`Location::from_uri`] reads.
    pub fn uri(&self) -> String {
        match self {
            Location::Local(p) if cfg!(windows) => {
                let p = p.to_string_lossy().replace('\\', "/");
                // `//server/folder` has its host already.
                let start = if p.starts_with("//") { "file:" } else { "file:///" };
                format!("{start}{}", percent_encode(p.as_bytes()))
            }
            Location::Local(p) => format!("file://{}", percent_encode(p.as_os_str().as_encoded_bytes())),
            Location::Remote { server, path } => format!("sftp://{}{}", percent_encode(server.label().as_bytes()), percent_encode(path.as_bytes())),
        }
    }

    /// Path components from the root down, each with its location.
    pub fn crumbs(&self) -> Vec<(String, Location)> {
        let mut out = Vec::new();
        let mut cur = Some(self.clone());
        while let Some(l) = cur {
            cur = l.parent();
            out.push((l.name(), l));
        }
        out.reverse();
        out
    }

    /// A location from a command-line argument or URI: a local path,
    /// file://, or sftp:// ssh:// shellship:// [user@]host[:port][/path]
    /// (no path: the login folder).
    pub fn from_uri(s: &str) -> Option<Location> {
        if s.starts_with('/') || Path::new(s).is_absolute() {
            return Some(Location::Local(s.into()));
        }
        if let Some(rest) = s.strip_prefix("file://") {
            // As GLib's g_filename_from_uri: the host is ignored, a fragment is invalid.
            if rest.contains('#') {
                return None;
            }
            let (host, path) = rest.split_at(rest.find('/')?);
            return percent_decode(path).filter(|b| !b.contains(&0)).map(|b| Location::Local(local_path(host, b)));
        }
        let rest = ["sftp://", "ssh://", "shellship://"].iter().find_map(|p| s.strip_prefix(p))?;
        let (authority, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, ""),
        };
        let unescape = |x: &str| percent_decode(x).and_then(|b| String::from_utf8(b).ok()).unwrap_or_else(|| x.to_string());
        let server = Server::parse(&unescape(authority))?;
        let path = if path.is_empty() || path == "/~" || path == "/~/" { String::new() } else { unescape(path) };
        Some(Location::Remote { server, path })
    }

    /// A one-line form for the settings file.
    pub fn encode(&self) -> String {
        match self {
            Location::Local(p) => format!("local|{}", p.display()),
            Location::Remote { server, path } => format!("sftp|{}|{}|{path}", server.host, server.port.map(|p| p.to_string()).unwrap_or_default()),
        }
    }

    pub fn decode(s: &str) -> Option<Location> {
        let (kind, rest) = s.split_once('|')?;
        match kind {
            "local" => Some(Location::Local(PathBuf::from(rest))),
            "sftp" => {
                let mut parts = rest.splitn(3, '|');
                let host = parts.next()?.to_string();
                let port = parts.next()?;
                let path = parts.next()?.to_string();
                Some(Location::Remote { server: Server { host, port: if port.is_empty() { None } else { Some(port.parse().ok()?) } }, path })
            }
            _ => None,
        }
    }
}

/// The path in a file:// address.
#[cfg(unix)]
fn local_path(_host: &str, path: Vec<u8>) -> PathBuf {
    use std::os::unix::ffi::OsStringExt;
    std::ffi::OsString::from_vec(path).into()
}

/// The path in a file:// address: `/C:/folder`, or that of another computer.
#[cfg(windows)]
fn local_path(host: &str, path: Vec<u8>) -> PathBuf {
    let path = String::from_utf8_lossy(&path).replace('/', "\\");
    match path.strip_prefix('\\').filter(|p| p.as_bytes().get(1) == Some(&b':')) {
        Some(p) => p.into(),
        None if host.is_empty() || host.eq_ignore_ascii_case("localhost") => path.into(),
        None => format!(r"\\{host}{path}").into(),
    }
}

fn percent_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        if b.is_ascii_alphanumeric() || b"-._~/@:".contains(&b) { out.push(b as char) } else { out.push_str(&format!("%{b:02X}")) }
    }
    out
}

/// Decode %XX escapes; None for a malformed escape.
fn percent_decode(s: &str) -> Option<Vec<u8>> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    Some(out)
}

fn remote_parent(path: &str) -> Option<String> {
    let t = path.trim_end_matches('/');
    if t.is_empty() {
        return None;
    }
    match t.rsplit_once('/') {
        Some(("", _)) => Some("/".into()),
        Some((p, _)) => Some(p.into()),
        None => None,
    }
}

fn remote_join(path: &str, name: &str) -> String {
    if path.ends_with('/') { format!("{path}{name}") } else { format!("{path}/{name}") }
}

#[derive(Clone, Debug, Default)]
pub struct FileEntry {
    pub name: String,
    pub is_dir: bool,
    pub is_link: bool,
    pub size: u64,
    /// A folder whose `size` is that of everything in it.
    pub counted: bool,
    /// Seconds since the epoch.
    pub mtime: Option<i64>,
    pub mode: Option<u32>,
    pub owner: Option<String>,
    pub group: Option<String>,
    /// Creation time (local files on file systems that record it).
    pub created: Option<i64>,
    /// Last access.
    pub accessed: Option<i64>,
    /// The system hides it, whatever its name is.
    pub hidden: bool,
    /// Colour and other tags (local files only).
    pub tags: Vec<String>,
    /// How it differs from the other pane, while differences are marked.
    pub mark: Option<crate::marks::Mark>,
}

impl FileEntry {
    /// The name in a list, with the sign of its mark.
    pub fn title(&self) -> String {
        self.mark.map_or_else(|| self.name.clone(), |m| format!("{}  {}", self.name, m.sign()))
    }
    /// For the column with the sizes.
    pub fn size_text(&self) -> String {
        if self.is_dir && !self.counted { "—".into() } else { crate::fmt::human_size(self.size) }
    }
    /// The ".." row at the top of file lists (Settings: parent_row): the
    /// enclosing folder. No real entry has this name.
    pub fn parent_row() -> FileEntry {
        FileEntry { name: "..".into(), is_dir: true, ..Default::default() }
    }
    pub fn is_parent_row(&self) -> bool {
        self.name == ".."
    }
    /// The row on top of a group (views.rs).
    pub fn is_header(&self) -> bool {
        self.name.starts_with('/')
    }
    /// A file or folder, not a row that the list adds.
    pub fn is_item(&self) -> bool {
        !self.is_parent_row() && !self.is_header()
    }
    pub fn is_hidden(&self) -> bool {
        self.hidden || self.name.starts_with('.')
    }
    pub fn executable(&self) -> bool {
        self.mode.is_some_and(|m| m & 0o111 != 0)
    }
    /// "drwxr-xr-x".
    pub fn perms(&self) -> String {
        let Some(m) = self.mode else { return String::new() };
        let kind = if self.is_link { 'l' } else if self.is_dir { 'd' } else { '-' };
        format!("{kind}{}", shellship_core::attributes::mode_text(m))
    }
}

/// List a folder. Remote listings use the server's shared connection.
pub async fn list(loc: &Location) -> Result<Vec<FileEntry>, String> {
    match loc {
        Location::Local(p) => {
            let p = p.clone();
            crate::rt::blocking(move || list_local(&p)).await
        }
        Location::Remote { server, path } => {
            let conn = crate::conn::get(server).await?;
            let path = path.clone();
            let of = |conn: std::sync::Arc<crate::conn::Conn>| {
                let path = path.clone();
                crate::rt::run(async move { list_remote(&conn.session, &path).await })
            };
            let result = of(conn).await;
            // The connection may have been dead for a while: that is seen only now.
            if result.is_err() && crate::conn::check(server) {
                return of(crate::conn::get(server).await?).await;
            }
            result
        }
    }
}

/// Bytes that this user can still store in the folder, if that is known.
pub async fn free_space(loc: &Location) -> Option<u64> {
    match loc {
        Location::Local(p) => {
            let p = p.clone();
            crate::rt::blocking(move || os::free_space(&p)).await
        }
        Location::Remote { path, .. } if path.is_empty() => None,
        Location::Remote { server, path } => {
            let conn = crate::conn::get(server).await.ok()?;
            let path = path.clone();
            crate::rt::run(async move { conn.session.free_space(&path).await }).await.ok()?
        }
    }
}

fn list_local(dir: &Path) -> Result<Vec<FileEntry>, String> {
    let rd = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(lmeta) = entry.path().symlink_metadata() else { continue };
        let is_link = lmeta.file_type().is_symlink();
        let hidden = os::is_hidden(&lmeta);
        // Links show their target's kind and size; broken links stay links.
        let meta = if is_link { std::fs::metadata(entry.path()).unwrap_or(lmeta) } else { lmeta };
        out.push(FileEntry {
            name,
            is_dir: meta.is_dir(),
            is_link,
            size: if meta.is_dir() { 0 } else { meta.len() },
            counted: false,
            mark: None,
            mtime: meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64),
            #[cfg(unix)]
            mode: Some(os::MetadataExt::mode(&meta) & 0o7777),
            #[cfg(unix)]
            owner: Some(local_names::user(os::MetadataExt::uid(&meta))),
            #[cfg(unix)]
            group: Some(local_names::group(os::MetadataExt::gid(&meta))),
            #[cfg(windows)]
            mode: None,
            #[cfg(windows)]
            owner: None,
            #[cfg(windows)]
            group: None,
            hidden,
            created: meta.created().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64),
            accessed: meta.accessed().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64),
            tags: crate::tags::read(&entry.path()),
        });
    }
    Ok(out)
}

async fn list_remote(session: &shellship_core::sftp::Session, path: &str) -> Result<Vec<FileEntry>, String> {
    let entries = session.read_dir(path).await.map_err(|e| format!("{e:#}"))?;
    let mut out: Vec<FileEntry> = Vec::with_capacity(entries.len());
    let mut links = Vec::new();
    for e in entries {
        let a = &e.attrs;
        if a.is_symlink() {
            links.push((out.len(), remote_join(path, &e.name)));
        }
        out.push(FileEntry {
            // "drwxr-xr-x 2 user group 4096 …": names, else the numeric ids.
            owner: e.long_name.split_whitespace().nth(2).map(String::from).or(a.uid.map(|u| u.to_string())),
            group: e.long_name.split_whitespace().nth(3).map(String::from).or(a.gid.map(|g| g.to_string())),
            created: None,
            accessed: a.atime.map(i64::from),
            tags: Vec::new(),
            hidden: false,
            name: e.name,
            is_dir: a.is_dir(),
            is_link: a.is_symlink(),
            size: if a.is_dir() { 0 } else { a.size.unwrap_or(0) },
            counted: false,
            mark: None,
            mtime: a.mtime.map(i64::from),
            mode: a.permissions.map(|p| p & 0o7777),
        });
    }
    // What the links lead to, all asked at once.
    let (at, paths): (Vec<usize>, Vec<String>) = links.into_iter().unzip();
    let targets = if paths.is_empty() { Vec::new() } else { session.stat_many(&paths).await.map_err(|e| format!("{e:#}"))? };
    for (i, t) in at.into_iter().zip(targets) {
        if let Some(t) = t {
            out[i].is_dir = t.is_dir();
            if !t.is_dir() {
                out[i].size = t.size.unwrap_or(0);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_paths() {
        let l = Location::Remote { server: Server::new("h"), path: "/var/www/app".into() };
        assert_eq!(l.name(), "app");
        assert_eq!(l.parent().unwrap().path_string(), "/var/www");
        assert_eq!(l.join("x").path_string(), "/var/www/app/x");
        let root = Location::Remote { server: Server::new("h"), path: "/".into() };
        assert!(root.parent().is_none());
        assert_eq!(root.name(), "/");
        assert_eq!(root.join("etc").path_string(), "/etc");
        let crumbs: Vec<String> = l.crumbs().into_iter().map(|(n, _)| n).collect();
        assert_eq!(crumbs, ["/", "var", "www", "app"]);
        assert_eq!(Location::Remote { server: Server::new("h"), path: "/a".into() }.parent().unwrap().path_string(), "/");
    }

    #[test]
    fn encode_decode() {
        for l in [
            Location::Local("/home/u/a|b".into()),
            Location::Remote { server: Server { host: "u@h".into(), port: Some(2222) }, path: "/x|y".into() },
            Location::Remote { server: Server::new("alias"), path: "/".into() },
        ] {
            assert_eq!(Location::decode(&l.encode()), Some(l));
        }
    }

    #[test]
    fn uris() {
        assert_eq!(Location::from_uri("/tmp"), Some(Location::Local("/tmp".into())));
        assert_eq!(Location::from_uri("sftp://deploy@web:2222/var/www%20x"), Some(Location::Remote { server: Server { host: "deploy@web".into(), port: Some(2222) }, path: "/var/www x".into() }));
        assert_eq!(Location::from_uri("shellship://prod"), Some(Location::Remote { server: Server::new("prod"), path: String::new() }));
        assert_eq!(Location::from_uri("http://x"), None);
        assert_eq!(Location::from_uri("file:///home/u/My%20Docs"), Some(Location::Local("/home/u/My Docs".into())));
        assert_eq!(Location::from_uri("file://localhost/tmp"), Some(Location::Local("/tmp".into())));
        let other = if cfg!(windows) { "//other/tmp" } else { "/tmp" };
        assert_eq!(Location::from_uri("file://other/tmp"), Some(Location::Local(other.into())));
        assert_eq!(Location::from_uri("file:///bad%2"), None);
    }

    #[cfg(windows)]
    #[test]
    fn paths_of_windows() {
        let l = Location::Local(r"C:\Users\me".into());
        assert_eq!(l.crumbs().into_iter().map(|c| c.0).collect::<Vec<_>>(), ["C:", "Users", "me"]);
        assert_eq!(l.join("a/b:c/../x").path_string(), r"C:\Users\me\a\b%3Ac\.%2E\x");
        for (path, uri) in [(r"C:\a b", "file:///C:/a%20b"), (r"\\nas\films\x", "file://nas/films/x"), (r"D:\", "file:///D:/")] {
            let l = Location::Local(path.into());
            assert_eq!((l.uri().as_str(), Location::from_uri(uri).as_ref(), Location::from_uri(path).as_ref()), (uri, Some(&l), Some(&l)));
        }
        assert_eq!((l.without_end(r"C:\"), l.without_end(r"C:\a\"), l.last_part(r"a\b\"), l.last_part("..")), (r"C:\", r"C:\a", "b", ".."));
        assert!(l.is_full("D:/x") && l.is_full(r"\\nas\x") && !l.is_full("x/y") && l.is_in_home(r"~\x"));
    }

    #[test]
    fn servers_and_perms() {
        assert_eq!(Server::parse("deploy@host:2222"), Some(Server { host: "deploy@host".into(), port: Some(2222) }));
        assert_eq!(Server::parse(" sftp://prod-web/ "), Some(Server::new("prod-web")));
        assert_eq!(Server::parse("a b"), None);
        assert_eq!(Server::parse("h:x"), None);
        let e = FileEntry { is_dir: true, mode: Some(0o755), ..Default::default() };
        assert_eq!(e.perms(), "drwxr-xr-x");
    }
}

/// Local user and group names from /etc/passwd and /etc/group, read once, or
/// from macOS, which has its users elsewhere. Other ids (LDAP, containers)
/// show as numbers.
#[cfg(unix)]
mod local_names {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};

    /// "name:x:id:…" lines → id → name.
    pub fn parse(text: &str) -> HashMap<u32, String> {
        text.lines()
            .filter_map(|l| {
                let mut f = l.split(':');
                let name = f.next()?;
                let id = f.nth(1)?.parse().ok()?;
                (!name.is_empty() && !name.starts_with('#')).then(|| (id, name.to_string()))
            })
            .collect()
    }

    type Known = Mutex<HashMap<u32, String>>;

    fn name(known: &'static OnceLock<Known>, file: &str, id: u32) -> String {
        let known = known.get_or_init(|| Mutex::new(parse(&std::fs::read_to_string(file).unwrap_or_default())));
        let mut known = known.lock().unwrap();
        known.entry(id).or_insert_with(|| {
            #[cfg(target_os = "macos")]
            if let Some(n) = shellship_core::os::account(id, file.ends_with("group")) {
                return n;
            }
            id.to_string()
        }).clone()
    }

    pub fn user(uid: u32) -> String {
        static USERS: OnceLock<Known> = OnceLock::new();
        name(&USERS, "/etc/passwd", uid)
    }

    pub fn group(gid: u32) -> String {
        static GROUPS: OnceLock<Known> = OnceLock::new();
        name(&GROUPS, "/etc/group", gid)
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn passwd_and_group() {
            let t = super::parse("root:x:0:0:root:/root:/bin/bash\n# comment\nmeh:x:1000:1000::/home/meh:/bin/zsh\nwheel:x:998:meh\nbroken\n");
            assert_eq!(t.get(&0).map(String::as_str), Some("root"));
            assert_eq!(t.get(&1000).map(String::as_str), Some("meh"));
            assert_eq!(t.get(&998).map(String::as_str), Some("wheel"));
            assert_eq!(t.len(), 3);
        }
    }
}
