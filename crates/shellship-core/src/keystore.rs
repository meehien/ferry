//! ShellShip's own key store: private keys in one file, encrypted under a master
//! password. Optional; the files in `~/.ssh` need none of this.
//!
//! The file is text:
//!
//! ```text
//! SHELLSHIP KEY STORE 1
//! kdf argon2id <memory in KiB> <passes> <lanes> <salt>
//! key ssh-ed25519 AAAA… comment        (one line per key: its public half)
//! nonce <nonce>
//! data <the private keys in OpenSSH's format, encrypted>
//! ```
//!
//! Argon2id (RFC 9106) makes the key for AES-256-GCM from the password. The
//! lines above `data` are authenticated with it, so nobody can swap a public
//! key unnoticed. They stay readable so that a server can be asked whether it
//! takes a key before the user has to type the password.

use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes256Gcm, KeyInit};
use anyhow::{Context, Result, anyhow, bail};
use argon2::{Algorithm as Argon, Argon2, Params, Version};
use data_encoding::BASE64;
use russh::keys::ssh_key::LineEnding;
use russh::keys::signature::Signer;
use russh::keys::ssh_key::Signature;
use russh::keys::{HashAlg, PrivateKey, PublicKey};
use zeroize::Zeroizing;

const MAGIC: &str = "SHELLSHIP KEY STORE 1";
const END: &str = "-----END OPENSSH PRIVATE KEY-----";

/// Argon2's cost: 256 MiB, three passes.
const COST: Cost = Cost { memory: 256 * 1024, passes: 3, lanes: 1 };

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cost {
    memory: u32,
    passes: u32,
    lanes: u32,
}

#[derive(Clone)]
struct Kdf {
    cost: Cost,
    salt: [u8; 16],
}

impl Kdf {
    fn new(cost: Cost) -> Kdf {
        Kdf { cost, salt: rand::random() }
    }

    fn derive(&self, password: &str) -> Result<Zeroizing<[u8; 32]>> {
        let p = Params::new(self.cost.memory, self.cost.passes, self.cost.lanes, Some(32)).map_err(|e| anyhow!("Argon2: {e}"))?;
        let mut key = Zeroizing::new([0u8; 32]);
        Argon2::new(Argon::Argon2id, Version::V0x13, p).hash_password_into(password.as_bytes(), &self.salt, &mut *key).map_err(|e| anyhow!("Argon2: {e}"))?;
        Ok(key)
    }

    fn line(&self) -> String {
        format!("kdf argon2id {} {} {} {}\n", self.cost.memory, self.cost.passes, self.cost.lanes, BASE64.encode(&self.salt))
    }
}

/// The file, as far as it can be read without the password.
struct File {
    kdf: Kdf,
    public: Vec<PublicKey>,
    nonce: [u8; 12],
    /// Everything above the `data` line.
    head: String,
    data: Vec<u8>,
}

fn parse(text: &str) -> Result<File> {
    let at = text.find("\ndata ").context("it has no data")? + 1;
    let (head, data) = text.split_at(at);
    let mut lines = head.lines();
    match lines.next() {
        Some(MAGIC) => {}
        Some(l) if l.starts_with("SHELLSHIP KEY STORE ") => bail!("it was made by a newer version of ShellShip"),
        _ => bail!("it is not a key store"),
    }
    let (mut kdf, mut nonce, mut public) = (None, None, Vec::new());
    for l in lines {
        let (word, rest) = l.split_once(' ').unwrap_or((l, ""));
        match word {
            "kdf" => {
                let f: Vec<&str> = rest.split(' ').collect();
                let [name, memory, passes, lanes, salt] = f[..] else { bail!("bad kdf line") };
                if name != "argon2id" {
                    bail!("it was made by a newer version of ShellShip");
                }
                let cost = Cost { memory: memory.parse()?, passes: passes.parse()?, lanes: lanes.parse()? };
                // A damaged file must not take all memory, or a day.
                if cost.memory > 4 * 1024 * 1024 || cost.passes > 100 || cost.lanes > 64 {
                    bail!("bad kdf line");
                }
                let salt = BASE64.decode(salt.as_bytes())?.try_into().map_err(|_| anyhow!("bad kdf line"))?;
                kdf = Some(Kdf { cost, salt });
            }
            "key" => public.push(PublicKey::from_openssh(rest)?),
            "nonce" => nonce = Some(BASE64.decode(rest.as_bytes())?.try_into().map_err(|_| anyhow!("bad nonce"))?),
            _ => bail!("it was made by a newer version of ShellShip"),
        }
    }
    Ok(File {
        kdf: kdf.context("it has no kdf line")?,
        public,
        nonce: nonce.context("it has no nonce")?,
        head: head.to_string(),
        data: BASE64.decode(data["data ".len()..].trim_end().as_bytes())?,
    })
}

/// None: a wrong password (or the file was changed).
fn decrypt(f: &File, secret: &[u8; 32]) -> Result<Option<Vec<Arc<PrivateKey>>>> {
    let cipher = Aes256Gcm::new(secret.into());
    let Ok(plain) = cipher.decrypt(&f.nonce.into(), Payload { msg: &f.data, aad: f.head.as_bytes() }) else { return Ok(None) };
    let plain = Zeroizing::new(plain);
    let text = std::str::from_utf8(&plain)?;
    let keys = text.split_inclusive(END).filter(|t| t.contains(END)).map(|t| Ok(Arc::new(PrivateKey::from_openssh(t.trim_start())?)));
    Ok(Some(keys.collect::<Result<_>>()?))
}

fn encrypt(keys: &[Arc<PrivateKey>], kdf: &Kdf, secret: &[u8; 32]) -> Result<String> {
    let mut head = format!("{MAGIC}\n{}", kdf.line());
    // Reserved in advance, so that no copy of a key stays behind in freed memory.
    let mut plain = Zeroizing::new(String::with_capacity(keys.len() * 16 * 1024));
    for k in keys {
        head.push_str(&format!("key {}\n", k.public_key().to_openssh()?));
        plain.push_str(&k.to_openssh(LineEnding::LF)?);
    }
    let nonce: [u8; 12] = rand::random();
    head.push_str(&format!("nonce {}\n", BASE64.encode(&nonce)));
    let data = Aes256Gcm::new(secret.into()).encrypt(&nonce.into(), Payload { msg: plain.as_bytes(), aad: head.as_bytes() }).map_err(|_| anyhow!("encryption failed"))?;
    Ok(format!("{head}data {}\n", BASE64.encode(&data)))
}

pub fn fingerprint(key: &PublicKey) -> String {
    key.fingerprint(HashAlg::Sha256).to_string()
}

/// The unlocked store.
struct Open {
    kdf: Kdf,
    secret: Zeroizing<[u8; 32]>,
    keys: Vec<Arc<PrivateKey>>,
    /// The file this was read from, to notice changes by another program.
    text: String,
}

pub struct Store {
    path: PathBuf,
    cost: Cost,
    open: Mutex<Option<Open>>,
}

impl Store {
    pub fn new(path: PathBuf) -> Store {
        Store { path, cost: COST, open: Mutex::new(None) }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn exists(&self) -> bool {
        self.path.exists()
    }

    pub fn is_unlocked(&self) -> bool {
        self.open.lock().unwrap().is_some()
    }

    fn read(&self) -> Result<String> {
        std::fs::read_to_string(&self.path).with_context(|| format!("reading {}", self.path.display()))
    }

    fn parse(&self, text: &str) -> Result<File> {
        parse(text).with_context(|| format!("The key store {} can't be used", self.path.display()))
    }

    /// The public halves; the store may be locked.
    pub fn list(&self) -> Result<Vec<PublicKey>> {
        if let Some(o) = &*self.open.lock().unwrap() {
            return Ok(o.keys.iter().map(|k| k.public_key().clone()).collect());
        }
        if !self.exists() {
            return Ok(Vec::new());
        }
        Ok(self.parse(&self.read()?)?.public)
    }

    /// Start an empty store, and leave it unlocked.
    pub fn create(&self, password: &str) -> Result<()> {
        if password.is_empty() {
            bail!("The master password is empty");
        }
        let kdf = Kdf::new(self.cost);
        let secret = kdf.derive(password)?;
        let mut open = self.open.lock().unwrap();
        let text = encrypt(&[], &kdf, &secret)?;
        if let Some(dir) = self.path.parent() {
            std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        }
        // Never over an existing store.
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&self.path).with_context(|| format!("creating {}", self.path.display()))?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        *open = Some(Open { kdf, secret, keys: Vec::new(), text });
        Ok(())
    }

    /// False: a wrong password. Takes a moment, by design.
    pub fn unlock(&self, password: &str) -> Result<bool> {
        let text = self.read()?;
        let f = self.parse(&text)?;
        let secret = f.kdf.derive(password)?;
        let Some(keys) = decrypt(&f, &secret)? else { return Ok(false) };
        *self.open.lock().unwrap() = Some(Open { kdf: f.kdf, secret, keys, text });
        Ok(true)
    }

    /// Forget the keys and the password.
    pub fn lock(&self) {
        *self.open.lock().unwrap() = None;
    }

    /// The private key that belongs to `key`; None: not in the store, or locked.
    pub fn find(&self, key: &PublicKey) -> Option<Arc<PrivateKey>> {
        self.open.lock().unwrap().as_ref()?.keys.iter().find(|k| k.public_key().key_data() == key.key_data()).cloned()
    }

    pub fn by_fingerprint(&self, f: &str) -> Option<Arc<PrivateKey>> {
        self.open.lock().unwrap().as_ref()?.keys.iter().find(|k| fingerprint(k.public_key()) == f).cloned()
    }

    fn change(&self, f: impl FnOnce(&mut Vec<Arc<PrivateKey>>) -> Result<()>) -> Result<()> {
        let mut guard = self.open.lock().unwrap();
        let open = guard.as_mut().context("The key store is locked")?;
        let mut keys = open.keys.clone();
        f(&mut keys)?;
        let text = encrypt(&keys, &open.kdf, &open.secret)?;
        self.replace(&open.text, &text)?;
        open.keys = keys;
        open.text = text;
        Ok(())
    }

    /// Write the file whole: after a crash it is the old one or the new one.
    fn replace(&self, old: &str, new: &str) -> Result<()> {
        if self.read()? != old {
            bail!("Another program changed the key store. Lock and unlock it, then try again");
        }
        let path = self.path.canonicalize()?;
        let tmp = path.with_extension("new");
        let _ = std::fs::remove_file(&tmp);
        let written = (|| {
            let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
            f.write_all(new.as_bytes())?;
            f.sync_all()?;
            std::fs::rename(&tmp, &path)?;
            // The rename itself has to reach the disk as well.
            std::fs::File::open(path.parent().unwrap_or(Path::new("/")))?.sync_all()
        })();
        written.inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        }).with_context(|| format!("writing {}", path.display()))
    }

    pub fn add(&self, mut key: PrivateKey, comment: &str) -> Result<()> {
        if key.is_encrypted() {
            bail!("The key is still encrypted");
        }
        // Not one on a security key, or of a type too old to use.
        if Signer::<Signature>::try_sign(&key, b"").is_err() {
            bail!("{} keys can't be kept in the key store", key.algorithm().as_str());
        }
        key.set_comment(clean(comment));
        self.change(|keys| {
            if keys.iter().any(|k| k.public_key().key_data() == key.public_key().key_data()) {
                bail!("The key is already in the key store");
            }
            keys.push(Arc::new(key));
            Ok(())
        })
    }

    pub fn remove(&self, f: &str) -> Result<()> {
        self.change(|keys| {
            let n = keys.len();
            keys.retain(|k| fingerprint(k.public_key()) != f);
            if keys.len() == n {
                bail!("The key is not in the key store");
            }
            Ok(())
        })
    }

    /// False: `old` is wrong.
    pub fn change_password(&self, old: &str, new: &str) -> Result<bool> {
        if new.is_empty() {
            bail!("The master password is empty");
        }
        if !self.unlock(old)? {
            return Ok(false);
        }
        let kdf = Kdf::new(self.cost);
        let secret = kdf.derive(new)?;
        let mut guard = self.open.lock().unwrap();
        let open = guard.as_mut().context("The key store is locked")?;
        let text = encrypt(&open.keys, &kdf, &secret)?;
        self.replace(&open.text, &text)?;
        *open = Open { kdf, secret, keys: std::mem::take(&mut open.keys), text };
        Ok(true)
    }
}

/// One line of text.
fn clean(comment: &str) -> String {
    comment.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().trim().to_string()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::native::keys::{Kind, new_key};

    /// A store that opens fast.
    pub(crate) fn store(name: &str) -> Store {
        let dir = std::env::temp_dir().join(format!("shellship-store-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Store { cost: Cost { memory: 64, passes: 1, lanes: 1 }, ..Store::new(dir.join("sub/keys")) }
    }

    fn gone(s: &Store) {
        std::fs::remove_dir_all(s.path().parent().unwrap().parent().unwrap()).unwrap();
    }

    #[test]
    fn keys_survive_and_stay_secret() {
        let s = store("life");
        assert!(!s.exists() && s.list().unwrap().is_empty() && s.unlock("x").is_err());
        assert!(s.create("").is_err());
        s.create("one").unwrap();
        assert!(s.create("two").is_err(), "never over an existing store");
        let (a, b) = (new_key(Kind::Ed25519, "").unwrap(), new_key(Kind::Ecdsa, "").unwrap());
        s.add(a.clone(), "me@here\nkey x").unwrap();
        s.add(b.clone(), "ünï").unwrap();
        assert!(s.add(a.clone(), "again").is_err());

        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(s.path()).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::metadata(s.path().parent().unwrap()).unwrap().permissions().mode() & 0o777, 0o700);
        assert!(!s.read().unwrap().contains("PRIVATE"));

        s.lock();
        assert!(!s.is_unlocked() && s.find(a.public_key()).is_none());
        assert!(s.add(a.clone(), "x").is_err() && s.remove("x").is_err());
        let names: Vec<String> = s.list().unwrap().iter().map(|k| k.comment().to_string()).collect();
        assert_eq!(names, ["me@here key x", "ünï"], "listed while locked");
        assert!(!s.unlock("two").unwrap() && !s.is_unlocked());
        assert!(s.unlock("one").unwrap());
        assert_eq!(s.find(a.public_key()).unwrap().key_data(), a.key_data());
        assert_eq!(s.find(b.public_key()).unwrap().key_data(), b.key_data());

        assert!(!s.change_password("two", "three").unwrap());
        assert!(s.change_password("one", "three").unwrap());
        s.remove(&fingerprint(a.public_key())).unwrap();
        s.lock();
        assert!(!s.unlock("one").unwrap() && s.unlock("three").unwrap());
        assert_eq!(s.list().unwrap().len(), 1);
        gone(&s);
    }

    #[test]
    fn changes_to_the_file_are_noticed() {
        let s = store("tamper");
        s.create("one").unwrap();
        s.add(new_key(Kind::Ed25519, "").unwrap(), "mine").unwrap();
        let good = s.read().unwrap();
        s.lock();
        let other = format!("key {}\n", new_key(Kind::Ed25519, "").unwrap().public_key().to_openssh().unwrap());
        for bad in [good.replacen("mine", "yours", 1), good.replacen("nonce ", &format!("{other}nonce "), 1)] {
            std::fs::write(s.path(), &bad).unwrap();
            assert!(!s.unlock("one").unwrap());
        }
        for bad in [good.replacen("STORE 1", "STORE 2", 1), good.replacen("argon2id 64", "argon2id 99999999", 1), good.replacen("data ", "", 1), String::new()] {
            std::fs::write(s.path(), &bad).unwrap();
            assert!(s.unlock("one").is_err() && s.list().is_err());
        }
        std::fs::write(s.path(), &good).unwrap();
        assert!(s.unlock("one").unwrap());

        // Two ShellShips: the second write must not undo the first.
        let t = Store { cost: s.cost, ..Store::new(s.path().into()) };
        assert!(t.unlock("one").unwrap());
        t.add(new_key(Kind::Ed25519, "").unwrap(), "theirs").unwrap();
        assert!(s.add(new_key(Kind::Ed25519, "").unwrap(), "ours").is_err());
        s.lock();
        assert_eq!(s.list().unwrap().len(), 2);
        gone(&s);
    }
}
