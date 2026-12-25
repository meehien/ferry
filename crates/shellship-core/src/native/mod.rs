//! ShellShip's built-in SSH engine, for computers without OpenSSH or users who
//! prefer it. It speaks the protocol through `russh`, and reads the same
//! `~/.ssh` files as `ssh`: configuration, keys, known servers, the agent.
//!
//! A [`Native`] holds the logged-in connections to one destination. Most
//! channels share the first one; streams of file data get their own, because
//! a stream that waits (a paused transfer) holds up everything else on its
//! connection.

pub mod auth;
pub mod config;
pub mod keys;
pub mod known_hosts;
pub mod pipe;
pub mod prompt;

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use russh::client::{self, DisconnectReason, Handle, Msg};
use russh::keys::{Algorithm, HashAlg, PublicKey, PublicKeyOrCertificate};
use russh::{Disconnect, Preferred};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;

use crate::channel::Channel;
use crate::log::{Level, log};
use crate::serverinfo::Security;
use crate::sftp::{SessionEnded, why_ended};
use crate::ssh::Target;
use auth::Secrets;
use config::{HostConfig, Proxy, Strict};
use known_hosts::Known;
use prompt::Prompter;

/// Jump hosts that lead to jump hosts.
const MAX_JUMPS: usize = 8;
/// A channel's window. The server collects up to this much before it sends, so
/// a larger one makes it work in bursts: with 16 MiB a 2.5 Gbit/s network was
/// less than half used.
pub(crate) const WINDOW: u32 = 4 << 20;
/// Spare connections kept for the next stream of file data.
const MAX_IDLE: usize = 4;

/// What the connection's task found out.
#[derive(Default)]
struct State {
    /// The server showed its key: from here on the user may be thinking.
    key_seen: bool,
    /// A key that does not match was let through (`StrictHostKeyChecking no`).
    distrusted: bool,
    ended: Option<String>,
    security: Security,
}

/// russh's callbacks.
pub struct Client {
    c: Arc<HostConfig>,
    ask: Prompter,
    state: Arc<Mutex<State>>,
}

impl client::Handler for Client {
    type Error = anyhow::Error;

    async fn check_server_key(&mut self, shown: &PublicKeyOrCertificate) -> Result<bool> {
        let key = match shown {
            PublicKeyOrCertificate::PublicKey { key, .. } => key.clone(),
            PublicKeyOrCertificate::Certificate(cert) => PublicKey::from(cert.public_key().clone()),
        };
        {
            let mut s = self.state.lock().unwrap();
            s.key_seen = true;
            s.security.fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
            log(Level::Normal, &self.c.label(), || format!("The server's key: {} {}", known_hosts::type_name(&key.algorithm()), s.security.fingerprint));
        }
        if let PublicKeyOrCertificate::Certificate(cert) = shown {
            if known_hosts::check_certificate(&self.c, cert) {
                return Ok(true);
            }
        }
        self.trust(&key).await?;
        Ok(true)
    }

    async fn kex_done(&mut self, _secret: Option<&[u8]>, names: &russh::Names, session: &mut client::Session) -> Result<()> {
        let software = String::from_utf8_lossy(session.remote_sshid()).into_owned();
        let cipher = names.server_cipher.as_ref().to_string();
        let s = &mut self.state.lock().unwrap().security;
        s.software = auth::printable(software.trim().trim_start_matches("SSH-2.0-"));
        s.kex = names.kex.as_ref().into();
        s.key = names.key.as_str().into();
        s.mac = if cipher.contains("gcm") || cipher.contains("poly1305") { String::new() } else { names.server_mac.as_ref().into() };
        s.cipher = cipher;
        log(Level::Detail, &self.c.label(), || format!("{} with {}, {}, {}", s.software, s.kex, s.key, s.cipher));
        s.compression = if matches!(names.server_compression, russh::compression::Compression::None) { "none" } else { "zlib" }.into();
        Ok(())
    }

    async fn disconnected(&mut self, reason: DisconnectReason<Self::Error>) -> Result<()> {
        let (text, result) = match reason {
            DisconnectReason::ReceivedDisconnect(d) => (format!("the server ended the connection: {}", auth::printable(d.message.trim())), Ok(())),
            DisconnectReason::Error(e) => (format!("{e:#}"), Err(e)),
        };
        log(Level::Detail, &self.c.label(), || format!("The connection ended: {text}"));
        self.state.lock().unwrap().ended.get_or_insert(text);
        result
    }
}

impl Client {
    async fn trust(&self, key: &PublicKey) -> Result<()> {
        let c = &self.c;
        let kind = known_hosts::type_name(&key.algorithm());
        let print = key.fingerprint(HashAlg::Sha256).to_string();
        const FAILED: &str = "Host key verification failed.";
        match known_hosts::check(c, key)? {
            Known::Yes => Ok(()),
            Known::Revoked => bail!("ssh: The {kind} key of {} is marked as revoked.\n{FAILED}", c.hostname),
            Known::Changed { file, line } => {
                if c.strict == Strict::No {
                    self.state.lock().unwrap().distrusted = true;
                    return Ok(());
                }
                // ssh's text, which the front ends know.
                bail!(
                    "ssh: WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!\n\
                     IT IS POSSIBLE THAT SOMEONE IS DOING SOMETHING NASTY!\n\
                     The fingerprint for the {kind} key sent by the remote host is\n{print}.\n\
                     Offending {kind} key in {}:{line}\n{FAILED}",
                    file.display()
                )
            }
            Known::New { other_types } => match c.strict {
                Strict::Yes => bail!("ssh: No {kind} host key is known for {} and you have requested strict checking.\n{FAILED}", known_hosts::saved_name(c)),
                Strict::AcceptNew | Strict::No => known_hosts::add(c, key).context("ssh: saving the server's key"),
                Strict::Ask => {
                    let known = if other_types { "\nbut keys of different type are already known for this host." } else { "." };
                    let question = format!(
                        "The authenticity of host '{}' can't be established{known}\n{kind} key fingerprint is: {print}\n\
                         Are you sure you want to continue connecting (yes/no/[fingerprint])? ",
                        known_hosts::name_with_port(&c.hostname, c.port)
                    );
                    let answer = self.ask.ask(&question, true).await?;
                    let answer = answer.as_deref().map(|a| a.trim().to_string()).unwrap_or_default();
                    if !answer.eq_ignore_ascii_case("yes") && answer != print {
                        bail!("ssh: {FAILED}");
                    }
                    known_hosts::add(c, key).context("ssh: saving the server's key")
                }
            },
        }
    }
}

/// One logged-in connection.
struct Connection {
    handle: Option<Handle<Client>>,
    state: Arc<Mutex<State>>,
    /// The way there.
    _jump: Option<Arc<Connection>>,
    _proxy: Option<tokio::process::Child>,
}

impl Connection {
    fn handle(&self) -> &Handle<Client> {
        self.handle.as_ref().expect("present until dropped")
    }

    fn is_closed(&self) -> bool {
        self.handle().is_closed()
    }

    fn why_closed(&self) -> String {
        self.state.lock().unwrap().ended.clone().unwrap_or_else(|| "connection closed".into())
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        if let (Some(h), Ok(rt)) = (self.handle.take(), tokio::runtime::Handle::try_current())
            && !h.is_closed()
        {
            rt.spawn(async move {
                let _ = h.disconnect(Disconnect::ByApplication, "", "").await;
            });
        }
    }
}

/// The TCP connections of one slot (see [`crate::ssh::Master::with_slot`]).
#[derive(Default)]
struct Line {
    main: tokio::sync::Mutex<Option<Arc<Connection>>>,
    /// More of them, for servers that limit the channels per connection.
    more: Mutex<Vec<Arc<Connection>>>,
}

pub struct Native {
    target: Target,
    /// By `user@host:port`, jump hosts included.
    secrets: Mutex<HashMap<String, Arc<Secrets>>>,
    lines: Mutex<HashMap<usize, Arc<Line>>>,
    idle: Mutex<Vec<Arc<Connection>>>,
}

/// What a channel runs.
pub enum Request<'a> {
    Exec(&'a [u8]),
    Subsystem(&'a str),
    /// A command on a terminal, or the user's shell: TERM, columns, rows.
    Terminal(Option<&'a [u8]>, String, u32, u32),
}

type Opened = (russh::Channel<Msg>, Arc<Connection>);

impl Native {
    pub fn new(target: Target) -> Native {
        Native { target, secrets: Default::default(), lines: Default::default(), idle: Default::default() }
    }

    fn line(&self, slot: usize) -> Arc<Line> {
        self.lines.lock().unwrap().entry(slot).or_default().clone()
    }

    pub async fn is_connected(&self, slot: usize) -> bool {
        let line = self.line(slot);
        let main = line.main.lock().await;
        main.as_ref().is_some_and(|c| !c.is_closed())
    }

    pub async fn close(&self) {
        let lines: Vec<Arc<Line>> = self.lines.lock().unwrap().drain().map(|(_, l)| l).collect();
        let mut all: Vec<Arc<Connection>> = std::mem::take(&mut *self.idle.lock().unwrap());
        for l in lines {
            all.extend(l.main.lock().await.take());
            all.append(&mut l.more.lock().unwrap());
        }
        for c in all {
            let _ = c.handle().disconnect(Disconnect::ByApplication, "", "").await;
        }
    }

    /// See [`crate::ssh::Master::security`].
    pub(crate) async fn security(&self) -> Result<Security> {
        let main = self.main(0).await?;
        let s = main.state.lock().unwrap().security.clone();
        Ok(s)
    }

    /// The slot's first connection, logging in if needed.
    async fn main(&self, slot: usize) -> Result<Arc<Connection>> {
        let line = self.line(slot);
        let mut main = line.main.lock().await;
        if let Some(c) = main.as_ref().filter(|c| !c.is_closed()) {
            return Ok(c.clone());
        }
        let c = Arc::new(if slot == 0 {
            self.connect(false).await?
        } else {
            // The first connection collects what the login needs.
            Box::pin(self.main(0)).await?;
            self.connect(true).await?
        });
        *main = Some(c.clone());
        Ok(c)
    }

    /// A new connection; `silent`: without asking the user anything.
    async fn connect(&self, silent: bool) -> Result<Connection> {
        let target = self.target.clone();
        // It may run commands and read many files.
        let c = tokio::task::spawn_blocking(move || config::resolve(&target)).await??;
        let ask = Prompter { env: self.target.env.clone(), silent };
        connect(self, c, ask, 0).await
    }

    fn secrets(&self, c: &HostConfig) -> Arc<Secrets> {
        self.secrets.lock().unwrap().entry(format!("{}@{}:{}", c.user, c.hostname, c.port)).or_default().clone()
    }

    /// A session channel on one of the slot's connections.
    async fn session(&self, slot: usize) -> Result<Opened> {
        let main = self.main(slot).await?;
        let refused = match main.handle().channel_open_session().await {
            Ok(ch) => return Ok((ch, main)),
            Err(russh::Error::ChannelOpenFailure(why)) => why,
            Err(e) => return Err(lost(&main, &e)),
        };
        // The server's limit of channels per connection.
        let line = self.line(slot);
        let more: Vec<_> = {
            let mut m = line.more.lock().unwrap();
            m.retain(|c| !c.is_closed());
            m.clone()
        };
        for c in more {
            if let Ok(ch) = c.handle().channel_open_session().await {
                return Ok((ch, c));
            }
        }
        let c = Arc::new(self.connect(true).await.map_err(|_| anyhow!("ssh: the server opens no more channels ({refused:?})"))?);
        let ch = c.handle().channel_open_session().await.map_err(|e| lost(&c, &e))?;
        line.more.lock().unwrap().push(c.clone());
        Ok((ch, c))
    }

    pub async fn open(self: &Arc<Self>, slot: usize, request: Request<'_>) -> Result<Channel> {
        let (ch, c) = self.session(slot).await?;
        pipe::start(ch, c, request, None).await
    }

    /// A command on a terminal, with a way to tell its new size. None: the user's shell, for which the server shows its
    /// welcome text.
    pub async fn open_terminal(self: &Arc<Self>, slot: usize, command: Option<&[u8]>, term: &str, size: (u32, u32)) -> Result<(Channel, pipe::Size)> {
        let (ch, c) = self.session(slot).await?;
        pipe::start_sized(ch, c, Request::Terminal(command, term.to_string(), size.0, size.1), None).await
    }

    /// A command that streams file data, on a connection of its own.
    pub async fn open_bulk(self: &Arc<Self>, slot: usize, command: &[u8]) -> Result<Channel> {
        self.main(slot).await?;
        if slot != 0 {
            // It has nothing else to do, and a second login takes time.
            return self.open(slot, Request::Exec(command)).await;
        }
        loop {
            let idle = self.idle.lock().unwrap().pop();
            let c = match idle {
                Some(c) if c.is_closed() => continue,
                Some(c) => c,
                None => match self.connect(true).await {
                    Ok(c) => Arc::new(c),
                    // The login needs the user (a one-time code): share.
                    Err(_) => return self.open(slot, Request::Exec(command)).await,
                },
            };
            let Ok(ch) = c.handle().channel_open_session().await else { continue };
            let back = Lease { to: Arc::downgrade(self), c: c.clone() };
            return pipe::start(ch, c, Request::Exec(command), Some(back)).await;
        }
    }
}

/// Puts a connection back among the idle ones when its stream has ended.
pub(crate) struct Lease {
    to: std::sync::Weak<Native>,
    c: Arc<Connection>,
}

impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(n) = self.to.upgrade()
            && !self.c.is_closed()
        {
            let mut idle = n.idle.lock().unwrap();
            if idle.len() < MAX_IDLE {
                idle.push(self.c.clone());
            }
        }
    }
}

// ---- connecting ---------------------------------------------------------------------

trait Stream: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Stream for T {}

type Connecting<'a> = Pin<Box<dyn Future<Output = Result<Connection>> + Send + 'a>>;

fn connect(native: &Native, c: HostConfig, ask: Prompter, depth: usize) -> Connecting<'_> {
    Box::pin(async move {
        if depth > MAX_JUMPS {
            bail!("ssh: too many jump hosts");
        }
        log(Level::Detail, &c.label(), || match &c.proxy {
            Proxy::None => "Connecting".into(),
            Proxy::Command(_) => "Connecting through the ProxyCommand".into(),
            Proxy::Jump(hosts) => format!("Connecting through {}", hosts.join(", ")),
        });
        let (mut jump, mut child) = (None, None);
        let stream: Box<dyn Stream> = match &c.proxy {
            Proxy::None => Box::new(tcp(&c).await?),
            Proxy::Command(command) => {
                let mut p = tokio::process::Command::from(crate::os::shell(&if cfg!(windows) { command.clone() } else { format!("exec {command}") }));
                p.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).kill_on_drop(true);
                let mut p = p.spawn().context("ssh: starting the ProxyCommand")?;
                let (stdin, stdout) = (p.stdin.take().context("stdin")?, p.stdout.take().context("stdout")?);
                child = Some(p);
                Box::new(tokio::io::join(stdout, stdin))
            }
            Proxy::Jump(hosts) => {
                let (last, before) = hosts.split_last().context("ssh: ProxyJump is empty")?;
                let mut t = jump_target(last)?;
                t.env = ask.env.clone();
                if !before.is_empty() {
                    t.options.push(format!("ProxyJump={}", before.join(",")));
                }
                let jc = tokio::task::spawn_blocking(move || config::resolve(&t)).await??;
                let via = connect(native, jc, ask.clone(), depth + 1).await.with_context(|| format!("jump host {last}"))?;
                let ch = via.handle().channel_open_direct_tcpip(c.hostname.clone(), c.port.into(), "127.0.0.1", 0).await
                    .map_err(|e| anyhow!("ssh: jump host {last} can't reach {} port {}: {e}", c.hostname, c.port))?;
                jump = Some(Arc::new(via));
                Box::new(ch.into_stream())
            }
        };
        let ask = Prompter { silent: ask.silent || c.batch, ..ask };
        let secrets = native.secrets(&c);
        let settings = Arc::new(settings(&c)?);
        let mut c = c;
        let state = Arc::new(Mutex::new(State::default()));
        let client = Client { c: Arc::new(c.clone()), ask: ask.clone(), state: state.clone() };
        let shake = client::connect_stream(settings, stream, client);
        let late = {
            // A proxy command may have questions of its own.
            let limit = (c.timeout_given || !matches!(c.proxy, Proxy::Command(_))).then_some(c.connect_timeout);
            let state = state.clone();
            async move {
                match limit {
                    Some(t) => tokio::time::sleep(t).await,
                    None => std::future::pending().await,
                }
                if state.lock().unwrap().key_seen {
                    std::future::pending::<()>().await;
                }
            }
        };
        let handle = tokio::select! {
            h = shake => h.map_err(|e| explain(&c, e))?,
            _ = late => return Err(why_ended(format!("ssh: connect to host {} port {}: Connection timed out during the key exchange", c.hostname, c.port))),
        };
        let mut connection = Connection { handle: Some(handle), state: state.clone(), _jump: jump, _proxy: child };
        if state.lock().unwrap().distrusted {
            // Never type a password into a server that may be another one.
            c.methods.retain(|m| m == "publickey");
        }
        let login = auth::login(connection.handle.as_mut().expect("just set"), &c, &ask, &secrets).await;
        if let Err(e) = login {
            if connection.is_closed() && e.downcast_ref::<russh::Error>().is_some() {
                return Err(why_ended(format!("ssh: {}: {}", c.hostname, connection.why_closed())));
            }
            return Err(explain(&c, e));
        }
        Ok(connection)
    })
}

/// "user@host:port" of a ProxyJump.
fn jump_target(s: &str) -> Result<Target> {
    let (user, rest) = match s.rsplit_once('@') {
        Some((u, r)) => (Some(u), r),
        None => (None, s),
    };
    let (host, port) = match rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
        Some((h, p)) => (h, p.strip_prefix(':')),
        None => match rest.split_once(':') {
            // More than one colon: a bare IPv6 address.
            Some((h, p)) if !p.contains(':') => (h, Some(p)),
            _ => (rest, None),
        },
    };
    let mut t = Target::new(host);
    t.user = user.map(String::from);
    t.port = port.map(|p| p.parse()).transpose().with_context(|| format!("ssh: “{s}” is not a jump host"))?;
    Ok(t)
}

async fn tcp(c: &HostConfig) -> Result<TcpStream> {
    let found = tokio::net::lookup_host((c.hostname.as_str(), c.port)).await;
    let addresses: Vec<_> = found.map_err(|e| why_ended(format!("ssh: Could not resolve hostname {}: {}", c.hostname, plain(&e))))?
        .filter(|a| c.ipv6.is_none_or(|six| six == a.is_ipv6()))
        .collect();
    let mut last = "no address of the family asked for".to_string();
    for a in addresses {
        let result = tokio::time::timeout(c.connect_timeout, TcpStream::connect(a)).await.unwrap_or_else(|_| Err(std::io::ErrorKind::TimedOut.into()));
        match result {
            Ok(s) => {
                let _ = s.set_nodelay(true);
                return Ok(s);
            }
            Err(e) => last = plain(&e),
        }
    }
    Err(why_ended(format!("ssh: connect to host {} port {}: {last}", c.hostname, c.port)))
}

/// An I/O error without "(os error 111)".
fn plain(e: &std::io::Error) -> String {
    let s = e.to_string();
    s.split(" (os error").next().unwrap_or(&s).trim_start_matches("failed to lookup address information: ").to_string()
}

/// Errors in the way ssh words them.
fn explain(c: &HostConfig, e: anyhow::Error) -> anyhow::Error {
    let text = match e.downcast_ref::<russh::Error>() {
        Some(russh::Error::NoCommonAlgo { kind, theirs, .. }) => {
            format!("Unable to negotiate with {} port {}: no matching {} found. Their offer: {}", c.hostname, c.port, format!("{kind:?}").to_lowercase(), theirs.join(","))
        }
        Some(russh::Error::HUP | russh::Error::Disconnect) => format!("Connection closed by {} port {}", c.hostname, c.port),
        Some(russh::Error::IO(io)) => format!("{} port {}: {}", c.hostname, c.port, plain(io)),
        Some(other) => format!("{} port {}: {other}", c.hostname, c.port),
        None => {
            let s = format!("{e:#}");
            return if s.starts_with("ssh:") { e } else { why_ended(format!("ssh: {s}")) };
        }
    };
    let text = format!("ssh: {text}");
    if e.downcast_ref::<russh::Error>().is_some_and(is_lost) { SessionEnded::new(text).into() } else { why_ended(text) }
}

/// russh's ways to say that the connection has ended.
fn is_lost(e: &russh::Error) -> bool {
    use russh::Error::*;
    matches!(e, HUP | Disconnect | IO(_) | ConnectionTimeout | KeepaliveTimeout | InactivityTimeout | SendError | RecvError)
}

/// Why a request on this connection had no answer.
fn lost(c: &Connection, e: &russh::Error) -> anyhow::Error {
    let text = if c.is_closed() { format!("ssh: {}", c.why_closed()) } else { format!("ssh: {e}") };
    if c.is_closed() || is_lost(e) { SessionEnded::new(text).into() } else { why_ended(text) }
}

// ---- algorithms ---------------------------------------------------------------------

/// Apply a list from the configuration (`a,b`, `+a`, `-a`, `^a`) to the
/// defaults.
fn adjust(spec: Option<&str>, defaults: Vec<String>, what: &str, supported: impl Fn(&str) -> bool) -> Result<Vec<String>> {
    let Some(spec) = spec else { return Ok(defaults) };
    let split = |s: &str| -> Vec<String> { s.split(',').map(|n| n.trim().to_string()).filter(|n| supported(n)).collect() };
    let mut list = if let Some(more) = spec.strip_prefix('+') {
        defaults.into_iter().chain(split(more)).collect()
    } else if let Some(less) = spec.strip_prefix('-') {
        defaults.into_iter().filter(|n| !config::matches_list(less, n)).collect()
    } else if let Some(first) = spec.strip_prefix('^') {
        split(first).into_iter().chain(defaults).collect()
    } else {
        split(spec)
    };
    let mut seen = Vec::new();
    list.retain(|n| {
        let new = !seen.contains(n);
        seen.push(n.clone());
        new
    });
    if list.is_empty() {
        bail!("ssh: ShellShip's built-in SSH supports none of the {what} set in the SSH configuration ({spec})");
    }
    Ok(list)
}

fn names<T: AsRef<str>>(list: &[T]) -> Vec<String> {
    list.iter().map(|n| n.as_ref().to_string()).collect()
}

fn settings(c: &HostConfig) -> Result<client::Config> {
    let d = Preferred::DEFAULT;
    // Markers, not algorithms: they always stay.
    let (markers, kex): (Vec<_>, Vec<_>) = d.kex.iter().copied().partition(|k| k.as_ref().starts_with("ext-info") || k.as_ref().starts_with("kex-strict"));
    let mut kex: Vec<russh::kex::Name> = adjust(c.kex.as_deref(), names(&kex), "key exchange methods", |n| russh::kex::Name::try_from(n).is_ok())?
        .iter().filter_map(|n| n.as_str().try_into().ok()).collect();
    kex.extend(markers);
    let cipher: Vec<russh::cipher::Name> = adjust(c.ciphers.as_deref(), names(&d.cipher), "ciphers", |n| n != "none" && n != "clear" && russh::cipher::Name::try_from(n).is_ok())?
        .iter().filter_map(|n| n.as_str().try_into().ok()).collect();
    let mac: Vec<russh::mac::Name> = adjust(c.macs.as_deref(), names(&d.mac), "MACs", |n| n != "none" && russh::mac::Name::try_from(n).is_ok())?
        .iter().filter_map(|n| n.as_str().try_into().ok()).collect();

    // SHA-1 signatures only when asked for, like OpenSSH.
    let types: Vec<String> = d.key.iter().filter(|k| !matches!(k, Algorithm::Rsa { hash: None })).map(|k| k.to_string()).collect();
    let mut types = adjust(c.host_key_algorithms.as_deref(), types, "host key types", |n| Algorithm::new(n).is_ok())?;
    let (saved, authority) = known_hosts::saved_types(c);
    if c.host_key_algorithms.is_none() {
        // Types already known for this server first (rsa-sha2-* are "ssh-rsa" keys).
        types.sort_by_key(|t| !saved.iter().any(|s| s == t || (s == "ssh-rsa" && t.starts_with("rsa-"))));
    }
    let key: Vec<Algorithm> = types.iter().filter_map(|t| Algorithm::new(t).ok()).collect();
    let mut preferred = Preferred { kex: kex.into(), cipher: cipher.into(), mac: mac.into(), ..d };
    if authority {
        preferred.host_key_certificates = key.clone().into();
    }
    preferred.key = key.into();
    if c.compression {
        let (none, zlib): (Vec<_>, Vec<_>) = preferred.compression.iter().copied().partition(|n| n.as_ref() == "none");
        preferred.compression = zlib.into_iter().chain(none).collect::<Vec<_>>().into();
    }
    Ok(client::Config {
        client_id: russh::SshId::Standard(concat!("SSH-2.0-ShellShip_", env!("CARGO_PKG_VERSION")).into()),
        window_size: WINDOW,
        maximum_packet_size: 65535,
        nodelay: true,
        keepalive_interval: Some(c.alive_interval.max(Duration::from_secs(1))),
        keepalive_max: c.alive_max,
        preferred,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jump_hosts() {
        let t = |s: &str| {
            let t = jump_target(s).unwrap();
            (t.user, t.host, t.port)
        };
        assert_eq!(t("a"), (None, "a".into(), None));
        assert_eq!(t("me@a:23"), (Some("me".into()), "a".into(), Some(23)));
        assert_eq!(t("[::1]:23"), (None, "::1".into(), Some(23)));
        assert_eq!(t("fe80::1"), (None, "fe80::1".into(), None));
        assert!(jump_target("a:x").is_err());
    }

    #[test]
    fn algorithm_lists() {
        let base = || vec!["a".to_string(), "b1".into(), "b2".into()];
        let f = |s: &str| adjust(Some(s), base(), "x", |n| n != "bad");
        assert_eq!(f("c,bad,a").unwrap(), ["c", "a"]);
        assert_eq!(f("+c,a").unwrap(), ["a", "b1", "b2", "c"]);
        assert_eq!(f("-b*").unwrap(), ["a"]);
        assert_eq!(f("^b2").unwrap(), ["b2", "a", "b1"]);
        assert!(f("bad").is_err());
    }

    #[test]
    fn settings_from_the_configuration() {
        let mut t = Target::new("h");
        t.options = vec!["Ciphers=aes128-ctr,nonsense".into(), "HostKeyAlgorithms=^rsa-sha2-256".into(), "UserKnownHostsFile=none".into(), "GlobalKnownHostsFile=none".into()];
        let s = settings(&config::resolve(&t).unwrap()).unwrap();
        assert_eq!(names(&s.preferred.cipher), ["aes128-ctr"]);
        assert_eq!(s.preferred.key[0].to_string(), "rsa-sha2-256");
        assert!(s.preferred.kex.iter().any(|k| k.as_ref().starts_with("kex-strict-c")));
        assert!(!s.preferred.key.iter().any(|k| matches!(k, Algorithm::Rsa { hash: None })));
    }
}
