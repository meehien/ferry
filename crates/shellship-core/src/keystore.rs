//! ShellShip's own key store: a folder of private keys, all encrypted under one
//! master password. Optional; the other files in `~/.ssh` need none of this.
//!
//! The files are ordinary OpenSSH keys (`name` and `name.pub`) and the master
//! password is their passphrase, so `ssh -i`, `ssh-add` and `ssh-keygen` work
//! with them as well. A key that somebody else put here, or that got another
//! passphrase from `ssh-keygen -p`, is asked for by itself.
//!
//! `.master` is one more encrypted key, which is never offered to a server:
//! it tells whether a password is the right one while the store is empty.
//!
//! Without `.master` the folder is only a place for keys, each with its own
//! passphrase or none.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, anyhow, bail};
use russh::keys::signature::Signer;
use russh::keys::ssh_key::{Cipher, Kdf, LineEnding, Signature};
use russh::keys::{HashAlg, PrivateKey, PublicKey};
use zeroize::Zeroizing;

use crate::native::keys::{Kind, new_key, public_path};

const MASTER: &str = ".master";

/// bcrypt's cost, as of `ssh-keygen -a 100`: about a second for each guess.
const ROUNDS: u32 = 100;

pub fn fingerprint(key: &PublicKey) -> String {
    key.fingerprint(HashAlg::Sha256).to_string()
}

/// A key's files, as far as they can be read without the password.
#[derive(Clone, Debug)]
pub struct Entry {
    pub path: PathBuf,
    /// With the comment of the `.pub` file: the private one hides its own.
    pub public: PublicKey,
}

/// The unlocked store.
struct Open {
    password: Zeroizing<String>,
    /// The keys used so far, by fingerprint.
    keys: HashMap<String, Arc<PrivateKey>>,
}

pub struct Store {
    dir: Mutex<PathBuf>,
    rounds: u32,
    open: Mutex<Option<Open>>,
}

impl Store {
    pub fn new(dir: PathBuf) -> Store {
        Store { dir: Mutex::new(dir), rounds: ROUNDS, open: Mutex::new(None) }
    }

    pub fn dir(&self) -> PathBuf {
        self.dir.lock().unwrap().clone()
    }

    /// Keep the keys in another folder from now on, and take them there. If there is a store in it already, then that one
    /// is used and the old one stays where it is. The result is the folder: a new one inside `to` when that has other files,
    /// or when others can write to it.
    pub fn move_to(&self, to: &Path) -> Result<PathBuf> {
        let from = self.dir();
        let theirs = to.join(MASTER).exists();
        if theirs && crate::os::others_write(to) {
            bail!("Other users can write to {}", to.display());
        }
        // ShellShip's part of ssh's configuration stays in the usual folder.
        let others = |dir: &Path| anyhow::Ok(std::fs::read_dir(dir)?.flatten().any(|f| f.file_name() != "config"));
        let shared = !theirs && to.is_dir() && (crate::os::others_write(to) || others(to)?);
        let to = if shared && to != from { to.join("shellship-keys") } else { to.to_path_buf() };
        if to == from {
            return Ok(to);
        }
        let mine = self.list()?;
        if theirs || mine.is_empty() && !self.exists() {
            self.lock();
            *self.dir.lock().unwrap() = to.clone();
            return Ok(to);
        }
        // The last one makes it a store.
        let keys = mine.into_iter().flat_map(|e| [(e.path.clone(), 0o600), (public_path(&e.path), 0o644)]);
        let files: Vec<_> = keys.chain([(self.master(), 0o600)]).filter(|(p, _)| p.exists()).collect();
        let mut made = Vec::new();
        let copied = (|| {
            crate::os::make_private_dirs(&to).with_context(|| format!("creating {}", to.display()))?;
            for (path, mode) in &files {
                let text = Zeroizing::new(std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?);
                let new = to.join(path.file_name().context("no name")?);
                write_new(&new, &text, *mode)?;
                made.push(new);
            }
            anyhow::Ok(crate::os::sync_folder(&to)?)
        })();
        if copied.is_err() {
            for p in &made {
                let _ = std::fs::remove_file(p);
            }
        }
        copied?;
        *self.dir.lock().unwrap() = to.clone();
        for (path, _) in &files {
            let _ = std::fs::remove_file(path);
        }
        // Only if nothing else is in it.
        let _ = std::fs::remove_dir(&from);
        Ok(to)
    }

    fn master(&self) -> PathBuf {
        self.dir().join(MASTER)
    }

    pub fn exists(&self) -> bool {
        self.master().exists()
    }

    pub fn is_unlocked(&self) -> bool {
        self.open.lock().unwrap().is_some()
    }

    /// The keys, by file name; the store may be locked.
    pub fn list(&self) -> Result<Vec<Entry>> {
        let files = match std::fs::read_dir(self.dir()) {
            Ok(d) => d,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e).with_context(|| format!("reading {}", self.dir().display())),
        };
        let mut all: Vec<Entry> = files.flatten().filter(|f| !f.file_name().as_encoded_bytes().starts_with(b".")).filter_map(|f| entry(f.path())).collect();
        all.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(all)
    }

    fn entry(&self, f: &str) -> Result<Entry> {
        self.list()?.into_iter().find(|e| fingerprint(&e.public) == f).context("The key is not in the key store")
    }

    /// The text of a private key's file, encrypted under `password`.
    fn seal(&self, key: &PrivateKey, password: &str) -> Result<Zeroizing<String>> {
        let kdf = Kdf::Bcrypt { salt: rand::random::<[u8; 16]>().to_vec(), rounds: self.rounds };
        let sealed = key.encrypt_with(Cipher::Aes256Ctr, kdf, rand::random(), password)?;
        Ok(sealed.to_openssh(LineEnding::LF)?)
    }

    /// Start an empty store, and leave it unlocked.
    pub fn create(&self, password: &str) -> Result<()> {
        if password.is_empty() {
            bail!("The master password is empty");
        }
        let text = self.seal(&new_key(Kind::Ed25519, "")?, password)?;
        let mut open = self.open.lock().unwrap();
        crate::os::make_private_dirs(&self.dir())?;
        // Never over an existing store.
        write_new(&self.master(), &text, 0o600)?;
        *open = Some(Open { password: Zeroizing::new(password.into()), keys: HashMap::new() });
        drop(open);
        self.close_open_ones(password)
    }

    /// Keys that were here without a passphrase get the master password.
    fn close_open_ones(&self, password: &str) -> Result<()> {
        for e in self.list()? {
            let mut key = read(&e.path)?;
            if key.is_encrypted() {
                continue;
            }
            key.set_comment(e.public.comment().clone());
            let tmp = e.path.with_file_name(format!(".{}.new", e.path.file_name().unwrap_or_default().to_string_lossy()));
            let _ = std::fs::remove_file(&tmp);
            // A link stays one, and what it leads to is not ours.
            if std::fs::symlink_metadata(&e.path)?.is_symlink() {
                continue;
            }
            write_new(&tmp, &self.seal(&key, password)?, 0o600)?;
            std::fs::rename(&tmp, &e.path).with_context(|| format!("writing {}", e.path.display())).inspect_err(|_| {
                let _ = std::fs::remove_file(&tmp);
            })?;
        }
        Ok(())
    }

    /// False: a wrong password. Takes a moment, by design.
    pub fn unlock(&self, password: &str) -> Result<bool> {
        if read(&self.master())?.decrypt(password).is_err() {
            return Ok(false);
        }
        *self.open.lock().unwrap() = Some(Open { password: Zeroizing::new(password.into()), keys: HashMap::new() });
        Ok(true)
    }

    /// Forget the keys and the password.
    pub fn lock(&self) {
        *self.open.lock().unwrap() = None;
    }

    /// The private key of an entry. None: locked, or it has a passphrase of
    /// its own; [`Store::open_with`] takes that. The first time takes a moment.
    pub fn private(&self, e: &Entry) -> Result<Option<Arc<PrivateKey>>> {
        let f = fingerprint(&e.public);
        let password = match &*self.open.lock().unwrap() {
            Some(o) => match o.keys.get(&f) {
                Some(k) => return Ok(Some(k.clone())),
                None => o.password.clone(),
            },
            None => return Ok(None),
        };
        self.open_with(e, &password)
    }

    /// The same, with the key's own passphrase. None: a wrong one.
    pub fn open_with(&self, e: &Entry, passphrase: &str) -> Result<Option<Arc<PrivateKey>>> {
        let key = read(&e.path)?;
        let key = if key.is_encrypted() {
            match key.decrypt(passphrase) {
                Ok(k) => k,
                Err(_) => return Ok(None),
            }
        } else {
            key
        };
        let key = Arc::new(key);
        if let Some(o) = &mut *self.open.lock().unwrap() {
            o.keys.insert(fingerprint(&e.public), key.clone());
        }
        Ok(Some(key))
    }

    fn password(&self) -> Result<Zeroizing<String>> {
        Ok(self.open.lock().unwrap().as_ref().context("The key store is locked")?.password.clone())
    }

    /// Add a key, in a file named after `name` if that is free.
    pub fn add(&self, key: PrivateKey, comment: &str, name: &str) -> Result<PathBuf> {
        if key.is_encrypted() {
            bail!("The key is still encrypted");
        }
        // Not one on a security key, or of a type too old to use.
        if Signer::<Signature>::try_sign(&key, b"").is_err() {
            bail!("{} keys can't be kept in the key store", key.algorithm().as_str());
        }
        let password = self.password()?;
        self.put(key, comment, name, &password)
    }

    /// Keep a key here with a passphrase of its own ("": none), also while there is no master password.
    pub fn keep(&self, key: PrivateKey, comment: &str, name: &str, passphrase: &str) -> Result<PathBuf> {
        crate::os::make_private_dirs(&self.dir()).with_context(|| format!("creating {}", self.dir().display()))?;
        self.put(key, comment, name, passphrase)
    }

    fn put(&self, mut key: PrivateKey, comment: &str, name: &str, password: &str) -> Result<PathBuf> {
        if self.entry(&fingerprint(key.public_key())).is_ok() {
            bail!("The key is already there");
        }
        key.set_comment(clean(comment));
        let text = if password.is_empty() { key.to_openssh(LineEnding::LF)? } else { self.seal(&key, password)? };
        let name = file_name(name);
        let path = (1..)
            .map(|n| self.dir().join(if n == 1 { name.clone() } else { format!("{name}_{n}") }))
            .find(|p| !p.exists() && !public_path(p).exists())
            .context("no free name")?;
        write_new(&path, &text, 0o600)?;
        write_new(&public_path(&path), &format!("{}\n", key.public_key().to_openssh()?), 0o644)?;
        Ok(path)
    }

    pub fn remove(&self, f: &str) -> Result<()> {
        let e = self.entry(f)?;
        std::fs::remove_file(&e.path).with_context(|| format!("deleting {}", e.path.display()))?;
        let _ = std::fs::remove_file(public_path(&e.path));
        if let Some(o) = &mut *self.open.lock().unwrap() {
            o.keys.remove(f);
        }
        Ok(())
    }

    /// False: `old` is wrong. Keys with a passphrase of their own keep it.
    pub fn change_password(&self, old: &str, new: &str) -> Result<bool> {
        if new.is_empty() {
            bail!("The master password is empty");
        }
        if !self.unlock(old)? {
            return Ok(false);
        }
        // All the new files first, and `.master` last. If the renaming is cut
        // short, the old password still opens the store, and the keys that
        // have the new one already are asked for by themselves.
        let mut files = Vec::new();
        let written = (|| {
            for path in self.list()?.into_iter().map(|e| e.path).chain([self.master()]) {
                let key = read(&path)?;
                let Ok(key) = (if key.is_encrypted() { key.decrypt(old) } else { continue }) else { continue };
                let path = path.canonicalize()?;
                let tmp = path.with_file_name(format!(".{}.new", path.file_name().unwrap_or_default().to_string_lossy()));
                let _ = std::fs::remove_file(&tmp);
                files.push((tmp.clone(), path));
                write_new(&tmp, &self.seal(&key, new)?, 0o600)?;
            }
            for (tmp, path) in &files {
                std::fs::rename(tmp, path).with_context(|| format!("writing {}", path.display()))?;
            }
            // The renames themselves have to reach the disk as well.
            anyhow::Ok(crate::os::sync_folder(&self.dir())?)
        })();
        if written.is_err() {
            for (tmp, _) in &files {
                let _ = std::fs::remove_file(tmp);
            }
        }
        written?;
        if let Some(o) = &mut *self.open.lock().unwrap() {
            o.password = Zeroizing::new(new.into());
        }
        Ok(true)
    }
}

fn read(path: &Path) -> Result<PrivateKey> {
    let text = Zeroizing::new(std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?);
    PrivateKey::from_openssh(&*text).map_err(|e| anyhow!("{}: {e}", path.display()))
}

/// None: not a private key in OpenSSH's format.
fn entry(path: PathBuf) -> Option<Entry> {
    if path.extension().is_some_and(|e| e == "pub") {
        return None;
    }
    let mut public = read(&path).ok()?.public_key().clone();
    let line = std::fs::read_to_string(public_path(&path)).ok().and_then(|t| PublicKey::from_openssh(t.trim()).ok());
    if let Some(p) = line.filter(|p| p.key_data() == public.key_data()) {
        public.set_comment(p.comment().clone());
    }
    Some(Entry { path, public })
}

fn write_new(path: &Path, text: &str, mode: u32) -> Result<()> {
    let mut f = crate::os::create(path, crate::os::How::New, mode).with_context(|| format!("creating {}", path.display()))?;
    f.write_all(text.as_bytes())?;
    Ok(f.sync_all()?)
}

/// One line of text.
fn clean(comment: &str) -> String {
    comment.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().trim().to_string()
}

/// A name that is safe in a folder and in `ssh_config`.
fn file_name(name: &str) -> String {
    let n: String = name.trim_end_matches(".pub").trim_end_matches(".ppk").chars().map(|c| if c.is_alphanumeric() || "-_.@+".contains(c) { c } else { '_' }).collect();
    let n = n.trim_start_matches(['.', '-']);
    // `config` is the file for ssh (see shellship-model's keystore).
    if n.is_empty() || n == "config" { "key".into() } else { n.into() }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A store that opens fast.
    pub(crate) fn store(name: &str) -> Store {
        let dir = std::env::temp_dir().join(format!("shellship-store-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Store { rounds: 1, ..Store::new(dir.join("sub/keys")) }
    }

    fn gone(s: &Store) {
        std::fs::remove_dir_all(s.dir().parent().unwrap().parent().unwrap()).unwrap();
    }

    /// Nobody else can read or change it.
    fn closed(p: &Path) -> bool {
        #[cfg(unix)]
        assert_eq!(crate::os::MetadataExt::mode(&p.metadata().unwrap()) & 0o777, if p.is_dir() { 0o700 } else { 0o600 });
        !crate::os::others_read(p) && !crate::os::others_write(p)
    }

    #[test]
    fn it_can_move() {
        let s = store("move");
        s.create("one").unwrap();
        let k = new_key(Kind::Ed25519, "").unwrap();
        s.add(k.clone(), "me", "id_ed25519").unwrap();
        let (old, base) = (s.dir(), s.dir().parent().unwrap().to_path_buf());
        // Among other files it gets a folder of its own.
        let docs = base.join("documents");
        std::fs::create_dir(&docs).unwrap();
        std::fs::write(docs.join("letter"), "x").unwrap();
        let new = s.move_to(&docs).unwrap();
        assert!(new == docs.join("shellship-keys") && s.dir() == new && !old.exists() && closed(&new));
        assert_eq!(s.move_to(&new).unwrap(), new);
        let e = s.list().unwrap().remove(0);
        assert!(closed(&e.path) && s.is_unlocked() && s.private(&e).unwrap().unwrap().key_data() == k.key_data());
        assert_eq!(e.public.comment().to_string(), "me");
        // A place that cannot be: it stays.
        assert!(s.move_to(&docs.join("letter/x")).is_err() && s.dir() == new && s.exists());
        // One with a store: that is used, and none is lost.
        let other = Store { rounds: 1, ..Store::new(base.join("other")) };
        other.create("two").unwrap();
        s.move_to(&base.join("other")).unwrap();
        assert!(!s.is_unlocked() && s.unlock("two").unwrap() && s.list().unwrap().is_empty() && e.path.exists());
        std::fs::remove_dir_all(base.parent().unwrap()).unwrap();
    }

    #[test]
    fn keys_survive_and_stay_secret() {
        let s = store("life");
        assert!(!s.exists() && s.list().unwrap().is_empty() && s.unlock("x").is_err());
        assert!(s.create("").is_err());
        s.create("one").unwrap();
        assert!(s.create("two").is_err(), "never over an existing store");
        let (a, b) = (new_key(Kind::Ed25519, "").unwrap(), new_key(Kind::Ecdsa, "").unwrap());
        let first = s.add(a.clone(), "me@here\nkey x", "id_ed25519").unwrap();
        assert_eq!(s.add(b.clone(), "ünï", "id_ed25519.pub").unwrap(), s.dir().join("id_ed25519_2"));
        assert!(s.add(a.clone(), "again", "x").is_err());
        assert!(closed(&s.dir()) && closed(&first) && closed(&s.master()));

        s.lock();
        let all = s.list().unwrap();
        assert!(!s.is_unlocked() && s.private(&all[0]).unwrap().is_none());
        assert!(s.add(new_key(Kind::Ed25519, "").unwrap(), "x", "x").is_err());
        let names: Vec<String> = all.iter().map(|e| e.public.comment().to_string()).collect();
        assert_eq!(names, ["me@here key x", "ünï"], "listed while locked");
        assert!(!s.unlock("two").unwrap() && !s.is_unlocked());
        assert!(s.unlock("one").unwrap());
        for (e, k) in all.iter().zip([&a, &b]) {
            assert_eq!(s.private(e).unwrap().unwrap().key_data(), k.key_data());
        }

        // One with a passphrase of its own, and a file that is no key.
        let c = new_key(Kind::Ed25519, "").unwrap();
        crate::native::keys::save_pair(&c, &s.dir().join("theirs"), "own").unwrap();
        std::fs::write(s.dir().join("config"), "Host x\n").unwrap();
        let theirs = s.list().unwrap().pop().unwrap();
        assert!(s.private(&theirs).unwrap().is_none() && s.open_with(&theirs, "no").unwrap().is_none());
        assert!(s.open_with(&theirs, "own").unwrap().is_some() && s.private(&theirs).unwrap().is_some());

        assert!(!s.change_password("two", "three").unwrap());
        assert!(s.change_password("one", "three").unwrap());
        s.remove(&fingerprint(a.public_key())).unwrap();
        s.lock();
        assert!(!s.unlock("one").unwrap() && s.unlock("three").unwrap());
        let all = s.list().unwrap();
        assert_eq!(all.len(), 2);
        assert!(s.private(&all[0]).unwrap().is_some() && s.private(&all[1]).unwrap().is_none());
        assert!(s.open_with(&all[1], "own").unwrap().is_some());
        let left: Vec<_> = std::fs::read_dir(s.dir()).unwrap().flatten().map(|f| f.file_name()).collect();
        assert_eq!(left.len(), 6, "{left:?}");
        gone(&s);
    }

    /// The folder is there before the master password, and its keys stay when that comes.
    #[test]
    fn keys_before_the_password() {
        let s = store("before");
        let (a, b) = (new_key(Kind::Ed25519, "").unwrap(), new_key(Kind::Ecdsa, "").unwrap());
        let open = s.keep(a.clone(), "a", "plain.ppk", "").unwrap();
        let shut = s.keep(b.clone(), "b", "shut", "own").unwrap();
        assert!(open == s.dir().join("plain") && s.keep(a.clone(), "a", "x", "").is_err() && !s.exists());
        assert!(!read(&open).unwrap().is_encrypted() && read(&shut).unwrap().decrypt("own").is_ok() && closed(&open) && closed(&s.dir()));
        // They move without a password too.
        let to = s.dir().parent().unwrap().join("new");
        assert!(s.move_to(&to).unwrap() == to && s.list().unwrap().len() == 2 && !open.exists());
        s.create("one").unwrap();
        let e = s.list().unwrap();
        assert_eq!(read(&e[0].path).unwrap().decrypt("one").unwrap().key_data(), a.key_data());
        assert_eq!(e[0].public.comment().to_string(), "a");
        assert!(read(&e[1].path).unwrap().decrypt("own").is_ok() && s.private(&e[1]).unwrap().is_none());
        gone(&s);
    }

    #[test]
    fn names() {
        for (given, name) in [("id_rsa.pub", "id_rsa"), ("../a b", "_a_b"), (".hidden", "hidden"), ("-o", "o"), ("config", "key"), ("", "key")] {
            assert_eq!(file_name(given), name);
        }
    }
}
