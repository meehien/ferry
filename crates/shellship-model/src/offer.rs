//! Which SSH keys a connection offers to its server. With a key chosen in its settings it is only that one. The others
//! offer every key that ShellShip knows, except those that are kept for the connections which choose them.
//! Hosts with an IdentityFile in `~/.ssh/config` have the keys that are named there.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use shellship_core::native::{config, keys as native};
use shellship_core::ssh::Target;

use crate::keys::{self, Key};
use crate::settings::{self, Change};
use crate::{places, sites};

/// A server hangs up after the 6th refused login (`MaxAuthTries`), newer ones of OpenSSH after a few more keys. Room is
/// left for a password.
const AT_ONCE: usize = 5;

/// New connections after that. Servers lock an address out for a while after more failed ones.
const AGAIN: usize = 2;

const TOO_MANY: &str = "Too many authentication failures";

/// The files of the keys that only go where they are chosen, for ShellShip's agent, which has threads of its own.
static KEPT: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

fn kept() -> Vec<PathBuf> {
    settings::peek(|s| s.kept_keys.iter().map(|k| places::expand(k)).collect())
}

/// The settings are read, or changed.
pub(crate) fn refresh() {
    *KEPT.lock().unwrap() = kept();
}

/// Is this key for every connection?
pub fn for_all(key: &Path) -> bool {
    !kept().iter().any(|k| k == key)
}

/// For every connection, or only for those that choose it.
pub fn set_for_all(key: &Path, all: bool) -> Result<(), String> {
    settings::update(Change::Session, |s| {
        s.kept_keys.retain(|k| places::expand(k) != key);
        if !all {
            s.kept_keys.push(places::shorten(key));
        }
    });
    refresh();
    crate::keystore::share_again()
}

/// Key files have another path now: (from, to).
pub(crate) fn moved(files: &[(PathBuf, PathBuf)]) {
    settings::update(Change::Session, |s| {
        for k in &mut s.kept_keys {
            if let Some((_, to)) = files.iter().find(|(from, _)| places::expand(k) == *from) {
                *k = places::shorten(to);
            }
        }
    });
    refresh();
}

/// The key is deleted.
pub fn forget(key: &Path) {
    sites::no_key(key);
    settings::update(Change::Session, |s| s.kept_keys.retain(|k| places::expand(k) != key));
    refresh();
}

/// The connections that offer a key, in the list of keys.
pub fn offered_to(key: &Key) -> String {
    if !key.is_usable() {
        return String::new();
    }
    if for_all(&key.private) {
        return "All connections".into();
    }
    let all: Vec<String> = sites::with_key(&key.private).into_iter().map(|s| s.title).collect();
    if all.is_empty() { "No connection yet".into() } else { format!("Only {}", all.join(", ")) }
}

/// Is a key kept back from an agent that shows only `chosen` of them? `blob`: the public key, or a certificate of it.
pub(crate) fn is_hidden(blob: &[u8], chosen: &[PathBuf]) -> bool {
    let kept = KEPT.lock().unwrap().clone();
    if kept.is_empty() {
        return false;
    }
    let plain = native::without_certificate(blob);
    kept.iter().filter(|k| !chosen.contains(k)).any(|k| {
        let text = std::fs::read_to_string(native::public_path(k)).unwrap_or_default();
        keys::parse_public(&text).is_some_and(|(_, b, _)| b == plain)
    })
}

pub(crate) fn any_kept() -> bool {
    !KEPT.lock().unwrap().is_empty()
}

/// `IdentityFile` as an option of ssh.
pub(crate) fn identity(path: &Path) -> String {
    format!("IdentityFile=\"{}\"", path.display().to_string().replace('\\', "\\\\").replace('"', "\\\"").replace('%', "%%"))
}

/// What is known of a connection's keys before it connects.
pub(crate) struct Offer {
    chosen: Option<PathBuf>,
    store: bool,
    /// The keys of all connections, and whether only ShellShip's agent has them.
    all: Vec<(PathBuf, bool)>,
    /// One of the names that ssh tries by itself is kept back.
    without_usual: bool,
}

impl Offer {
    pub(crate) fn of(label: &str) -> Offer {
        let usual = native::DEFAULT_NAMES.iter().map(|n| keys::ssh_dir().join(n)).filter(|p| p.exists());
        let known = keys::all_keys().into_iter().filter(|k| k.in_store || k.encrypted.is_some()).map(|k| (k.private, k.in_store));
        // The agent's come first, as ssh offers them.
        let (stored, files): (Vec<_>, Vec<_>) = known.partition(|k| k.1);
        let mut all: Vec<(PathBuf, bool)> = Vec::new();
        for k in stored.into_iter().chain(usual.map(|p| (p, false))).chain(files) {
            if !all.iter().any(|(p, _)| *p == k.0) {
                all.push(k);
            }
        }
        let before = all.len();
        all.retain(|(p, _)| for_all(p));
        let chosen = sites::value(label, "key-file");
        Offer { chosen: (!chosen.is_empty()).then(|| places::expand(&chosen)), store: crate::keystore::in_use(), without_usual: all.len() < before, all }
    }

    /// The target with its keys, and what to try when the server has hung up because there were too many of them.
    pub(crate) async fn ready(self, mut target: Target) -> std::io::Result<Vec<Target>> {
        let t = target.clone();
        let theirs = tokio::task::spawn_blocking(move || config::resolve(&t)).await?.ok();
        // The configuration may name keys for this server.
        let named = theirs.as_ref().filter(|c| c.identities_given).map(|c| c.identity_files.clone());
        let any = self.chosen.is_none() && named.is_none();
        let shown = self.chosen.into_iter().chain(named.unwrap_or_default()).collect();
        crate::keystore::attach(&mut target, theirs.map(|c| c.agent), self.store, shown).await?;
        if !any {
            return Ok(vec![target]);
        }
        let mut first = target.clone();
        first.options.extend(self.all.iter().filter(|(_, in_agent)| !in_agent).map(|(p, _)| identity(p)));
        if self.without_usual && first.options.len() == target.options.len() {
            first.options.push("IdentityFile=none".into());
        }
        let mut tries = vec![first];
        // It has seen the first ones. Those of the agent came before the files.
        let last = (self.all.len().div_ceil(AT_ONCE)).min(AGAIN + 1);
        for n in 1..last {
            let mut t = target.clone();
            t.options.push("IdentitiesOnly=yes".into());
            let rest = &self.all[n * AT_ONCE..];
            // As many as the server takes, or as many as leave room for a password.
            let now = if n + 1 < last { rest } else { &rest[..rest.len().min(AT_ONCE)] };
            t.options.extend(now.iter().map(|(p, _)| identity(p)));
            if n + 1 < last {
                t.options.push("PreferredAuthentications=publickey".into());
            }
            tries.push(t);
        }
        Ok(tries)
    }
}

/// After this answer the next keys can be tried. `first`: all of them were offered.
pub(crate) fn has_next(error: &str, first: bool) -> bool {
    error.contains(TOO_MANY) || !first && error.contains("Permission denied")
}

/// What the user can do about it, if that is why no login worked.
pub(crate) fn advice(many: bool, e: anyhow::Error) -> anyhow::Error {
    if many { anyhow::anyhow!("{e:#}\nThe server hangs up after too many keys. Choose the right one in the settings of the connection.") } else { e }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::KeyType;

    #[test]
    fn keys_of_a_connection() {
        crate::sites::tests::alone("", |dir| {
            let made: Vec<PathBuf> = (0..6).map(|n| dir.join(format!("k{n}"))).collect();
            made.iter().for_each(|p| keys::generate(KeyType::Ed25519, p, "", "").unwrap());
            let blob = |p: &Path| keys::parse_public(&std::fs::read_to_string(native::public_path(p)).unwrap()).unwrap().1;
            let offer = |chosen: Option<usize>| Offer { chosen: chosen.map(|n| made[n].clone()), store: false, all: made.iter().filter(|p| for_all(p)).map(|p| (p.clone(), false)).collect(), without_usual: true };
            let options = |o: Offer| {
                let mut t = Target::new("nowhere.invalid");
                t.options.push(format!("UserKnownHostsFile={}", dir.join("none").display()));
                t.options.push("IdentityAgent=none".into());
                crate::rt::block_on(o.ready(t)).unwrap().into_iter().map(|t| t.options[2..].iter().filter(|o| !o.starts_with("IdentityAgent")).cloned().collect::<Vec<_>>()).collect::<Vec<_>>()
            };
            let all = options(offer(None));
            assert_eq!(all.iter().map(Vec::len).collect::<Vec<_>>(), [6, 2], "{all:?}");
            assert_eq!(all[1], ["IdentitiesOnly=yes".to_string(), identity(&made[5])]);
            let mut many = offer(None);
            many.all = (0..30).map(|n| (dir.join(format!("f{n}")), false)).collect();
            let many = options(many);
            assert_eq!(many.iter().map(Vec::len).collect::<Vec<_>>(), [30, 27, 6], "two more, and the last one also has the password");
            assert!(many[1].contains(&"PreferredAuthentications=publickey".into()) && many[2][5] == identity(&dir.join("f14")));

            set_for_all(&made[2], false).unwrap();
            assert!(!for_all(&made[2]) && for_all(&made[1]));
            assert!(!options(offer(None)).concat().contains(&identity(&made[2])));
            assert!(is_hidden(&blob(&made[2]), &[]) && !is_hidden(&blob(&made[2]), &made[2..3]) && !is_hidden(&blob(&made[1]), &[]));
            // The one that is chosen comes with the options of the connection.
            assert_eq!(options(offer(Some(2))), [Vec::<String>::new()]);
            moved(&[(made[2].clone(), made[3].clone())]);
            assert!(for_all(&made[2]) && !for_all(&made[3]));
            forget(&made[3]);
            assert!(for_all(&made[3]) && !any_kept());
        });
    }

    #[test]
    fn when_the_next_keys_are_tried() {
        let many = "Received disconnect from 203.0.113.1 port 22:2: Too many authentication failures";
        let no = "me@box: Permission denied (publickey,password).";
        assert!(has_next(many, true) && has_next(many, false) && has_next(no, false) && !has_next(no, true) && !has_next("Connection refused", false));
    }
}
