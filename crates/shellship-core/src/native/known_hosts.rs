//! known_hosts files: is a server's key the one trusted before?

use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use data_encoding::{BASE64, HEXLOWER};
use hmac::{Hmac, KeyInit, Mac};
use russh::keys::{Algorithm, Certificate, HashAlg, PublicKey};
use sha1::{Digest, Sha1};

use super::config::{HostConfig, glob};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Known {
    Yes,
    /// Nothing saved. `other_types`: there are keys of other types.
    New { other_types: bool },
    Changed { file: PathBuf, line: usize },
    Revoked,
}

pub fn sha1_hex(data: &[u8]) -> String {
    HEXLOWER.encode(&Sha1::digest(data))
}

/// The key's type as shown to people: "ED25519".
pub fn type_name(a: &Algorithm) -> &'static str {
    match a {
        Algorithm::Ed25519 => "ED25519",
        Algorithm::Ecdsa { .. } => "ECDSA",
        Algorithm::Rsa { .. } => "RSA",
        Algorithm::Dsa => "DSA",
        Algorithm::SkEd25519 => "ED25519-SK",
        Algorithm::SkEcdsaSha2NistP256 => "ECDSA-SK",
        _ => "host",
    }
}

/// The name a server's keys are saved under.
pub fn saved_name(c: &HostConfig) -> String {
    match &c.host_key_alias {
        Some(a) => a.to_ascii_lowercase(),
        None => name_with_port(&c.hostname, c.port),
    }
}

pub fn name_with_port(host: &str, port: u16) -> String {
    let host = host.to_ascii_lowercase();
    if port == 22 { host } else { format!("[{host}]:{port}") }
}

struct Line<'a> {
    marker: Option<&'a str>,
    hosts: &'a str,
    kind: &'a str,
    key: &'a str,
}

fn parse(line: &str) -> Option<Line<'_>> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let mut w = line.split_whitespace();
    let mut hosts = w.next()?;
    let marker = hosts.strip_prefix('@');
    if marker.is_some() {
        hosts = w.next()?;
    }
    Some(Line { marker, hosts, kind: w.next()?, key: w.next()? })
}

/// Does the host field of a line cover `name`?
fn covers(hosts: &str, name: &str) -> bool {
    if let Some(hashed) = hosts.strip_prefix("|1|") {
        let Some((salt, hash)) = hashed.split_once('|') else { return false };
        let (Ok(salt), Ok(hash)) = (BASE64.decode(salt.as_bytes()), BASE64.decode(hash.as_bytes())) else { return false };
        let Ok(mut mac) = Hmac::<Sha1>::new_from_slice(&salt) else { return false };
        mac.update(name.as_bytes());
        return mac.verify_slice(&hash).is_ok();
    }
    let mut hit = false;
    for p in hosts.split(',') {
        let p = p.to_ascii_lowercase();
        match p.strip_prefix('!') {
            Some(p) if glob(p, name) => return false,
            Some(_) => {}
            None => hit |= glob(&p, name),
        }
    }
    hit
}

/// "ssh-ed25519", "AAAA…"
fn fields(key: &PublicKey) -> Result<(String, String)> {
    Ok((key.algorithm().to_string(), BASE64.encode(&key.to_bytes()?)))
}

fn read(files: &[PathBuf]) -> Vec<(&Path, String)> {
    files.iter().filter_map(|f| Some((f.as_path(), String::from_utf8_lossy(&std::fs::read(f).ok()?).into_owned()))).collect()
}

fn all_files(c: &HostConfig) -> Vec<PathBuf> {
    c.known_hosts.iter().chain(&c.global_known_hosts).cloned().collect()
}

/// Look a server's key up in all of its known_hosts files.
pub fn check(c: &HostConfig, key: &PublicKey) -> Result<Known> {
    let files = all_files(c);
    let found = check_name(&files, &saved_name(c), key)?;
    if matches!(found, Known::New { .. } | Known::Changed { .. }) && c.port != 22 && c.host_key_alias.is_none() {
        // As ssh does: a key saved without the port is as good, if it is the same.
        let plain = check_name(&files, &c.hostname.to_ascii_lowercase(), key)?;
        if matches!(plain, Known::Yes | Known::Revoked) {
            return Ok(plain);
        }
    }
    Ok(found)
}

fn check_name(files: &[PathBuf], name: &str, key: &PublicKey) -> Result<Known> {
    let (kind, blob) = fields(key)?;
    let mut result = Known::New { other_types: false };
    for (file, text) in read(files) {
        for (i, line) in text.lines().enumerate() {
            let Some(l) = parse(line).filter(|l| covers(l.hosts, name)) else { continue };
            match (l.marker, l.key == blob) {
                // Whatever else is said about it.
                (Some("revoked"), true) => return Ok(Known::Revoked),
                (Some(_), _) => {}
                (None, true) => result = Known::Yes,
                (None, false) if result == Known::Yes => {}
                (None, false) if l.kind == kind => {
                    if !matches!(result, Known::Changed { .. }) {
                        result = Known::Changed { file: file.to_path_buf(), line: i + 1 };
                    }
                }
                (None, false) => {
                    if let Known::New { other_types } = &mut result {
                        *other_types = true;
                    }
                }
            }
        }
    }
    Ok(result)
}

/// Is a host certificate signed by an authority trusted for this server?
pub fn check_certificate(c: &HostConfig, cert: &Certificate) -> bool {
    let name = c.host_key_alias.as_deref().unwrap_or(&c.hostname).to_ascii_lowercase();
    if !cert.cert_type().is_host() || !cert.valid_principals().iter().any(|p| glob(&p.to_ascii_lowercase(), &name)) {
        return false;
    }
    // No critical option is defined for host certificates.
    if cert.critical_options().iter().next().is_some() {
        return false;
    }
    let mut trusted = Vec::new();
    let signer = PublicKey::from(cert.signature_key().clone());
    let Ok((_, signer)) = fields(&signer) else { return false };
    let Ok((_, own)) = fields(&PublicKey::from(cert.public_key().clone())) else { return false };
    let lookup = saved_name(c);
    let files = all_files(c);
    for (_, text) in read(&files) {
        for l in text.lines().filter_map(parse).filter(|l| covers(l.hosts, &lookup) || covers(l.hosts, &name)) {
            match l.marker {
                Some("revoked") if l.key == signer || l.key == own => return false,
                Some("cert-authority") if l.key == signer => {
                    trusted.push(cert.signature_key().fingerprint(HashAlg::Sha256));
                }
                _ => {}
            }
        }
    }
    // Checks the signature and the validity period too.
    !trusted.is_empty() && cert.validate(trusted.iter()).is_ok()
}

/// Key types saved for the server, and whether an authority is: these are
/// asked for first, so that a known server shows the key that is known.
pub fn saved_types(c: &HostConfig) -> (Vec<String>, bool) {
    let mut names = vec![saved_name(c)];
    if c.port != 22 && c.host_key_alias.is_none() {
        names.push(c.hostname.to_ascii_lowercase());
    }
    let (mut types, mut authority) = (Vec::new(), false);
    for (_, text) in read(&all_files(c)) {
        for l in text.lines().filter_map(parse).filter(|l| names.iter().any(|n| covers(l.hosts, n))) {
            match l.marker {
                None if !types.iter().any(|t| t == l.kind) => types.push(l.kind.to_string()),
                Some("cert-authority") => authority = true,
                _ => {}
            }
        }
    }
    (types, authority)
}

/// Save a server's key in the user's first known_hosts file.
pub fn add(c: &HostConfig, key: &PublicKey) -> Result<()> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let Some(file) = c.known_hosts.first() else { return Ok(()) };
    let name = saved_name(c);
    let name = if c.hash_known_hosts {
        let salt: [u8; 20] = rand::random();
        let mut mac = Hmac::<Sha1>::new_from_slice(&salt).context("hashing the host name")?;
        mac.update(name.as_bytes());
        format!("|1|{}|{}", BASE64.encode(&salt), BASE64.encode(&mac.finalize().into_bytes()))
    } else {
        name
    };
    let (kind, blob) = fields(key)?;
    if let Some(dir) = file.parent()
        && !dir.exists()
    {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    }
    let unfinished = std::fs::read(file).is_ok_and(|t| t.last().is_some_and(|b| *b != b'\n'));
    let mut f = std::fs::OpenOptions::new().append(true).create(true).mode(0o600).open(file)?;
    // One write, so that two programs adding a line do not mix theirs.
    f.write_all(format!("{}{name} {kind} {blob}\n", if unfinished { "\n" } else { "" }).as_bytes())?;
    Ok(())
}

/// Remove a server's keys from a known_hosts file, as `ssh-keygen -R` does
/// (the old file stays as `known_hosts.old`). False: nothing was there.
pub fn forget(file: &Path, name: &str) -> std::io::Result<bool> {
    let text = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    // Lines for certificate authorities and revoked keys stay, and so do
    // patterns, which stand for more than this server.
    let gone = |l: &str| parse(l).is_some_and(|l| l.marker.is_none() && !l.hosts.contains(['*', '?', '!']) && covers(l.hosts, name));
    if !text.lines().any(gone) {
        return Ok(false);
    }
    let kept: String = text.split_inclusive('\n').filter(|l| !gone(l)).collect();
    // The real file: known_hosts may be a link.
    let file = file.canonicalize()?;
    let with = |ext: &str| {
        let mut n = file.clone().into_os_string();
        n.push(ext);
        PathBuf::from(n)
    };
    let new = with(".shellship-new");
    std::fs::copy(&file, with(".old"))?;
    std::fs::copy(&file, &new)?; // keeps the permissions
    std::fs::write(&new, kept)?;
    std::fs::rename(&new, &file)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::config;
    use crate::ssh::Target;

    #[test]
    fn damaged_lines() {
        let samples: Vec<Vec<u8>> = [
            "[host]:2222,10.0.0.? ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl a comment",
            "@cert-authority *.example ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAAAAQDf",
            "|1|JfKTdBh7rNbXkVAQCRp4OQoPfmI=|USECr3SWf1JUPsms5AqfD5QfxkM= ssh-ed25519 AAAA",
        ].iter().map(|s| s.as_bytes().to_vec()).collect();
        crate::noise::damaged(&samples, 100_000, |d| {
            if let Some(l) = parse(&String::from_utf8_lossy(d)) {
                covers(l.hosts, "[host]:2222");
            }
        });
    }

    const A: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJdD7y3aLq454yWBdwLWbieU1ebz9/cu7/QEXn9OIeZJ";
    const B: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAILIG2T/B0l0gaqj3puu510tu9N1OkQ4znY3LYuEm5zCF";

    fn setup(name: &str, text: &str) -> (PathBuf, HostConfig) {
        let f = std::env::temp_dir().join(format!("shellship-known-{name}-{}", std::process::id()));
        std::fs::write(&f, text).unwrap();
        let mut t = Target::new("Server.Example");
        t.options = vec![format!("UserKnownHostsFile={}", f.display()), "GlobalKnownHostsFile=none".into(), "HostName=%h".into(), "Port=22".into()];
        (f, config::resolve(&t).unwrap())
    }

    fn key(s: &str) -> PublicKey {
        PublicKey::from_openssh(s).unwrap()
    }

    #[test]
    fn finds_keys() {
        let (f, mut c) = setup("find", &format!("# x\n*.example,!bad.example {A}\n[server.example]:2222 {B}\nother ssh-rsa AAAA\n"));
        assert_eq!(check(&c, &key(A)).unwrap(), Known::Yes);
        assert_eq!(check(&c, &key(B)).unwrap(), Known::Changed { file: f.clone(), line: 2 });
        c.port = 2222;
        assert_eq!(check(&c, &key(B)).unwrap(), Known::Yes);
        assert_eq!(check(&c, &key(A)).unwrap(), Known::Yes, "the key saved without a port");
        c.port = 23;
        assert_eq!(check(&c, &key(B)).unwrap(), Known::New { other_types: false }, "a different key without the port says nothing");
        c.host_key_alias = Some("other".into());
        assert_eq!(check(&c, &key(A)).unwrap(), Known::New { other_types: true });
        assert_eq!(saved_types(&c), (vec!["ssh-rsa".into()], false));
        std::fs::write(&f, format!("server.example {A}\n@revoked * {A}\n")).unwrap();
        c.host_key_alias = None;
        c.port = 22;
        assert_eq!(check(&c, &key(A)).unwrap(), Known::Revoked);
        std::fs::remove_file(f).unwrap();
    }

    #[test]
    fn adds_and_forgets() {
        let (f, mut c) = setup("add", "first ssh-rsa AAAA");
        add(&c, &key(A)).unwrap();
        c.hash_known_hosts = true;
        c.port = 2222;
        add(&c, &key(B)).unwrap();
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(text.starts_with(&format!("first ssh-rsa AAAA\nserver.example {A}\n|1|")), "{text}");
        assert_eq!(check(&c, &key(B)).unwrap(), Known::Yes);
        assert!(forget(&f, &saved_name(&c)).unwrap());
        assert!(!forget(&f, &saved_name(&c)).unwrap());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), format!("first ssh-rsa AAAA\nserver.example {A}\n"));
        for p in [f.display().to_string(), format!("{}.old", f.display())] {
            std::fs::remove_file(p).unwrap();
        }
    }
}
