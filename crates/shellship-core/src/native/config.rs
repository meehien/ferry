//! OpenSSH's client configuration: `~/.ssh/config` and `/etc/ssh/ssh_config`
//! as ssh_config(5) describes them, for the settings ShellShip uses.
//!
//! As in ssh, the first value found for a setting wins, except for
//! `IdentityFile` and `CertificateFile`, which add up.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};

use crate::ssh::Target;

const MAX_INCLUDES: u32 = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Strict {
    Ask,
    AcceptNew,
    Yes,
    No,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Proxy {
    None,
    /// Hosts to go through, the first one first.
    Jump(Vec<String>),
    Command(String),
}

/// Everything needed to reach and log in to a server.
#[derive(Clone, Debug)]
pub struct HostConfig {
    /// What was asked for (an alias or a host name), without the user.
    pub alias: String,
    pub hostname: String,
    pub user: String,
    pub port: u16,
    pub proxy: Proxy,
    /// `AddressFamily`: Some(true) for IPv6 only, Some(false) for IPv4 only.
    pub ipv6: Option<bool>,
    pub connect_timeout: Option<Duration>,
    pub alive_interval: Duration,
    pub alive_max: usize,
    pub batch: bool,

    pub identity_files: Vec<PathBuf>,
    /// The files come from the configuration, not from the defaults.
    pub identities_given: bool,
    pub certificate_files: Vec<PathBuf>,
    pub identities_only: bool,
    /// The ssh-agent's socket.
    pub agent: Option<PathBuf>,
    /// Methods in the order to try them.
    pub methods: Vec<String>,
    pub password_prompts: u32,

    pub host_key_alias: Option<String>,
    pub known_hosts: Vec<PathBuf>,
    pub global_known_hosts: Vec<PathBuf>,
    pub strict: Strict,
    pub hash_known_hosts: bool,

    /// Lists as written, with a leading `+`, `-` or `^` or none.
    pub ciphers: Option<String>,
    pub macs: Option<String>,
    pub kex: Option<String>,
    pub host_key_algorithms: Option<String>,
    pub compression: bool,
}

impl HostConfig {
    /// The server in the log.
    pub fn label(&self) -> String {
        format!("{}:{}", self.hostname, self.port)
    }
}

/// Read the configuration for `target`. It may run commands (`Match exec`).
pub fn resolve(target: &Target) -> Result<HostConfig> {
    let home = home();
    let files = [(home.join(".ssh/config"), true), (PathBuf::from("/etc/ssh/ssh_config"), false)];
    resolve_with(target, &home, &files)
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

fn resolve_with(target: &Target, home: &Path, files: &[(PathBuf, bool)]) -> Result<HostConfig> {
    let (host_user, alias) = match target.host.rsplit_once('@') {
        Some((u, h)) => (Some(u.to_string()), h.to_string()),
        None => (None, target.host.clone()),
    };
    if alias.is_empty() || alias.starts_with('-') || alias.contains(|c: char| c.is_control() || c.is_whitespace()) {
        bail!("ssh: “{alias}” is not a host name");
    }
    let mut p = Parser { alias: alias.clone(), home: home.to_path_buf(), values: HashMap::new(), files: Vec::new(), certificates: Vec::new(), env: target.env.clone(), last_pass: false, again: false };
    for option in &target.options {
        let (key, rest) = split_keyword(option);
        p.set(&key.to_ascii_lowercase(), rest);
    }
    if let Some(port) = target.port {
        p.set("port", &port.to_string());
    }
    if let Some(user) = target.user.clone().or(host_user) {
        p.set_one("user", user);
    }
    for pass in 0..2 {
        p.last_pass = pass == 1;
        for (file, own) in files {
            p.read(file, *own, true, 0)?;
        }
        if !p.again {
            break;
        }
    }
    p.finish()
}

struct Parser {
    alias: String,
    home: PathBuf,
    values: HashMap<String, String>,
    files: Vec<String>,
    certificates: Vec<String>,
    /// The target's own environment.
    env: Vec<(String, String)>,
    /// The second pass, asked for by `Match final`.
    last_pass: bool,
    again: bool,
}

impl Parser {
    fn set_one(&mut self, key: &str, value: String) {
        self.values.entry(key.to_string()).or_insert(value);
    }

    fn set(&mut self, key: &str, rest: &str) {
        let first = || words(rest).into_iter().next().unwrap_or_default();
        match key {
            "identityfile" | "certificatefile" => {
                let list = if key == "identityfile" { &mut self.files } else { &mut self.certificates };
                let v = first();
                if !v.is_empty() && !list.contains(&v) {
                    list.push(v);
                }
            }
            // The rest of the line is a command.
            "proxycommand" => {
                if !self.values.contains_key("proxyjump") {
                    self.set_one(key, rest.trim().to_string());
                }
            }
            "proxyjump" => {
                if !self.values.contains_key("proxycommand") {
                    self.set_one(key, first());
                }
            }
            // Several files on one line.
            "userknownhostsfile" | "globalknownhostsfile" => self.set_one(key, words(rest).join("\n")),
            _ => self.set_one(key, first()),
        }
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }

    fn user(&self) -> String {
        self.get("user").map(String::from).unwrap_or_else(local_user)
    }

    fn port(&self) -> Result<u16> {
        match self.get("port") {
            None => Ok(22),
            Some(p) => p.parse().ok().filter(|p| *p != 0).with_context(|| format!("ssh: “{p}” is not a port")),
        }
    }

    fn hostname(&self) -> String {
        match self.get("hostname") {
            Some(h) => h.replace("%%", "\0").replace("%h", &self.alias).replace('\0', "%"),
            None => self.alias.clone(),
        }
    }

    fn read(&mut self, file: &Path, own: bool, active: bool, depth: u32) -> Result<()> {
        if depth > MAX_INCLUDES {
            bail!("ssh: too many levels of Include in {}", file.display());
        }
        let text = match std::fs::read(file) {
            Ok(t) => String::from_utf8_lossy(&t).into_owned(),
            Err(e) if depth == 0 && e.kind() != std::io::ErrorKind::NotFound => bail!("ssh: can't read {}: {e}", file.display()),
            Err(_) => return Ok(()),
        };
        if own {
            check_owner(file)?;
        }
        let outer = active;
        let mut active = active;
        for (i, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (key, rest) = split_keyword(line);
            match key.to_ascii_lowercase().as_str() {
                "host" => active = outer && matches_host(&words(rest), &self.alias),
                "match" => {
                    active = self.matches(&words(rest), outer)
                        .with_context(|| format!("ssh: {} line {}", file.display(), i + 1))?;
                }
                "include" if active => {
                    let base = if own { self.home.join(".ssh") } else { PathBuf::from("/etc/ssh") };
                    for pattern in words(rest) {
                        for path in glob_files(&self.path(&pattern, &base)) {
                            self.read(&path, own, true, depth + 1)?;
                        }
                    }
                }
                key if active => self.set(key, rest),
                _ => {}
            }
        }
        Ok(())
    }

    /// `~` and relative paths of an Include.
    fn path(&self, p: &str, base: &Path) -> PathBuf {
        match p.strip_prefix("~/") {
            Some(rest) => self.home.join(rest),
            None => base.join(p),
        }
    }

    fn matches(&mut self, args: &[String], reachable: bool) -> Result<bool> {
        let mut result = reachable;
        let mut args = args.iter();
        while let Some(word) = args.next() {
            let (negated, word) = match word.strip_prefix('!') {
                Some(w) => (true, w),
                None => (false, word.as_str()),
            };
            let (name, inline) = match word.split_once('=') {
                Some((n, v)) => (n, Some(v.to_string())),
                None => (word, None),
            };
            let name = name.to_ascii_lowercase();
            let hit = match name.as_str() {
                "all" => true,
                "canonical" => false,
                "final" => {
                    self.again = true;
                    self.last_pass
                }
                _ => {
                    let value = inline.or_else(|| args.next().cloned()).with_context(|| format!("“Match {name}” needs a value"))?;
                    let any = |text: &str| matches_list(&value, text);
                    match name.as_str() {
                        "host" => any(&self.hostname()),
                        "originalhost" => any(&self.alias),
                        "user" => any(&self.user()),
                        "localuser" => any(&local_user()),
                        "tagged" => any(self.get("tag").unwrap_or_default()),
                        // Only when all before it matched: it runs a command.
                        "exec" if result => {
                            let command = self.expand(&value)?;
                            let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
                            std::process::Command::new(shell).arg("-c").arg(command)
                                .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null())
                                .status().is_ok_and(|s| s.success())
                        }
                        "exec" => false,
                        // A condition ShellShip does not know never holds, negated or not.
                        _ => {
                            result = false;
                            continue;
                        }
                    }
                }
            };
            result &= hit != negated;
        }
        Ok(result)
    }

    /// `%` tokens (see TOKENS in ssh_config(5)).
    fn expand(&self, s: &str) -> Result<String> {
        if !s.contains('%') {
            return Ok(s.to_string());
        }
        let mut out = String::new();
        let mut chars = s.chars();
        while let Some(c) = chars.next() {
            if c != '%' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('%') => out.push('%'),
                Some('d') => out.push_str(&self.home.to_string_lossy()),
                Some('h') => out.push_str(&self.hostname()),
                Some('i') => out.push_str(&uid().to_string()),
                Some('j') => out.push_str(self.get("proxyjump").unwrap_or_default()),
                Some('k') => out.push_str(self.get("hostkeyalias").unwrap_or(&self.alias)),
                Some('L') => out.push_str(local_host().split('.').next().unwrap_or_default()),
                Some('l') => out.push_str(&local_host()),
                Some('n') => out.push_str(&self.alias),
                Some('p') => out.push_str(&self.port()?.to_string()),
                Some('r') => out.push_str(&self.user()),
                Some('u') => out.push_str(&local_user()),
                Some('C') => {
                    let id = format!("{}{}{}{}{}", local_host(), self.hostname(), self.port()?, self.user(), self.get("proxyjump").unwrap_or_default());
                    out.push_str(&super::known_hosts::sha1_hex(id.as_bytes()));
                }
                other => bail!("ssh: unknown token %{} in “{s}”", other.map(String::from).unwrap_or_default()),
            }
        }
        Ok(out)
    }

    /// A file name setting: tokens, `${VAR}` and `~`.
    fn file(&self, s: &str) -> Result<PathBuf> {
        let s = expand_env(&self.expand(s)?)?;
        Ok(match s.strip_prefix("~/") {
            Some(rest) => self.home.join(rest),
            None => PathBuf::from(s),
        })
    }

    fn yes(&self, key: &str, default: bool) -> bool {
        match self.get(key).map(str::to_ascii_lowercase).as_deref() {
            Some("yes" | "true") => true,
            Some("no" | "false") => false,
            _ => default,
        }
    }

    fn known_hosts(&self, key: &str, default: [PathBuf; 2]) -> Result<Vec<PathBuf>> {
        match self.get(key) {
            None => Ok(default.into()),
            Some("none") => Ok(Vec::new()),
            Some(list) => list.lines().map(|f| self.file(f)).collect(),
        }
    }

    fn finish(self) -> Result<HostConfig> {
        let ssh = self.home.join(".ssh");
        let proxy = match (self.get("proxycommand"), self.get("proxyjump")) {
            (Some(c), _) if !c.eq_ignore_ascii_case("none") && !c.is_empty() => Proxy::Command(self.expand(c)?),
            (_, Some(j)) if !j.eq_ignore_ascii_case("none") && !j.is_empty() => {
                Proxy::Jump(j.split(',').map(|h| h.trim().trim_start_matches("ssh://").trim_end_matches('/').to_string()).filter(|h| !h.is_empty()).collect())
            }
            _ => Proxy::None,
        };
        let var = |name: &str| {
            let own = self.env.iter().rev().find(|(k, _)| k == name).map(|(_, v)| v.into());
            own.or_else(|| std::env::var_os(name)).filter(|s| !s.is_empty()).map(PathBuf::from)
        };
        let agent = match self.get("identityagent") {
            Some("none") => None,
            None | Some("SSH_AUTH_SOCK") => var("SSH_AUTH_SOCK"),
            Some(s) => match s.strip_prefix('$').filter(|v| !v.starts_with('{')) {
                Some(name) => var(name),
                None => Some(self.file(s)?),
            },
        };
        let given = !self.files.is_empty();
        let identity_files = if given {
            self.files.iter().filter(|f| *f != "none").map(|f| self.file(f)).collect::<Result<_>>()?
        } else {
            super::keys::DEFAULT_NAMES.iter().map(|n| ssh.join(n)).collect()
        };
        let mut methods: Vec<String> = match self.get("preferredauthentications") {
            Some(l) => l.split(',').map(|m| m.trim().to_string()).collect(),
            None => ["publickey", "keyboard-interactive", "password"].map(String::from).into(),
        };
        let interactive = self.yes("kbdinteractiveauthentication", self.yes("challengeresponseauthentication", true));
        methods.retain(|m| match m.as_str() {
            "publickey" => !matches!(self.get("pubkeyauthentication"), Some("no" | "false")),
            "password" => self.yes("passwordauthentication", true),
            "keyboard-interactive" => interactive,
            _ => false,
        });
        let seconds = |key: &str| self.get(key).and_then(seconds).filter(|s| *s > 0);
        let strict = match self.get("stricthostkeychecking").map(str::to_ascii_lowercase).as_deref() {
            Some("yes" | "true") => Strict::Yes,
            Some("no" | "false" | "off") => Strict::No,
            Some("accept-new") => Strict::AcceptNew,
            _ => Strict::Ask,
        };
        Ok(HostConfig {
            hostname: self.hostname(),
            user: self.user(),
            port: self.port()?,
            proxy,
            ipv6: match self.get("addressfamily") {
                Some("inet6") => Some(true),
                Some("inet") => Some(false),
                _ => None,
            },
            connect_timeout: seconds("connecttimeout").map(Duration::from_secs),
            // Without one, a dead connection would never be noticed.
            alive_interval: Duration::from_secs(seconds("serveraliveinterval").unwrap_or(60)),
            alive_max: self.get("serveralivecountmax").and_then(|n| n.parse().ok()).unwrap_or(3),
            batch: self.yes("batchmode", false),
            identity_files,
            identities_given: given,
            certificate_files: self.certificates.iter().filter(|f| *f != "none").map(|f| self.file(f)).collect::<Result<_>>()?,
            identities_only: self.yes("identitiesonly", false),
            agent,
            methods,
            password_prompts: self.get("numberofpasswordprompts").and_then(|n| n.parse().ok()).unwrap_or(3),
            host_key_alias: self.get("hostkeyalias").map(String::from),
            known_hosts: self.known_hosts("userknownhostsfile", [ssh.join("known_hosts"), ssh.join("known_hosts2")])?,
            global_known_hosts: self.known_hosts("globalknownhostsfile", ["/etc/ssh/ssh_known_hosts".into(), "/etc/ssh/ssh_known_hosts2".into()])?,
            strict,
            hash_known_hosts: self.yes("hashknownhosts", false),
            ciphers: self.get("ciphers").map(String::from),
            macs: self.get("macs").map(String::from),
            kex: self.get("kexalgorithms").map(String::from),
            host_key_algorithms: self.get("hostkeyalgorithms").map(String::from),
            compression: self.yes("compression", false),
            alias: self.alias,
        })
    }
}

/// "30", "5m", "1h30m".
fn seconds(s: &str) -> Option<u64> {
    let (mut total, mut n) = (0u64, None::<u64>);
    for c in s.chars() {
        if let Some(d) = c.to_digit(10) {
            n = Some(n.unwrap_or(0).checked_mul(10)?.checked_add(d as u64)?);
            continue;
        }
        let unit = match c.to_ascii_lowercase() {
            's' => 1,
            'm' => 60,
            'h' => 3600,
            'd' => 86400,
            'w' => 604800,
            _ => return None,
        };
        total = total.checked_add(n.take()?.checked_mul(unit)?)?;
    }
    total.checked_add(n.unwrap_or(0))
}

/// `${VAR}` in file names.
fn expand_env(s: &str) -> Result<String> {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("${") {
        out.push_str(&rest[..i]);
        let end = rest[i..].find('}').with_context(|| format!("ssh: missing }} in “{s}”"))?;
        let name = &rest[i + 2..i + end];
        out.push_str(&std::env::var(name).ok().with_context(|| format!("ssh: {name} is not set (in “{s}”)"))?);
        rest = &rest[i + end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// ssh refuses a configuration that others can write to.
fn check_owner(file: &Path) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    if let Ok(m) = std::fs::metadata(file)
        && ((m.uid() != 0 && m.uid() != uid()) || m.mode() & 0o022 != 0)
    {
        bail!("ssh: Bad owner or permissions on {}", file.display());
    }
    Ok(())
}

pub fn uid() -> u32 {
    unsafe { libc::getuid() }
}

pub fn local_user() -> String {
    let mut buf = vec![0u8; 4096];
    let mut pw: libc::passwd = unsafe { std::mem::zeroed() };
    let mut found = std::ptr::null_mut();
    let r = unsafe { libc::getpwuid_r(uid(), &mut pw, buf.as_mut_ptr().cast(), buf.len(), &mut found) };
    if r == 0 && !found.is_null() {
        return unsafe { std::ffi::CStr::from_ptr(pw.pw_name) }.to_string_lossy().into_owned();
    }
    std::env::var("USER").unwrap_or_else(|_| "root".into())
}

fn local_host() -> String {
    let mut buf = [0u8; 256];
    if unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len() - 1) } != 0 {
        return "localhost".into();
    }
    let end = buf.iter().position(|b| *b == 0).unwrap_or(0);
    String::from_utf8_lossy(&buf[..end]).into_owned()
}

// ---- lines, words and patterns ------------------------------------------------------

/// "Keyword args" or "Keyword=args".
pub fn split_keyword(line: &str) -> (&str, &str) {
    let end = line.find(|c: char| c.is_whitespace() || c == '=').unwrap_or(line.len());
    let rest = line[end..].trim_start();
    let rest = rest.strip_prefix('=').unwrap_or(rest).trim_start();
    (&line[..end], rest)
}

/// Whitespace-separated words, honouring quotes and a comment at the end.
pub fn words(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur: Option<String> = None;
    let mut quote = None;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (None, '"' | '\'') => {
                quote = Some(c);
                cur.get_or_insert_default();
            }
            (_, '\\') if chars.peek().is_some_and(|n| matches!(n, '"' | '\'' | '\\') || (quote.is_none() && *n == ' ')) => {
                cur.get_or_insert_default().extend(chars.next());
            }
            (None, '#') if cur.is_none() => break,
            (None, c) if c.is_whitespace() => out.extend(cur.take()),
            (_, c) => cur.get_or_insert_default().push(c),
        }
    }
    out.extend(cur);
    out
}

/// `*` and `?`.
pub fn glob(pattern: &str, name: &str) -> bool {
    let (p, n): (Vec<char>, Vec<char>) = (pattern.chars().collect(), name.chars().collect());
    let (mut i, mut j) = (0, 0);
    // Where to go back to: after the last star, and what it covers so far.
    let mut star = None;
    while j < n.len() {
        match p.get(i) {
            Some('*') => {
                star = Some((i + 1, j));
                i += 1;
            }
            Some(&c) if c == '?' || c == n[j] => {
                i += 1;
                j += 1;
            }
            _ => match star {
                Some((after, covered)) => {
                    star = Some((after, covered + 1));
                    (i, j) = (after, covered + 1);
                }
                None => return false,
            },
        }
    }
    p[i..].iter().all(|c| *c == '*')
}

/// Patterns of a `Host` line: one must match and no `!` pattern may.
fn matches_host(patterns: &[String], host: &str) -> bool {
    let mut hit = false;
    for p in patterns {
        match p.strip_prefix('!') {
            Some(p) if glob(p, host) => return false,
            Some(_) => {}
            None => hit |= glob(p, host),
        }
    }
    hit
}

/// A comma-separated pattern list, ignoring case.
pub fn matches_list(list: &str, text: &str) -> bool {
    let patterns: Vec<String> = list.split(',').map(|p| p.trim().to_ascii_lowercase()).collect();
    matches_host(&patterns, &text.to_ascii_lowercase())
}

/// The files a path with `*` or `?` stands for, sorted.
pub fn glob_files(pattern: &Path) -> Vec<PathBuf> {
    let mut found = vec![PathBuf::new()];
    for part in pattern.components() {
        let name = part.as_os_str().to_string_lossy();
        if !name.contains(['*', '?']) {
            for f in &mut found {
                f.push(part);
            }
            continue;
        }
        found = found.iter().flat_map(|dir| {
            let mut hits: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten()
                .filter(|e| {
                    let n = e.file_name();
                    let n = n.to_string_lossy();
                    glob(&name, &n) && (name.starts_with('.') || !n.starts_with('.'))
                })
                .map(|e| e.path())
                .collect();
            hits.sort();
            hits
        }).collect();
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Home(PathBuf);

    impl Home {
        fn new(name: &str, config: &str) -> Home {
            let dir = std::env::temp_dir().join(format!("shellship-native-{name}-{}", std::process::id()));
            std::fs::create_dir_all(dir.join(".ssh")).unwrap();
            let h = Home(dir);
            h.write("config", config);
            h
        }
        fn write(&self, name: &str, text: &str) {
            use std::os::unix::fs::PermissionsExt;
            let f = self.0.join(".ssh").join(name);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(&f, text).unwrap();
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        fn get(&self, host: &str) -> HostConfig {
            self.target(Target::new(host)).unwrap()
        }
        fn target(&self, t: Target) -> Result<HostConfig> {
            resolve_with(&t, &self.0, &[(self.0.join(".ssh/config"), true)])
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn first_value_wins() {
        let h = Home::new("first", "User early\nHost web\n  HostName=203.0.113.7 # comment\n  Port 2222\n  User late\n  IdentityFile ~/.ssh/a\nHost *\n  Port 9\n  IdentityFile \"~/.ssh/b c\"\n  IdentityFile ~/.ssh/a\n");
        let c = h.get("web");
        assert_eq!((c.hostname.as_str(), c.port, c.user.as_str()), ("203.0.113.7", 2222, "early"));
        assert_eq!(c.identity_files, [h.0.join(".ssh/a"), h.0.join(".ssh/b c")]);
        assert!(c.identities_given);
        let c = h.get("me@other");
        assert_eq!((c.hostname.as_str(), c.port, c.user.as_str()), ("other", 9, "me"));
        let t = Target { port: Some(7), options: vec!["Port=8".into(), "BatchMode yes".into()], ..Target::new("web") };
        let c = h.target(t).unwrap();
        assert_eq!((c.port, c.batch), (8, true));
    }

    #[test]
    fn hosts_matches_and_includes() {
        let h = Home::new("match", "Host *.lan !bad.lan\n  Port 1\n  Include sub/*.conf\nMatch originalhost gate user root\n  Port 2\nMatch host \"*.example\" !user root\n  Port 3\nMatch exec \"test %n = run\"\n  Port 4\nMatch final host *.org\n  Port 5\nHost gate\n  HostName x.example\n");
        h.write("sub/a.conf", "User inc\nHost other\n  User nope\n");
        assert_eq!((h.get("a.lan").port, h.get("a.lan").user.as_str()), (1, "inc"));
        assert_ne!(h.get("bad.lan").user, "inc");
        assert_eq!(h.get("root@gate").port, 2);
        assert_eq!(h.get("bob@y.example").port, 3);
        assert_eq!(h.get("run").port, 4);
        assert_eq!(h.get("a.org").port, 5);
        assert_eq!(h.get("a.net").port, 22);
    }

    #[test]
    fn tokens_and_proxies() {
        let h = Home::new("tokens", "Host a\n  HostName %h.example\n  ProxyCommand nc -X 5 \"%h\" %p # kept\n  ProxyJump late\n  UserKnownHostsFile ~/.ssh/k1 /k2\n  IdentityFile ~/.ssh/%n-%r\n  User bob\nHost b\n  ProxyJump one,me@two:22\n  ProxyCommand late\nHost c\n  ProxyJump none\n");
        let c = h.get("a");
        assert_eq!(c.proxy, Proxy::Command("nc -X 5 \"a.example\" 22 # kept".into()));
        assert_eq!(c.known_hosts, [h.0.join(".ssh/k1"), PathBuf::from("/k2")]);
        assert_eq!(c.identity_files, [h.0.join(".ssh/a-bob")]);
        assert_eq!(h.get("b").proxy, Proxy::Jump(vec!["one".into(), "me@two:22".into()]));
        assert_eq!(h.get("c").proxy, Proxy::None);
    }

    #[test]
    fn refuses_files_others_can_change() {
        use std::os::unix::fs::PermissionsExt;
        let h = Home::new("mode", "Port 1\n");
        std::fs::set_permissions(h.0.join(".ssh/config"), std::fs::Permissions::from_mode(0o666)).unwrap();
        assert!(h.target(Target::new("a")).unwrap_err().to_string().contains("Bad owner or permissions"));
        assert!(h.target(Target::new("-oProxyCommand=x")).is_err());
    }

    #[test]
    fn small_parts() {
        assert_eq!(words("a \"b c\" d\\ e #x"), ["a", "b c", "d e"]);
        assert_eq!(words("a#b ''"), ["a#b", ""]);
        assert!(glob("a*b*c", "axxbybc") && !glob("a*b", "abc") && glob("*", "") && glob("h?st*", "host-1"));
        assert_eq!((seconds("90"), seconds("1h30m"), seconds("x")), (Some(90), Some(5400), None));
    }
}
