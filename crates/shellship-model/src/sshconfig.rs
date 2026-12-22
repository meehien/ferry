//! Servers from `~/.ssh/config`: every concrete `Host` alias (no wildcards),
//! following `Include`. Details (address, user, jump host) come from the
//! engine that connects: `ssh -G`, or the built-in one's own reading.

use std::path::{Path, PathBuf};

use shellship_core::native::config::{self, Proxy, glob_files, split_keyword, words};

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

/// An Include pattern: `~` expanded, relative to ~/.ssh, `*` and `?`.
fn expand(pattern: &str, ssh_dir: &Path, home: &Path) -> Vec<PathBuf> {
    glob_files(&match pattern.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => ssh_dir.join(pattern),
    })
}

/// What an alias stands for.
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

/// Look an alias up, without connecting.
pub async fn resolve(alias: String) -> Option<Resolved> {
    let built_in = crate::engine::for_server(&alias).is_built_in();
    resolve_with(alias, built_in).await
}

async fn resolve_with(alias: String, built_in: bool) -> Option<Resolved> {
    if built_in {
        let target = shellship_core::ssh::Target::new(alias);
        let c = tokio::task::spawn_blocking(move || config::resolve(&target)).await.ok()?.ok()?;
        return Some(Resolved {
            hostname: c.hostname,
            user: c.user,
            port: c.port,
            proxy_jump: match c.proxy {
                Proxy::Jump(hosts) => Some(hosts.join(",")),
                _ => None,
            },
            known_hosts: c.known_hosts,
        });
    }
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
    fn g_output() {
        let r = parse_g("user deploy\nhostname 10.0.0.5\nport 2222\nproxyjump bastion\n");
        assert_eq!(r.summary(), "deploy@10.0.0.5:2222 via bastion");
        assert_eq!(parse_g("user a\nhostname h\nport 22\nproxyjump none\n").summary(), "a@h");
    }
}
