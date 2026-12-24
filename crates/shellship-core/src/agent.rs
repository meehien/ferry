//! An ssh-agent in front of the user's own: it adds the keys of ShellShip's
//! [`Store`] and passes everything else on. Both SSH engines log in with the
//! store's keys through it (draft-ietf-sshm-ssh-agent).

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use russh::keys::signature::Signer;
use russh::keys::ssh_key::Signature;
use russh::keys::ssh_key::private::KeypairData;
use russh::keys::{HashAlg, PrivateKey};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use zeroize::Zeroizing;

use crate::keystore::{Entry, Store};
use crate::native::prompt::Prompter;
use crate::os::{self, Listener, Stream};

const FAILURE: u8 = 5;
const REQUEST_IDENTITIES: u8 = 11;
const IDENTITIES_ANSWER: u8 = 12;
const SIGN_REQUEST: u8 = 13;
const SIGN_RESPONSE: u8 = 14;
const RSA_SHA2_256: u32 = 2;
const RSA_SHA2_512: u32 = 4;

/// What OpenSSH's agent accepts.
const MAX_MESSAGE: usize = 256 * 1024;

pub const QUESTION: &str = "Master password of the key store:";

/// Whether the agent keeps a key back: it neither lists it nor signs with it.
pub type Hides = Arc<dyn Fn(&[u8]) -> bool + Send + Sync>;

/// The store, and how to ask for its password.
pub struct Keys {
    pub store: Store,
    ask: Prompter,
    /// One question at a time; the others wait for its answer.
    asking: tokio::sync::Mutex<()>,
}

impl Keys {
    pub fn new(store: Store, ask: Prompter) -> Keys {
        Keys { store, ask, asking: Default::default() }
    }

    /// Unlock the store, asking for the master password. False: cancelled.
    pub async fn unlock(self: &Arc<Self>) -> Result<bool> {
        let _one = self.asking.lock().await;
        let mut question = QUESTION.to_string();
        while !self.store.is_unlocked() {
            let Some(password) = self.ask.ask(&question, false).await?.filter(|p| !p.is_empty()) else { return Ok(false) };
            let me = self.clone();
            if !tokio::task::spawn_blocking(move || me.store.unlock(&password)).await?? {
                question = format!("That is not the password. {QUESTION}");
            }
        }
        Ok(true)
    }

    /// A key of the unlocked store, asking for its passphrase if that is not
    /// the master password. None: cancelled.
    pub async fn private(self: &Arc<Self>, entry: &Entry) -> Result<Option<Arc<PrivateKey>>> {
        let _one = self.asking.lock().await;
        let (me, e) = (self.clone(), entry.clone());
        let mut key = tokio::task::spawn_blocking(move || me.store.private(&e)).await??;
        while key.is_none() {
            // In ssh's words, for which the app can keep the answer.
            let question = format!("Enter passphrase for key '{}': ", entry.path.display());
            let Some(passphrase) = self.ask.ask(&question, false).await?.filter(|p| !p.is_empty()) else { return Ok(None) };
            let (me, e) = (self.clone(), entry.clone());
            key = tokio::task::spawn_blocking(move || me.store.open_with(&e, &passphrase)).await??;
        }
        Ok(key)
    }

    /// The answer for one of the store's keys; None: it is not one of them.
    async fn sign(self: &Arc<Self>, body: &[u8]) -> Result<Option<Vec<u8>>> {
        let mut r = body;
        let (blob, data, flags) = (string(&mut r)?, string(&mut r)?, uint(&mut r)?);
        let Some(entry) = self.store.list()?.into_iter().find(|e| e.public.to_bytes().is_ok_and(|b| b == blob)) else { return Ok(None) };
        if !self.unlock().await? {
            bail!("the key store stays locked");
        }
        let key = self.private(&entry).await?.context("the key stays locked")?;
        let signature = Vec::try_from(sign(&key, data, flags)?)?;
        let mut out = vec![SIGN_RESPONSE];
        put(&mut out, &signature);
        Ok(Some(out))
    }

}

/// The store's keys, then those of the user's agent (its answer).
fn identities(store: Option<&Store>, upstream: Option<&[u8]>, hides: &Hides) -> Result<Vec<u8>> {
    let mut list: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    for k in store.and_then(|s| s.list().ok()).unwrap_or_default().into_iter().map(|e| e.public) {
        list.push((k.to_bytes()?, k.comment().as_bytes().to_vec()));
    }
    if let Some([IDENTITIES_ANSWER, rest @ ..]) = upstream {
        let mut r = rest;
        for _ in 0..uint(&mut r)? {
            let (blob, comment) = (string(&mut r)?, string(&mut r)?);
            if !list.iter().any(|(b, _)| b == blob) {
                list.push((blob.to_vec(), comment.to_vec()));
            }
        }
    }
    list.retain(|(b, _)| !hides(b));
    let mut out = vec![IDENTITIES_ANSWER];
    out.extend((list.len() as u32).to_be_bytes());
    for (blob, comment) in &list {
        put(&mut out, blob);
        put(&mut out, comment);
    }
    Ok(out)
}

fn sign(key: &PrivateKey, data: &[u8], flags: u32) -> Result<Signature> {
    Ok(match key.key_data() {
        KeypairData::Rsa(k) => {
            let hash = match flags {
                f if f & RSA_SHA2_512 != 0 => HashAlg::Sha512,
                f if f & RSA_SHA2_256 != 0 => HashAlg::Sha256,
                _ => bail!("SHA-1 signatures are not made"),
            };
            (k, Some(hash)).try_sign(data)?
        }
        k => k.try_sign(data)?,
    })
}

fn uint(r: &mut &[u8]) -> Result<u32> {
    let (n, rest) = r.split_first_chunk::<4>().context("short agent message")?;
    *r = rest;
    Ok(u32::from_be_bytes(*n))
}

fn string<'a>(r: &mut &'a [u8]) -> Result<&'a [u8]> {
    let n = uint(r)? as usize;
    let (s, rest) = r.split_at_checked(n).context("short agent message")?;
    *r = rest;
    Ok(s)
}

fn put(out: &mut Vec<u8>, s: &[u8]) {
    out.extend((s.len() as u32).to_be_bytes());
    out.extend(s);
}

/// None: the other side is done.
async fn read(s: &mut Stream) -> Result<Option<Zeroizing<Vec<u8>>>> {
    let n = match s.read_u32().await {
        Ok(n) => n as usize,
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    if n == 0 || n > MAX_MESSAGE {
        bail!("bad agent message");
    }
    let mut buf = Zeroizing::new(vec![0; n]);
    s.read_exact(&mut buf).await?;
    Ok(Some(buf))
}

async fn write(s: &mut Stream, message: &[u8]) -> Result<()> {
    let mut out = Zeroizing::new(Vec::with_capacity(4 + message.len()));
    put(&mut out, message);
    Ok(s.write_all(&out).await?)
}

/// Ask the user's agent.
async fn forward(upstream: &mut Option<Stream>, message: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    let s = upstream.as_mut()?;
    let answer = async {
        write(s, message).await?;
        read(s).await
    };
    let answer = answer.await.ok().flatten();
    if answer.is_none() {
        *upstream = None;
    }
    answer
}

async fn client(mut s: Stream, keys: Option<Arc<Keys>>, upstream: Option<PathBuf>, hides: Hides) -> Result<()> {
    if !os::same_user(&s) {
        bail!("another user");
    }
    // One connection there for each here: some messages (session binding)
    // concern the connection.
    let mut up = match upstream {
        Some(p) => os::connect(&p).await.ok(),
        None => None,
    };
    while let Some(message) = read(&mut s).await? {
        let answer = match message[0] {
            REQUEST_IDENTITIES => {
                let theirs = forward(&mut up, &message).await;
                identities(keys.as_ref().map(|k| &k.store), theirs.as_ref().map(|a| a.as_slice()), &hides).unwrap_or_else(|_| vec![FAILURE])
            }
            SIGN_REQUEST if string(&mut &message[1..]).map_or(true, |b| hides(b)) => vec![FAILURE],
            SIGN_REQUEST => match own(&keys, &message[1..]).await {
                Ok(Some(a)) => a,
                Ok(None) => forward(&mut up, &message).await.map_or_else(|| vec![FAILURE], |a| a.to_vec()),
                Err(_) => vec![FAILURE],
            },
            _ => forward(&mut up, &message).await.map_or_else(|| vec![FAILURE], |a| a.to_vec()),
        };
        write(&mut s, &answer).await?;
    }
    Ok(())
}

async fn own(keys: &Option<Arc<Keys>>, body: &[u8]) -> Result<Option<Vec<u8>>> {
    match keys {
        Some(k) => k.sign(body).await,
        None => Ok(None),
    }
}

/// Answer on `listener`; `keys` are those of the store, `upstream` is the user's own agent.
pub async fn serve(mut listener: Listener, keys: Option<Arc<Keys>>, upstream: Option<PathBuf>, hides: Hides) {
    while let Ok(s) = os::accept(&mut listener).await {
        let (keys, upstream, hides) = (keys.clone(), upstream.clone(), hides.clone());
        tokio::spawn(async move {
            let _ = client(s, keys, upstream, hides).await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::keys::{Kind, new_key};
    use russh::keys::agent::client::AgentClient;
    use russh::keys::signature::Verifier;

    fn listen(dir: &std::path::Path, name: &str) -> (PathBuf, Listener) {
        let p = os::socket(dir, &format!("{name}-{:016x}", crate::random()));
        let l = os::listen(&p).unwrap();
        (p, l)
    }

    /// An "askpass" that gives a wrong password first.
    fn askpass(dir: &std::path::Path) -> Prompter {
        let (p, script) = match cfg!(windows) {
            true => (dir.join("askpass.cmd"), "@echo off\r\necho %1>>\"%~dp0askpass.log\"\r\nset \"q=%~1\"\r\nif \"%q:~0,4%\"==\"That\" (echo secret) else (echo wrong)\r\n"),
            false => (dir.join("askpass"), "#!/bin/sh\necho \"$1\" >> \"$0.log\"\ncase $1 in That*) echo secret;; *) echo wrong;; esac\n"),
        };
        std::fs::write(&p, script).unwrap();
        let _ = os::set_mode(&p, 0o700);
        let env = [("SSH_ASKPASS", p.to_str().unwrap()), ("SSH_ASKPASS_REQUIRE", "force")];
        Prompter { env: env.map(|(k, v)| (k.into(), v.into())).into(), silent: false }
    }

    #[tokio::test]
    async fn both_agents_keys() {
        let mine = crate::keystore::tests::store("agent-mine");
        mine.create("secret").unwrap();
        let theirs = crate::keystore::tests::store("agent-theirs");
        theirs.create("x").unwrap();
        let keys = [Kind::Ed25519, Kind::Rsa, Kind::Ecdsa, Kind::Ed25519].map(|k| new_key(k, "").unwrap());
        for k in &keys[..3] {
            mine.add(k.clone(), "mine", "k").unwrap();
        }
        // One key is in both.
        theirs.add(keys[0].clone(), "theirs", "k").unwrap();
        theirs.add(keys[3].clone(), "theirs", "k").unwrap();
        mine.lock();
        let dir = mine.dir().parent().unwrap().to_path_buf();
        let (up, l) = listen(&dir, "up");
        let silent = Prompter { env: vec![], silent: true };
        tokio::spawn(serve(l, Some(Arc::new(Keys::new(theirs, silent))), None, Arc::new(|_| false)));
        let (sock, l) = listen(&dir, "sock");
        let mine = Arc::new(Keys::new(mine, askpass(&dir)));
        tokio::spawn(serve(l, Some(mine.clone()), Some(up.clone()), Arc::new(|_| false)));

        let mut c = AgentClient::connect(os::connect(&sock).await.unwrap());
        let ids = c.request_identities().await.unwrap();
        assert_eq!(ids.iter().map(|i| i.comment().to_string()).collect::<Vec<_>>(), ["mine", "mine", "mine", "theirs"]);
        assert!(!mine.store.is_unlocked(), "listing needs no password");
        for (k, hash) in keys.iter().zip([None, Some(HashAlg::Sha256), None, None]) {
            let sig = c.sign_request_signature(k.public_key(), hash, b"text").await.unwrap();
            k.public_key().key_data().verify(b"text", &sig).unwrap();
        }
        let log = std::fs::read_to_string(dir.join("askpass.log")).unwrap();
        assert_eq!(log.lines().count(), 2, "a wrong password, then the right one, once: {log}");
        // No SHA-1 signatures; the connection goes on.
        assert!(c.sign_request_signature(keys[1].public_key(), None, b"text").await.is_err());
        assert_eq!(c.request_identities().await.unwrap().len(), 4);
        // Without the user's agent.
        let (sock, l) = listen(&dir, "alone");
        tokio::spawn(serve(l, Some(mine.clone()), Some(dir.join("nobody")), Arc::new(|_| false)));
        let mut c = AgentClient::connect(os::connect(&sock).await.unwrap());
        assert_eq!(c.request_identities().await.unwrap().len(), 3);
        assert!(c.sign_request_signature(keys[3].public_key(), None, b"text").await.is_err());
        // One of each agent is kept back.
        let hidden = [0, 3].map(|n| keys[n].public_key().to_bytes().unwrap());
        let (sock, l) = listen(&dir, "some");
        tokio::spawn(serve(l, Some(mine.clone()), Some(up.clone()), Arc::new(move |b| hidden.iter().any(|h| h == b))));
        let mut c = AgentClient::connect(os::connect(&sock).await.unwrap());
        assert_eq!(c.request_identities().await.unwrap().len(), 2);
        for (k, there) in keys.iter().zip([false, true, true, false]) {
            assert_eq!(c.sign_request_signature(k.public_key(), Some(HashAlg::Sha256), b"text").await.is_ok(), there);
        }
        // The store is off: only the user's agent.
        let (sock, l) = listen(&dir, "off");
        tokio::spawn(serve(l, None, Some(up), Arc::new(|_| false)));
        let mut c = AgentClient::connect(os::connect(&sock).await.unwrap());
        assert_eq!(c.request_identities().await.unwrap().len(), 2);
        assert!(c.sign_request_signature(keys[1].public_key(), Some(HashAlg::Sha256), b"text").await.is_err());
        std::fs::remove_dir_all(dir.parent().unwrap()).unwrap();
    }
}
