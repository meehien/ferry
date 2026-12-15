//! Servers from `~/.ssh/config`: every concrete `Host` alias (no wildcards),
//! following `Include`. Details (address, user, jump host) come from
//! `ssh -G`, so they are exactly what OpenSSH will use.

use std::path::{Path, PathBuf};

/// Host aliases in the order they appear.
pub fn hosts() -> Vec<String> {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else { return Vec::new() };
    let ssh_dir = home.join(".ssh");
    let mut out = Vec::new();
    read(&ssh_dir.join("config"), &ssh_dir, &home, &mut out, 0);
    out
}

fn read(file: &Path, ssh_dir: &Path, home: &Path, out: &mut Vec<String>, depth: u32) {
    if depth > 8 {
        return;
    }
    let Ok(text) = std::fs::read_to_string(file) else { return };
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, rest) = split_keyword(line);
        match key.to_ascii_lowercase().as_str() {
            "host" => {
                for alias in words(rest) {
                    let concrete = !alias.contains(['*', '?', '!']) && !alias.is_empty();
                    if concrete && !out.iter().any(|a| a == &alias) {
                        out.push(alias);
                    }
                }
            }
            "include" => {
                for pattern in words(rest) {
                    for path in expand(&pattern, ssh_dir, home) {
                        read(&path, ssh_dir, home, out, depth + 1);
                    }
                }
            }
            _ => {}
        }
    }
}

/// "Keyword args" or "Keyword=args".
fn split_keyword(line: &str) -> (&str, &str) {
    let end = line.find(|c: char| c.is_whitespace() || c == '=').unwrap_or(line.len());
    let rest = line[end..].trim_start().trim_start_matches('=').trim_start();
    (&line[..end], rest)
}

/// Whitespace-separated words, honouring double quotes.
fn words(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for c in s.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// An Include pattern: `~` expanded, relative to ~/.ssh, `*`/`?` in the file name.
fn expand(pattern: &str, ssh_dir: &Path, home: &Path) -> Vec<PathBuf> {
    let p = if let Some(rest) = pattern.strip_prefix("~/") {
        home.join(rest)
    } else if Path::new(pattern).is_absolute() {
        PathBuf::from(pattern)
    } else {
        ssh_dir.join(pattern)
    };
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if !name.contains(['*', '?']) {
        return vec![p];
    }
    let Some(dir) = p.parent() else { return Vec::new() };
    let mut matches: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| glob(&name, &e.file_name().to_string_lossy()))
        .map(|e| e.path())
        .collect();
    matches.sort();
    matches
}

pub fn glob(pattern: &str, name: &str) -> bool {
    fn m(p: &[char], n: &[char]) -> bool {
        match (p.first(), n.first()) {
            (None, None) => true,
            (Some('*'), _) => m(&p[1..], n) || (!n.is_empty() && m(p, &n[1..])),
            (Some('?'), Some(_)) => m(&p[1..], &n[1..]),
            (Some(a), Some(b)) if a == b => m(&p[1..], &n[1..]),
            _ => false,
        }
    }
    let (p, n): (Vec<char>, Vec<char>) = (pattern.chars().collect(), name.chars().collect());
    m(&p, &n)
}

/// What OpenSSH resolves an alias to.
#[derive(Clone, Debug, Default)]
pub struct Resolved {
    pub hostname: String,
    pub user: String,
    pub port: u16,
    pub proxy_jump: Option<String>,
    /// The known_hosts files ssh checks for this host.
    pub known_hosts: Vec<std::path::PathBuf>,
}

impl Resolved {
    /// "user@hostname[:port] via jump" for subtitles.
    pub fn summary(&self) -> String {
        let mut s = format!("{}@{}", self.user, self.hostname);
        if self.port != 22 {
            s.push_str(&format!(":{}", self.port));
        }
        if let Some(j) = &self.proxy_jump {
            s.push_str(&format!(" via {j}"));
        }
        s
    }
}

/// `ssh -G alias`, parsed. Runs no connection.
pub async fn resolve(alias: String) -> Option<Resolved> {
    let out = tokio::process::Command::new("ssh").arg("-G").arg("--").arg(&alias).output().await.ok()?;
    if !out.status.success() {
        return None;
    }
    Some(parse_g(&String::from_utf8_lossy(&out.stdout)))
}

fn parse_g(text: &str) -> Resolved {
    let mut r = Resolved { port: 22, ..Default::default() };
    for line in text.lines() {
        let (k, v) = split_keyword(line);
        match k {
            "hostname" => r.hostname = v.to_string(),
            "user" => r.user = v.to_string(),
            "port" => r.port = v.parse().unwrap_or(22),
            "proxyjump" if v != "none" => r.proxy_jump = Some(v.to_string()),
            "userknownhostsfile" => {
                let home = std::env::var("HOME").unwrap_or_default();
                r.known_hosts = v.split_whitespace().map(|p| match p.strip_prefix("~/") {
                    Some(rest) => std::path::Path::new(&home).join(rest),
                    None => p.into(),
                }).collect();
            }
            _ => {}
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aliases_and_includes() {
        let dir = std::env::temp_dir().join(format!("shellship-sshcfg-{}", std::process::id()));
        let ssh = dir.join(".ssh");
        std::fs::create_dir_all(ssh.join("config.d")).unwrap();
        std::fs::write(
            ssh.join("config"),
            "# comment\nHost prod-web staging\n  HostName 203.0.113.10\nHost *.internal !bad\nInclude config.d/*.conf\nHost=\"nas box\"\nMatch host x\n",
        )
        .unwrap();
        std::fs::write(ssh.join("config.d/a.conf"), "Host build-01\nHost prod-web\n").unwrap();
        std::fs::write(ssh.join("config.d/skip.txt"), "Host nope\n").unwrap();
        let mut out = Vec::new();
        read(&ssh.join("config"), &ssh, &dir, &mut out, 0);
        assert_eq!(out, ["prod-web", "staging", "build-01", "nas box"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn globbing_and_g_output() {
        assert!(glob("*.conf", "a.conf"));
        assert!(!glob("*.conf", "a.txt"));
        assert!(glob("h?st*", "host-1"));
        let r = parse_g("user deploy\nhostname 10.0.0.5\nport 2222\nproxyjump bastion\n");
        assert_eq!(r.summary(), "deploy@10.0.0.5:2222 via bastion");
        assert_eq!(parse_g("user a\nhostname h\nport 22\nproxyjump none\n").summary(), "a@h");
    }
}
