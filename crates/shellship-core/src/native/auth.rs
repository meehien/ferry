//! Logging in, in ssh's order: keys (the agent's, then files), questions the
//! server asks, then a password.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail};
use russh::client::{AuthResult, Handle, KeyboardInteractiveAuthResponse};
use russh::keys::agent::AgentIdentity;
use russh::keys::agent::client::AgentClient;
use russh::keys::{Certificate, HashAlg, PrivateKey, PrivateKeyWithHashAlg, PublicKey, decode_secret_key};
use russh::{MethodKind, MethodSet};
use zeroize::Zeroizing;

use super::Client;
use crate::log::{Level, log};
use super::config::{HostConfig, uid};
use super::prompt::{Prompter, Secret};

/// What the user typed, for further connections to the same server.
#[derive(Default)]
pub struct Secrets {
    keys: Mutex<HashMap<PathBuf, Arc<PrivateKey>>>,
    password: Mutex<Option<Secret>>,
    /// Answers to the server's questions, by question.
    answers: Mutex<HashMap<String, Secret>>,
}

enum Outcome {
    In,
    /// Accepted, and more is needed.
    Partly(MethodSet),
    Refused(MethodSet),
}

impl From<AuthResult> for Outcome {
    fn from(r: AuthResult) -> Self {
        match r {
            AuthResult::Success => Outcome::In,
            AuthResult::Failure { remaining_methods, partial_success: true } => Outcome::Partly(remaining_methods),
            AuthResult::Failure { remaining_methods, .. } => Outcome::Refused(remaining_methods),
        }
    }
}

struct Login<'a> {
    handle: &'a mut Handle<Client>,
    c: &'a HostConfig,
    ask: &'a Prompter,
    secrets: &'a Secrets,
    /// Fingerprints of keys that were offered.
    offered: Vec<String>,
    /// Reasons why keys were passed over.
    notes: Vec<String>,
    rsa: Option<Option<HashAlg>>,
}

pub async fn login(handle: &mut Handle<Client>, c: &HostConfig, ask: &Prompter, secrets: &Secrets) -> Result<()> {
    let mut open = match handle.authenticate_none(&c.user).await?.into() {
        Outcome::In => return Ok(()),
        Outcome::Partly(m) | Outcome::Refused(m) => m,
    };
    log(Level::Normal, &c.label(), || format!("Logging in as {}; the server takes {}", c.user, open.iter().map(<&str>::from).collect::<Vec<_>>().join(", ")));
    let mut l = Login { handle, c, ask, secrets, offered: Vec::new(), notes: Vec::new(), rsa: None };
    let mut done: Vec<MethodKind> = Vec::new();
    'again: loop {
        for method in &c.methods {
            let Ok(kind) = method.parse::<MethodKind>() else { continue };
            if !open.contains(&kind) || done.contains(&kind) {
                continue;
            }
            let outcome = match kind {
                MethodKind::PublicKey => l.keys(&open).await?,
                MethodKind::KeyboardInteractive => l.questions(&open).await?,
                MethodKind::Password => l.password(&open).await?,
                _ => continue,
            };
            log(Level::Normal, &c.label(), || format!("{method}: {}", match &outcome {
                Outcome::In => "accepted",
                Outcome::Partly(_) => "accepted, the server wants more",
                Outcome::Refused(_) => "refused",
            }));
            match outcome {
                Outcome::In => return Ok(()),
                Outcome::Partly(m) => {
                    open = m;
                    done.clear();
                    continue 'again;
                }
                Outcome::Refused(m) => {
                    if l.handle.is_closed() {
                        bail!(russh::Error::Disconnect);
                    }
                    done.push(kind);
                    if !m.is_empty() {
                        open = m;
                    }
                }
            }
        }
        let methods: Vec<&str> = open.iter().map(<&str>::from).collect();
        let notes: String = l.notes.iter().map(|n| format!("\n{n}")).collect();
        bail!("ssh: {}@{}: Permission denied ({}).{notes}", c.user, c.hostname, methods.join(","));
    }
}

/// Stops an attempt at the moment the server has accepted the key.
struct Probe;

enum Probed {
    Accepted,
    Lost,
}

impl From<russh::SendError> for Probed {
    fn from(_: russh::SendError) -> Self {
        Probed::Lost
    }
}

impl russh::Signer for Probe {
    type Error = Probed;
    async fn auth_sign(&mut self, _: &AgentIdentity, _: Option<HashAlg>, _: Vec<u8>) -> Result<Vec<u8>, Probed> {
        Err(Probed::Accepted)
    }
}

type Agent = AgentClient<Box<dyn russh::keys::agent::client::AgentStream + Send + Unpin>>;

/// A key file, as far as it can be read without its passphrase.
pub struct KeyFile {
    pub path: PathBuf,
    /// None: a PEM file that hides it.
    pub public: Option<PublicKey>,
    private: Private,
}

enum Private {
    None,
    Ready(Arc<PrivateKey>),
    Locked(Zeroizing<String>),
}

/// Text of an unencrypted or encrypted private key.
pub fn is_encrypted(text: &str) -> bool {
    match PrivateKey::from_openssh(text) {
        Ok(k) => k.is_encrypted(),
        Err(_) => text.contains("ENCRYPTED") || text.lines().any(|l| l.starts_with("Encryption: ") && !l.ends_with(": none")),
    }
}

impl KeyFile {
    /// None: there is no such file.
    pub fn open(path: &Path) -> Result<Option<KeyFile>> {
        let mut pub_path = path.as_os_str().to_owned();
        pub_path.push(".pub");
        let public = std::fs::read_to_string(&pub_path).ok().and_then(|t| PublicKey::from_openssh(t.trim()).ok());
        let text = match std::fs::read(path) {
            Ok(t) => Zeroizing::new(String::from_utf8_lossy(&t).into_owned()),
            // The agent may hold the key of a lone public key file.
            Err(_) => return Ok(public.map(|p| KeyFile { path: path.into(), public: Some(p), private: Private::None })),
        };
        if let Ok(p) = PublicKey::from_openssh(text.trim()) {
            return Ok(Some(KeyFile { path: path.into(), public: Some(p), private: Private::None }));
        }
        use std::os::unix::fs::MetadataExt;
        if std::fs::metadata(path).is_ok_and(|m| m.uid() == uid() && m.mode() & 0o077 != 0) {
            bail!("The key {} was ignored: other users can read it.", path.display());
        }
        let inner = PrivateKey::from_openssh(text.as_str()).ok();
        let public = inner.as_ref().map(|k| k.public_key().clone()).or(public);
        let private = if is_encrypted(&text) {
            Private::Locked(text)
        } else {
            let key = decode_secret_key(&text, None).with_context(|| format!("The key {} can't be used", path.display()))?;
            Private::Ready(Arc::new(key))
        };
        let public = match &private {
            Private::Ready(k) => Some(k.public_key().clone()),
            _ => public,
        };
        Ok(Some(KeyFile { path: path.into(), public, private }))
    }

    /// Check a passphrase. None: it is wrong.
    pub fn unlock(text: &str, passphrase: &str) -> Option<PrivateKey> {
        decode_secret_key(text, Some(passphrase)).ok()
    }
}

impl Login<'_> {
    fn new_offer(&mut self, what: String) -> bool {
        let new = !self.offered.contains(&what);
        if new {
            log(Level::Detail, &self.c.label(), || format!("Offers the key {what}"));
            self.offered.push(what);
        }
        new
    }

    /// The signature hash for an RSA key; Err: the server takes only SHA-1.
    async fn hash(&mut self, key: &russh::keys::Algorithm) -> Result<Option<HashAlg>, ()> {
        if !matches!(key, russh::keys::Algorithm::Rsa { .. }) {
            return Ok(None);
        }
        if self.rsa.is_none() {
            // Servers that do not say take SHA-2 since OpenSSH 7.2.
            let best = self.handle.best_supported_rsa_hash().await.ok().flatten().unwrap_or(Some(HashAlg::Sha512));
            self.rsa = Some(best);
        }
        self.rsa.flatten().map(Some).ok_or(())
    }

    async fn agent(&self) -> Option<Agent> {
        let mut agent = AgentClient::connect_uds(self.c.agent.as_ref()?).await.ok()?.dynamic();
        if let Some(b) = self.handle.agent_session_binding() {
            // Older agents do not know this.
            let _ = agent.bind_session(b, false).await;
        }
        Some(agent)
    }

    async fn keys(&mut self, open: &MethodSet) -> Result<Outcome> {
        let mut files = Vec::new();
        for path in &self.c.identity_files {
            match KeyFile::open(path) {
                Ok(f) => files.extend(f),
                Err(e) => self.notes.push(format!("{e:#}")),
            }
        }
        let mut certificates: Vec<Certificate> = Vec::new();
        let beside = self.c.identity_files.iter().map(|p| {
            let mut n = p.as_os_str().to_owned();
            n.push("-cert.pub");
            PathBuf::from(n)
        });
        for path in self.c.certificate_files.iter().cloned().chain(beside) {
            if let Ok(cert) = russh::keys::load_openssh_certificate(&path)
                && !certificates.contains(&cert)
            {
                certificates.push(cert);
            }
        }
        let mut agent = self.agent().await;
        let mut held = match &mut agent {
            Some(a) => a.request_identities().await.unwrap_or_default(),
            None => Vec::new(),
        };
        let place = |k: &PublicKey| files.iter().position(|f| f.public.as_ref().is_some_and(|p| p.key_data() == k.key_data()));
        if self.c.identities_only {
            held.retain(|i| place(&i.public_key()).is_some());
        }
        // Keys named in the configuration first, in its order.
        held.sort_by_key(|i| place(&i.public_key()).unwrap_or(usize::MAX));

        let mut open = open.clone();
        macro_rules! settle {
            ($outcome:expr) => {
                match $outcome {
                    Outcome::Refused(m) => {
                        if self.handle.is_closed() {
                            return Ok(Outcome::Refused(m));
                        }
                        open = m;
                        if !open.contains(&MethodKind::PublicKey) {
                            return Ok(Outcome::Refused(open));
                        }
                    }
                    done => return Ok(done),
                }
            };
        }

        // Certificates before plain keys, as ssh does.
        for cert in certificates {
            let data = cert.public_key().clone();
            if !self.new_offer(format!("certificate {}", cert.key_id())) {
                continue;
            }
            let Ok(hash) = self.hash(&PublicKey::from(data.clone()).algorithm()).await else { continue };
            if held.iter().any(|i| *i.public_key().key_data() == data)
                && let Some(agent) = &mut agent
            {
                match self.handle.authenticate_certificate_with(&self.c.user, cert, hash, agent).await {
                    Ok(r) => settle!(r.into()),
                    Err(e) => self.notes.push(format!("The agent did not sign: {e}")),
                }
            } else if let Some(file) = files.iter().find(|f| f.public.as_ref().is_some_and(|p| *p.key_data() == data))
                && let Some(key) = self.private(file).await?
            {
                let r = self.handle.authenticate_openssh_cert(&self.c.user, PrivateKeyWithHashAlg::new(key, hash), cert).await?;
                settle!(r.into());
            }
        }
        for id in held {
            let Some(agent) = &mut agent else { break };
            let key = id.public_key().into_owned();
            let name = match &id {
                AgentIdentity::Certificate { certificate, .. } => format!("certificate {}", certificate.key_id()),
                _ => key.fingerprint(HashAlg::Sha256).to_string(),
            };
            if !self.new_offer(name) {
                continue;
            }
            let Ok(hash) = self.hash(&key.algorithm()).await else {
                self.notes.push(sha1_only(&id.comment()));
                continue;
            };
            let result = match id {
                AgentIdentity::Certificate { certificate, .. } => self.handle.authenticate_certificate_with(&self.c.user, certificate, hash, agent).await,
                _ => self.handle.authenticate_publickey_with(&self.c.user, key, hash, agent).await,
            };
            match result {
                Ok(r) => settle!(r.into()),
                Err(e) => self.notes.push(format!("The agent did not sign: {e}")),
            }
        }
        for file in &files {
            if matches!(file.private, Private::None) {
                continue;
            }
            let name = match &file.public {
                Some(p) => p.fingerprint(HashAlg::Sha256).to_string(),
                None => file.path.display().to_string(),
            };
            if !self.new_offer(name) {
                continue;
            }
            if let (Some(public), Private::Locked(_)) = (&file.public, &file.private)
                && !self.secrets.keys.lock().unwrap().contains_key(&file.path)
            {
                // Ask for the passphrase only when the server wants this key.
                let Ok(hash) = self.hash(&public.algorithm()).await else {
                    self.notes.push(sha1_only(&file.path.display()));
                    continue;
                };
                match self.handle.authenticate_publickey_with(&self.c.user, public.clone(), hash, &mut Probe).await {
                    Ok(r) => {
                        settle!(r.into());
                        continue;
                    }
                    Err(Probed::Accepted) => {}
                    Err(Probed::Lost) => bail!(russh::Error::Disconnect),
                }
            }
            let Some(key) = self.private(file).await? else { continue };
            let Ok(hash) = self.hash(&key.algorithm()).await else {
                self.notes.push(sha1_only(&file.path.display()));
                continue;
            };
            let r = self.handle.authenticate_publickey(&self.c.user, PrivateKeyWithHashAlg::new(key, hash)).await?;
            settle!(r.into());
        }
        Ok(Outcome::Refused(open))
    }

    /// A file's private key, asking for the passphrase if needed.
    async fn private(&mut self, file: &KeyFile) -> Result<Option<Arc<PrivateKey>>> {
        let text = match &file.private {
            Private::None => return Ok(None),
            Private::Ready(k) => return Ok(Some(k.clone())),
            Private::Locked(t) => t,
        };
        if let Some(k) = self.secrets.keys.lock().unwrap().get(&file.path) {
            return Ok(Some(k.clone()));
        }
        for _ in 0..3 {
            // No answer: go on without this key, as ssh does.
            let Some(pass) = self.ask.ask(&format!("Enter passphrase for key '{}': ", file.path.display()), false).await? else { return Ok(None) };
            if pass.is_empty() {
                return Ok(None);
            }
            let text = text.clone();
            // The key derivation takes a while by design.
            if let Some(k) = tokio::task::spawn_blocking(move || KeyFile::unlock(&text, &pass)).await? {
                let k = Arc::new(k);
                self.secrets.keys.lock().unwrap().insert(file.path.clone(), k.clone());
                return Ok(Some(k));
            }
        }
        self.notes.push(format!("Wrong passphrase for {}.", file.path.display()));
        Ok(None)
    }

    async fn password(&mut self, open: &MethodSet) -> Result<Outcome> {
        let mut open = open.clone();
        let saved = self.secrets.password.lock().unwrap().clone();
        let mut asked = 0;
        let mut next = saved;
        while next.is_some() || asked < self.c.password_prompts {
            let password = match next.take() {
                Some(p) => p,
                None => {
                    asked += 1;
                    let prompt = format!("{}@{}'s password: ", self.c.user, self.c.hostname);
                    match self.ask.ask(&prompt, false).await? {
                        Some(p) => p,
                        None => return self.cancelled(open),
                    }
                }
            };
            match self.handle.authenticate_password(&self.c.user, password.as_str()).await?.into() {
                Outcome::Refused(m) if m.contains(&MethodKind::Password) && !self.handle.is_closed() => open = m,
                Outcome::Refused(m) => return Ok(Outcome::Refused(m)),
                accepted => {
                    *self.secrets.password.lock().unwrap() = Some(password);
                    return Ok(accepted);
                }
            }
        }
        Ok(Outcome::Refused(open))
    }

    /// Questions the server asks (PAM, one-time codes).
    async fn questions(&mut self, open: &MethodSet) -> Result<Outcome> {
        let mut open = open.clone();
        let who = format!("({}@{}) ", self.c.user, self.c.hostname);
        // Saved answers get one try.
        let mut use_saved = !self.secrets.answers.lock().unwrap().is_empty();
        let mut tries = 0;
        while use_saved || tries < self.c.password_prompts {
            tries += u32::from(!use_saved);
            let mut given: Vec<(String, Secret)> = Vec::new();
            let mut reply = self.handle.authenticate_keyboard_interactive_start(&self.c.user, None::<String>).await?;
            loop {
                match reply {
                    KeyboardInteractiveAuthResponse::Success => {
                        self.secrets.answers.lock().unwrap().extend(given);
                        return Ok(Outcome::In);
                    }
                    KeyboardInteractiveAuthResponse::Failure { remaining_methods, partial_success: true } => {
                        self.secrets.answers.lock().unwrap().extend(given);
                        return Ok(Outcome::Partly(remaining_methods));
                    }
                    KeyboardInteractiveAuthResponse::Failure { remaining_methods, .. } => {
                        open = remaining_methods;
                        break;
                    }
                    KeyboardInteractiveAuthResponse::InfoRequest { instructions, prompts, .. } => {
                        let mut answers = Vec::with_capacity(prompts.len());
                        for p in prompts {
                            let text = printable(&p.prompt);
                            let saved = use_saved.then(|| self.secrets.answers.lock().unwrap().get(&text).cloned()).flatten();
                            let answer = match saved {
                                Some(a) => a,
                                None => {
                                    let hint = printable(instructions.trim());
                                    let hint = if hint.is_empty() { hint } else { format!("{hint}\n") };
                                    match self.ask.ask(&format!("{hint}{who}{text}"), p.echo).await? {
                                        Some(a) => a,
                                        None => return self.cancelled(open),
                                    }
                                }
                            };
                            answers.push(answer.to_string());
                            // A one-time code is of no use again.
                            if text.to_ascii_lowercase().contains("password") {
                                given.push((text, answer));
                            }
                        }
                        reply = self.handle.authenticate_keyboard_interactive_respond(answers).await?;
                    }
                }
            }
            if self.handle.is_closed() || !open.contains(&MethodKind::KeyboardInteractive) {
                break;
            }
            use_saved = false;
        }
        Ok(Outcome::Refused(open))
    }

    fn cancelled(&self, open: MethodSet) -> Result<Outcome> {
        if self.ask.silent {
            // Nobody was asked: other methods may still work.
            return Ok(Outcome::Refused(open));
        }
        bail!("ssh: {}@{}: login cancelled", self.c.user, self.c.hostname)
    }
}

fn sha1_only(key: &dyn std::fmt::Display) -> String {
    format!("The RSA key {key} was not used: the server accepts it only with SHA-1 signatures.")
}

/// Text from the server without control characters.
pub fn printable(s: &str) -> String {
    s.chars().filter(|c| !c.is_control() || *c == '\n').collect()
}
