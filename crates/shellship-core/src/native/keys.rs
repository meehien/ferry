//! Key files and the ssh-agent, without OpenSSH's tools.

use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use russh::keys::agent::client::AgentClient;
use russh::keys::ssh_key::LineEnding;
use russh::keys::{Algorithm, EcdsaCurve, HashAlg, PrivateKey, PublicKey, decode_secret_key};
use zeroize::Zeroizing;

use super::auth::{KeyFile, is_encrypted};
use super::prompt::Prompter;

/// In `~/.ssh`, the keys ssh tries when the configuration names none.
pub const DEFAULT_NAMES: [&str; 6] = ["id_rsa", "id_ecdsa", "id_ecdsa_sk", "id_ed25519", "id_ed25519_sk", "id_mldsa44_ed25519"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Ed25519,
    /// 4096 bits.
    Rsa,
    /// P-256.
    Ecdsa,
}

/// A new key.
pub fn new_key(kind: Kind, comment: &str) -> Result<PrivateKey> {
    let algorithm = match kind {
        Kind::Ed25519 => Algorithm::Ed25519,
        Kind::Rsa => Algorithm::Rsa { hash: None },
        Kind::Ecdsa => Algorithm::Ecdsa { curve: EcdsaCurve::NistP256 },
    };
    let mut key = PrivateKey::random(&mut rand::rng(), algorithm)?;
    key.set_comment(comment);
    Ok(key)
}

/// OpenSSH's text of a private key, encrypted unless `passphrase` is empty.
pub fn to_text(key: &PrivateKey, passphrase: &str) -> Result<Zeroizing<String>> {
    if passphrase.is_empty() {
        return Ok(key.to_openssh(LineEnding::LF)?);
    }
    let mut locked = key.encrypt(&mut rand::rng(), passphrase)?;
    locked.set_comment(key.comment().clone());
    Ok(locked.to_openssh(LineEnding::LF)?)
}

/// A private key in any format ShellShip reads. Err: a wrong passphrase, or no key.
pub fn from_text(text: &str, passphrase: &str) -> Result<PrivateKey> {
    if is_encrypted(text) {
        return KeyFile::unlock(text, passphrase).context("wrong passphrase");
    }
    Ok(decode_secret_key(text, None)?)
}

/// Whether a key file has a passphrase. Err: it is none.
pub fn is_locked(path: &Path) -> Result<bool> {
    // Any file can be chosen; a key is never so large.
    if std::fs::metadata(path).with_context(|| format!("reading {}", path.display()))?.len() > 1 << 20 {
        bail!("{} is not a private key", path.display());
    }
    let text = Zeroizing::new(std::fs::read(path).map(|t| String::from_utf8_lossy(&t).into_owned()).with_context(|| format!("reading {}", path.display()))?);
    if !text.contains("PRIVATE KEY-----") && !text.starts_with("PuTTY-User-Key-File-") {
        bail!("{} is not a private key", path.display());
    }
    Ok(is_encrypted(&text))
}

/// A key file's private key and its comment. Err: a wrong passphrase, or no key.
pub fn open(path: &Path, passphrase: &str) -> Result<(PrivateKey, String)> {
    let text = Zeroizing::new(std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?);
    let key = from_text(&text, passphrase).with_context(|| format!("{} can't be opened", path.display()))?;
    let comment = comment_of(&key, path);
    Ok((key, comment))
}

/// Only OpenSSH's format holds the comment; it is in the .pub file as well.
fn comment_of(key: &PrivateKey, path: &Path) -> String {
    let own = key.comment().to_string();
    let public = || PublicKey::from_openssh(std::fs::read_to_string(public_path(path)).ok()?.trim()).ok();
    if own.is_empty() { public().map(|p| p.comment().to_string()).unwrap_or_default() } else { own }
}

/// Whether [`change_passphrase`] knows the kind of key in this file. The
/// newest kinds need ssh-keygen.
pub fn knows(path: &Path) -> bool {
    let text = Zeroizing::new(std::fs::read_to_string(path).unwrap_or_default());
    !text.contains("BEGIN OPENSSH PRIVATE KEY") || PrivateKey::from_openssh(text.as_str()).is_ok()
}

/// The public key in what an agent lists, which can be a certificate of it.
pub fn without_certificate(blob: &[u8]) -> Vec<u8> {
    let key = russh::keys::Certificate::from_bytes(blob).ok().map(|c| PublicKey::from(c.public_key().clone()));
    key.and_then(|k| k.to_bytes().ok()).unwrap_or_else(|| blob.to_vec())
}

/// `path.pub`.
pub fn public_path(path: &Path) -> PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(".pub");
    p.into()
}

fn write(path: &Path, text: &str, mode: u32) -> Result<()> {
    let mut f = crate::os::create(path, crate::os::How::New, mode).with_context(|| format!("creating {}", path.display()))?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    Ok(())
}

/// Create `path` and `path.pub`.
pub fn save_pair(key: &PrivateKey, path: &Path, passphrase: &str) -> Result<()> {
    let public = public_path(path);
    if public.exists() {
        bail!("{} already exists", public.display());
    }
    write(path, &to_text(key, passphrase)?, 0o600)?;
    write(&public, &format!("{}\n", key.public_key().to_openssh()?), 0o644)
}

/// Change, add or (with an empty new one) remove a key file's passphrase.
pub fn change_passphrase(path: &Path, old: &str, new: &str) -> Result<()> {
    let text = Zeroizing::new(std::fs::read_to_string(path)?);
    let mut key = from_text(&text, old)?;
    // Only OpenSSH's format holds the comment; it is in the .pub file as well.
    if key.comment().as_bytes().is_empty()
        && let Some(p) = std::fs::read_to_string(public_path(path)).ok().and_then(|t| PublicKey::from_openssh(t.trim()).ok())
    {
        key.set_comment(p.comment().clone());
    }
    let path = path.canonicalize()?;
    let mut tmp = path.clone().into_os_string();
    tmp.push(".shellship-new");
    let tmp = PathBuf::from(tmp);
    let _ = std::fs::remove_file(&tmp);
    write(&tmp, &to_text(&key, new)?, 0o600)?;
    std::fs::rename(&tmp, &path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;
    Ok(())
}

async fn agent() -> Result<AgentClient<crate::os::Stream>> {
    let socket = crate::os::usual_agent().context("no ssh-agent is running")?;
    Ok(AgentClient::connect(crate::os::connect(&socket).await?))
}

/// Fingerprints of the agent's keys; None: there is no agent.
pub async fn agent_fingerprints() -> Option<Vec<String>> {
    let held = agent().await.ok()?.request_identities().await.ok()?;
    Some(held.iter().map(|i| i.public_key().fingerprint(HashAlg::Sha256).to_string()).collect())
}

/// A key file's private key and its comment, asking for the passphrase.
pub async fn read(path: &Path, ask: &Prompter) -> Result<(PrivateKey, String)> {
    let text = Zeroizing::new(tokio::fs::read_to_string(path).await.with_context(|| format!("reading {}", path.display()))?);
    let mut question = format!("Enter passphrase for {}: ", path.display());
    let key = loop {
        if !is_encrypted(&text) {
            break from_text(&text, "").with_context(|| format!("{} is not a private key", path.display()))?;
        }
        let Some(pass) = ask.ask(&question, false).await?.filter(|p| !p.is_empty()) else { bail!("cancelled") };
        let text = text.clone();
        if let Ok(k) = tokio::task::spawn_blocking(move || from_text(&text, &pass)).await? {
            break k;
        }
        question = format!("Bad passphrase, try again for {}: ", path.display());
    };
    let comment = comment_of(&key, path);
    Ok((key, comment))
}

/// Hand a key file to the agent, asking for its passphrase.
pub async fn agent_add(path: &Path, ask: &Prompter) -> Result<()> {
    let (key, _) = read(path, ask).await?;
    agent().await?.add_identity(&key, &[]).await.map_err(|e| anyhow!("the agent did not take the key: {e}"))
}

pub async fn agent_remove(path: &Path) -> Result<()> {
    let public = std::fs::read_to_string(public_path(path)).ok().and_then(|t| PublicKey::from_openssh(t.trim()).ok());
    let public = public.or_else(|| KeyFile::open(path).ok().flatten().and_then(|f| f.public)).with_context(|| format!("no public key for {}", path.display()))?;
    agent().await?.remove_identity(&public).await.map_err(|e| anyhow!("the agent did not remove the key: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_and_passphrases() {
        let dir = std::env::temp_dir().join(format!("shellship-keys-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (kind, name) in [(Kind::Ed25519, "ssh-ed25519"), (Kind::Ecdsa, "ecdsa-sha2-nistp256")] {
            let path = dir.join(name);
            let key = new_key(kind, "me@here").unwrap();
            save_pair(&key, &path, "one").unwrap();
            assert!(save_pair(&key, &path, "one").is_err(), "never over an existing file");
            let public = std::fs::read_to_string(dir.join(format!("{name}.pub"))).unwrap();
            assert!(public.starts_with(&format!("{name} AAAA")) && public.ends_with(" me@here\n"), "{public}");
            let read = || std::fs::read_to_string(&path).unwrap();
            assert!(is_encrypted(&read()) && from_text(&read(), "two").is_err());
            assert!(change_passphrase(&path, "two", "x").is_err());
            change_passphrase(&path, "one", "two").unwrap();
            assert_eq!(from_text(&read(), "two").unwrap().comment().to_string(), "me@here");
            change_passphrase(&path, "two", "").unwrap();
            assert!(!is_encrypted(&read()));
            assert_eq!(from_text(&read(), "").unwrap().public_key(), key.public_key());
            assert!(!crate::os::others_read(&path));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
