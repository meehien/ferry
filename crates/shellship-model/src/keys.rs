//! SSH keys, the agent and known_hosts: reading them (fingerprints computed
//! here, as OpenSSH prints them) and changing them. OpenSSH's own tools
//! (ssh-keygen, ssh-add) do that where they are installed, and ShellShip's
//! built-in SSH elsewhere; the files have the same format either way.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use shellship_core::native::keys as native;
use shellship_core::native::prompt::Prompter;

use crate::util::tool;

fn has(tool: &str) -> bool {
    crate::util::find_program(tool).is_some()
}

// ---- base64 and SHA-256 (small, so no dependencies) -------------------------------------

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.bytes().filter(|c| !c.is_ascii_whitespace()) {
        if c == b'=' {
            break;
        }
        let v = B64.iter().position(|&b| b == c)? as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

/// Unpadded, as in OpenSSH fingerprints.
pub fn b64_encode(data: &[u8]) -> String {
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |a, (i, &b)| a | (b as u32) << (16 - 8 * i));
        for i in 0..=chunk.len() {
            out.push(B64[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend(((data.len() as u64) * 8).to_be_bytes());
    for block in msg.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([block[4 * i], block[4 * i + 1], block[4 * i + 2], block[4 * i + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7].wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v = [t1.wrapping_add(t2), v[0], v[1], v[2], v[3].wrapping_add(t1), v[4], v[5], v[6]];
        }
        for i in 0..8 {
            h[i] = h[i].wrapping_add(v[i]);
        }
    }
    let mut out = [0u8; 32];
    for (i, x) in h.iter().enumerate() {
        out[4 * i..4 * i + 4].copy_from_slice(&x.to_be_bytes());
    }
    out
}

/// "SHA256:…" for a key blob.
pub fn fingerprint(blob: &[u8]) -> String {
    format!("SHA256:{}", b64_encode(&sha256(blob)))
}

/// Human name for an OpenSSH key type.
pub fn type_label(t: &str) -> &str {
    match t {
        "ssh-ed25519" => "ED25519",
        "sk-ssh-ed25519@openssh.com" => "ED25519-SK",
        "ssh-rsa" => "RSA",
        "ecdsa-sha2-nistp256" => "ECDSA-256",
        "ecdsa-sha2-nistp384" => "ECDSA-384",
        "ecdsa-sha2-nistp521" => "ECDSA-521",
        "sk-ecdsa-sha2-nistp256@openssh.com" => "ECDSA-SK",
        "ssh-dss" => "DSA",
        t => t,
    }
}

// ---- your keys ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct Key {
    /// The private key's file (may be missing: only the .pub is there).
    pub private: PathBuf,
    pub public_line: String,
    pub kind: String,
    pub comment: String,
    pub fingerprint: String,
    /// None when the private key is missing or unreadable.
    pub encrypted: Option<bool>,
    /// Under the master password of ShellShip's key store.
    pub in_store: bool,
    /// One of ShellShip's own keys, in the key store's folder.
    pub own: bool,
}

impl Key {
    /// One of ShellShip's own, from its public line. `in_store`: the key store is on.
    pub(crate) fn own(private: PathBuf, line: &str, in_store: bool) -> Option<Key> {
        let (kind, blob, comment) = parse_public(line)?;
        let encrypted = if in_store { None } else { read_encrypted(&private) };
        Some(Key { private, public_line: line.trim().into(), fingerprint: fingerprint(&blob), kind, comment, encrypted, in_store, own: true })
    }

    /// Its files that are there.
    pub fn files(&self) -> Vec<PathBuf> {
        [self.private.clone(), native::public_path(&self.private)].into_iter().filter(|p| p.exists()).collect()
    }

    /// The private key is there, so that a connection can use it.
    pub fn is_usable(&self) -> bool {
        self.in_store || self.encrypted.is_some() || self.private.exists()
    }

    /// What protects it, in the list of keys.
    pub fn protection(&self) -> &'static str {
        match self.encrypted {
            Some(true) => "Passphrase",
            Some(false) => "No passphrase",
            None if self.in_store => "Master password",
            None => "Public key only",
        }
    }

    /// Distinct among [`all_keys`]: the path, or the fingerprint in the store.
    pub fn id(&self) -> String {
        if self.in_store { self.fingerprint.clone() } else { self.private.display().to_string() }
    }

    pub fn name(&self) -> String {
        self.private.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }
}

pub fn ssh_dir() -> PathBuf {
    shellship_core::os::home().join(".ssh")
}

/// Parse "type base64 comment".
pub fn parse_public(line: &str) -> Option<(String, Vec<u8>, String)> {
    let mut parts = line.split_whitespace();
    let kind = parts.next()?.to_string();
    let blob = b64_decode(parts.next()?)?;
    // It is shown, and it can come from someone else.
    let comment = parts.collect::<Vec<_>>().join(" ").replace(char::is_control, "");
    Some((kind, blob, comment))
}

/// Is a private key file passphrase-protected?
pub fn private_encrypted(text: &str) -> Option<bool> {
    if text.contains("BEGIN OPENSSH PRIVATE KEY") {
        let body: String = text.lines().filter(|l| !l.starts_with("-----")).collect();
        let data = b64_decode(&body)?;
        let rest = data.strip_prefix(b"openssh-key-v1\0")?;
        let len = u32::from_be_bytes(rest.get(..4)?.try_into().ok()?) as usize;
        let cipher = rest.get(4..4 + len)?;
        return Some(cipher != b"none");
    }
    if text.contains("PRIVATE KEY-----") {
        return Some(text.contains("ENCRYPTED"));
    }
    None
}

fn read_encrypted(private: &Path) -> Option<bool> {
    std::fs::read_to_string(private).ok().and_then(|t| private_encrypted(&t))
}

/// Key pairs in ~/.ssh (every *.pub, with its private key if present).
pub fn list_keys() -> Vec<Key> {
    let dir = ssh_dir();
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(&dir) else { return out };
    let mut pubs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "pub")).collect();
    pubs.sort();
    for p in pubs {
        let Ok(text) = std::fs::read_to_string(&p) else { continue };
        let Some(line) = text.lines().find(|l| !l.trim().is_empty()) else { continue };
        let Some((kind, blob, comment)) = parse_public(line) else { continue };
        // Certificates (*-cert.pub) belong to a key; skip them in the list.
        if kind.contains("-cert-v01@") {
            continue;
        }
        let private = p.with_extension("");
        let encrypted = read_encrypted(&private);
        out.push(Key { private, public_line: line.trim().to_string(), fingerprint: fingerprint(&blob), kind, comment, encrypted, in_store: false, own: false });
    }
    out
}

/// For the key of a connection: the path as it is kept there ("": any of them), and the name.
pub fn choices() -> Vec<(String, String)> {
    let any = (String::new(), "Any of Your Keys".to_string());
    std::iter::once(any).chain(all_keys().into_iter().filter(Key::is_usable).map(|k| (crate::places::shorten(&k.private), k.name()))).collect()
}

/// ShellShip's own keys, then those in ~/.ssh.
pub fn all_keys() -> Vec<Key> {
    let mut all = crate::keystore::list();
    all.extend(list_keys());
    all
}

// ---- the agent ------------------------------------------------------------------------------

/// Does OpenSSH's own program talk to the agent? On Windows it can be PuTTY's.
fn agent_program() -> bool {
    cfg!(unix) && has("ssh-add")
}

/// Fingerprints loaded in ssh-agent; None when no agent is reachable.
pub fn agent_fingerprints() -> Option<Vec<String>> {
    shellship_core::os::usual_agent()?;
    if !agent_program() {
        return crate::rt::block_on(native::agent_fingerprints());
    }
    let out = tool("ssh-add").arg("-l").arg("-E").arg("sha256").stdin(Stdio::null()).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    // Exit status 1 with "The agent has no identities." is an empty agent.
    if !out.status.success() && out.status.code() != Some(1) {
        return None;
    }
    Some(text.lines().filter_map(|l| l.split_whitespace().nth(1)).filter(|f| f.starts_with("SHA256:")).map(String::from).collect())
}

fn run(cmd: &mut Command) -> Result<String, String> {
    let out = cmd.stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() { format!("failed ({})", out.status) } else { err })
    }
}

/// Add a key to the agent; a passphrase is asked through ShellShip's askpass dialog.
pub fn agent_add(key: &Path) -> Result<(), String> {
    if !agent_program() {
        let (key, ask) = (key.to_path_buf(), Prompter { env: crate::askpass::env("ssh-agent"), silent: false });
        return crate::rt::block_on(async move { native::agent_add(&key, &ask).await }).map_err(|e| format!("{e:#}"));
    }
    let mut cmd = tool("ssh-add");
    cmd.arg("--").arg(key).envs(crate::askpass::env("ssh-agent"));
    run(&mut cmd).map(|_| ())
}

pub fn agent_remove(key: &Path) -> Result<(), String> {
    if !agent_program() {
        let key = key.to_path_buf();
        return crate::rt::block_on(async move { native::agent_remove(&key).await }).map_err(|e| format!("{e:#}"));
    }
    // ssh-add -d wants the public key next to the private one.
    run(tool("ssh-add").arg("-d").arg("--").arg(key)).map(|_| ())
}

// ---- generating and changing keys ---------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KeyType {
    Ed25519,
    Ed25519Sk,
    Rsa4096,
    Ecdsa,
}

impl KeyType {
    pub const ALL: [KeyType; 4] = [KeyType::Ed25519, KeyType::Ed25519Sk, KeyType::Rsa4096, KeyType::Ecdsa];
    pub fn label(self) -> &'static str {
        match self {
            KeyType::Ed25519 => "Ed25519 (recommended)",
            KeyType::Ed25519Sk => "Ed25519 on a security key (FIDO2)",
            KeyType::Rsa4096 => "RSA 4096 (for old servers)",
            KeyType::Ecdsa => "ECDSA P-256",
        }
    }
    pub fn file(self) -> &'static str {
        match self {
            KeyType::Ed25519 => "id_ed25519",
            KeyType::Ed25519Sk => "id_ed25519_sk",
            KeyType::Rsa4096 => "id_rsa",
            KeyType::Ecdsa => "id_ecdsa",
        }
    }
    /// None: OpenSSH has to make it.
    pub(crate) fn native(self) -> Option<native::Kind> {
        match self {
            KeyType::Ed25519 => Some(native::Kind::Ed25519),
            KeyType::Rsa4096 => Some(native::Kind::Rsa),
            KeyType::Ecdsa => Some(native::Kind::Ecdsa),
            KeyType::Ed25519Sk => None,
        }
    }
}

/// Create a key pair. An empty passphrase leaves it unencrypted.
pub fn generate(kind: KeyType, path: &Path, comment: &str, passphrase: &str) -> Result<(), String> {
    if path.exists() {
        return Err(format!("{} already exists", path.display()));
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let _ = shellship_core::os::set_mode(dir, 0o700);
    }
    // Not with ssh-keygen: it takes a passphrase only as an argument, which
    // every user of the computer can read, or by asking again.
    if let Some(kind) = kind.native() {
        return native::new_key(kind, comment).and_then(|k| native::save_pair(&k, path, passphrase)).map_err(|e| format!("{e:#}"));
    }
    if !has("ssh-keygen") {
        return Err("Keys on a security key need OpenSSH (ssh-keygen)".into());
    }
    let mut cmd = tool("ssh-keygen");
    cmd.args(["-t", "ed25519-sk", "-q", "-f"]).arg(path).arg("-C").arg(comment).args(["-N", ""]);
    // It asks for a touch (and maybe a PIN) through askpass.
    cmd.envs(crate::askpass::env("security key"));
    run(&mut cmd)?;
    // The file only refers to the key in the device.
    if !passphrase.is_empty()
        && let Err(e) = native::change_passphrase(path, "", passphrase)
    {
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_file(native::public_path(path));
        return Err(format!("The passphrase could not be set: {e:#}"));
    }
    Ok(())
}

/// Change (or add, or remove with an empty new one) a key's passphrase.
pub fn change_passphrase(key: &Path, old: &str, new: &str) -> Result<(), String> {
    if !native::knows(key) && has("ssh-keygen") {
        // ssh-keygen asks for both itself, see `generate`.
        return run(tool("ssh-keygen").args(["-p", "-q", "-f"]).arg(key).envs(crate::askpass::env("ssh-keygen"))).map(|_| ());
    }
    native::change_passphrase(key, old, new).map_err(|e| format!("{e:#}"))
}

// ---- installing a key on a server ---------------------------------------------------------

/// The shell commands that add `line` to ~/.ssh/authorized_keys once, with
/// the permissions sshd insists on (what ssh-copy-id does).
pub fn install_command(line: &str) -> String {
    let q = shellship_core::ssh::shell_quote(line.trim());
    format!(
        "umask 077; mkdir -p ~/.ssh && touch ~/.ssh/authorized_keys && chmod 700 ~/.ssh && chmod 600 ~/.ssh/authorized_keys && \
         (grep -qxF {q} ~/.ssh/authorized_keys || printf '%s\\n' {q} >> ~/.ssh/authorized_keys) && echo shellship-key-ok"
    )
}

/// `authorized_keys` with this key added, None if it is there. Other lines
/// stay as they are, in any encoding.
fn with_line(mut text: Vec<u8>, line: &str) -> Option<Vec<u8>> {
    let line = line.trim().as_bytes();
    if text.split(|&b| b == b'\n').any(|l| l.trim_ascii() == line) {
        return None;
    }
    if !text.is_empty() && !text.ends_with(b"\n") {
        text.push(b'\n');
    }
    text.extend_from_slice(line);
    text.push(b'\n');
    Some(text)
}

// ---- known_hosts ------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct KnownHost {
    /// 1-based line in the file.
    pub line: usize,
    /// Host patterns, or None when hashed.
    pub hosts: Option<String>,
    pub marker: Option<String>,
    pub kind: String,
    pub fingerprint: String,
}

pub fn known_hosts_file() -> PathBuf {
    ssh_dir().join("known_hosts")
}

pub fn parse_known_hosts(text: &str) -> Vec<KnownHost> {
    let mut out = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let l = raw.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let mut parts = l.split_whitespace();
        let mut first = parts.next().unwrap_or_default();
        let marker = if first.starts_with('@') {
            let m = first.to_string();
            first = parts.next().unwrap_or_default();
            Some(m)
        } else {
            None
        };
        let (Some(kind), Some(b64)) = (parts.next(), parts.next()) else { continue };
        let Some(blob) = b64_decode(b64) else { continue };
        out.push(KnownHost {
            line: i + 1,
            hosts: (!first.starts_with("|1|")).then(|| first.to_string()),
            marker,
            kind: kind.to_string(),
            fingerprint: fingerprint(&blob),
        });
    }
    out
}

/// Remove the given 1-based lines (rewritten atomically, with a .old backup as ssh-keygen -R does).
pub fn remove_known_host_lines(file: &Path, lines: &[usize]) -> Result<(), String> {
    let text = std::fs::read_to_string(file).map_err(|e| e.to_string())?;
    let kept: String = text.lines().enumerate().filter(|(i, _)| !lines.contains(&(i + 1))).map(|(_, l)| format!("{l}\n")).collect();
    let _ = std::fs::copy(file, file.with_extension("old"));
    let tmp = file.with_extension("shellship-tmp");
    std::fs::write(&tmp, kept).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, file).map_err(|e| e.to_string())
}

/// Forget a host's keys in every known_hosts file ssh uses for it.
pub fn forget_host(host: &str, port: u16, files: &[PathBuf]) -> Result<(), String> {
    use shellship_core::native::known_hosts::{forget, name_with_port};
    let name = name_with_port(host, port);
    let errors: Vec<String> = files.iter().filter_map(|f| forget(f, &name).err().map(|e| format!("{}: {e}", f.display()))).collect();
    if errors.is_empty() { Ok(()) } else { Err(errors.join("; ")) }
}

/// Append the public key to the server's authorized_keys (like ssh-copy-id).
pub async fn install(server: &crate::vfs::Server, key: &Key) -> Result<(), String> {
    let conn = crate::conn::get(server).await?;
    let line = key.public_line.clone();
    let cmd = install_command(&line);
    let c = conn.clone();
    let shell = crate::rt::run(async move { c.master.exec(&cmd).await }).await;
    if let Ok(out) = &shell
        && String::from_utf8_lossy(out).contains("shellship-key-ok") {
            return Ok(());
        }
    // No shell (SFTP-only account): edit the file over SFTP.
    let o = shellship_core::transfer::Options { preserve: false, temporary: crate::options::on_server(Some(server), "temporary-names"), ..Default::default() };
    crate::rt::run(async move {
        let s = &conn.session;
        let _ = s.mkdir(".ssh").await;
        let path = ".ssh/authorized_keys";
        let dir = shellship_core::private::new_temp_dir("shellship-ak")?;
        let tmp = dir.join("authorized_keys");
        let pool = shellship_core::transfer::Pool::open(conn.master.clone(), 1).await?;
        let progress = std::sync::Arc::new(shellship_core::transfer::Progress::default());
        let text = match shellship_core::transfer::get_file(&pool, path, &tmp, &Default::default(), &progress).await {
            Ok(_) => std::fs::read(&tmp)?,
            Err(e) if shellship_core::transfer::is_not_found(&e) => Vec::new(),
            // With anything else the keys that are there would be replaced.
            Err(e) => return Err(e.context("reading authorized_keys")),
        };
        if let Some(text) = with_line(text, &line) {
            std::fs::write(&tmp, &text)?;
            // On Windows the server's file gets the usual mode of a new one.
            #[cfg(unix)]
            shellship_core::os::set_mode(&tmp, 0o600)?;
            shellship_core::transfer::put_file(&pool, &tmp, path, &o, &progress).await?;
        }
        let _ = std::fs::remove_dir_all(&dir);
        anyhow::Ok(())
    })
    .await
    .map_err(|e| format!("{e:#}{}", shell.err().map(|s| format!(" (shell: {s:#})")).unwrap_or_default()))
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_already_there_stay() {
        // A comment in Latin-1, and no line break at the end.
        let old = b"ssh-rsa AAAA caf\xe9\nssh-ed25519 BBBB b".to_vec();
        assert_eq!(with_line(old.clone(), "ssh-ed25519 CCCC c\n").unwrap(), [&old[..], b"\nssh-ed25519 CCCC c\n"].concat());
        assert_eq!(with_line(old, "ssh-ed25519 BBBB b"), None);
        assert_eq!(with_line(Vec::new(), "ssh-ed25519 CCCC c").unwrap(), b"ssh-ed25519 CCCC c\n");
    }

    #[test]
    fn a_comment_has_no_control_characters() {
        assert_eq!(parse_public("ssh-ed25519 AAAA me\u{1f}1\u{1e} \u{1b}[2Jat work").unwrap().2, "me1 [2Jat work");
    }

    #[test]
    fn passphrases_without_arguments() {
        let dir = shellship_core::private::new_temp_dir("shellship-pass").unwrap();
        for kind in [KeyType::Ed25519, KeyType::Rsa4096, KeyType::Ecdsa] {
            let path = dir.join(kind.file());
            generate(kind, &path, "a comment", "first").unwrap();
            assert!(generate(kind, &path, "", "").is_err());
            let opens = |pass: &str| native::from_text(&std::fs::read_to_string(&path).unwrap(), pass);
            assert!(opens("first").is_ok() && opens("").is_err());
            assert!(change_passphrase(&path, "wrong", "second").is_err());
            change_passphrase(&path, "first", "second").unwrap();
            assert!(opens("second").is_ok() && opens("first").is_err());
            change_passphrase(&path, "second", "").unwrap();
            assert_eq!(opens("").unwrap().comment().to_string(), "a comment");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn sha256_vectors() {
        assert_eq!(hex(&sha256(b"")), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(hex(&sha256(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let long = vec![b'a'; 1000];
        assert_eq!(hex(&sha256(&long)), "41edece42d63e8d9bf515a9ba6932e1c20cbc9f5a5d134645adb5db1b9737ea3");
    }

    #[test]
    fn base64_round_trip() {
        for s in [&b""[..], b"f", b"fo", b"foo", b"foob", b"fooba", b"foobar"] {
            let mut padded = b64_encode(s);
            while padded.len() % 4 != 0 {
                padded.push('=');
            }
            assert_eq!(b64_decode(&padded).unwrap(), s);
        }
        assert_eq!(b64_encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(b64_encode(b"fo"), "Zm8");
    }

    #[test]
    fn known_hosts_parsing() {
        let t = "# c\n[127.0.0.1]:2224 ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl\n|1|abc=|def= ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl\n@cert-authority *.x ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl\n";
        let k = parse_known_hosts(t);
        assert_eq!(k.len(), 3);
        assert_eq!(k[0].line, 2);
        assert_eq!(k[0].hosts.as_deref(), Some("[127.0.0.1]:2224"));
        assert!(k[1].hosts.is_none());
        assert_eq!(k[2].marker.as_deref(), Some("@cert-authority"));
        assert!(k[0].fingerprint.starts_with("SHA256:"));
    }

    #[test]
    fn install_is_idempotent_shell() {
        let c = install_command("ssh-ed25519 AAAA me@x\n");
        assert!(c.contains("grep -qxF 'ssh-ed25519 AAAA me@x'"));
        assert!(c.ends_with("echo shellship-key-ok"));
    }
}
