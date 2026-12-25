//! A session with a server's files: SFTP v3 over one SSH channel, or
//! [`Shell`] commands and scp where the server has no SFTP.
//!
//! Requests are encoded and queued without waiting (`send_*` returns a
//! [`Pending`]), so callers keep many requests in flight; a writer task
//! batches them onto the pipe and a reader task routes replies by id.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use anyhow::{Context, Result, anyhow, bail};
use bytes::{BufMut, Bytes, BytesMut};
use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader, BufWriter};
use tokio::sync::{mpsc, oneshot};

use super::proto::*;
use crate::channel::{Channel, Reader, Stderr, Writer};
use crate::log::{Level, log};
use crate::shell::{self, Shell};
use crate::ssh::{Master, Negotiated, Protocol};

type Reply = Result<Response, Arc<anyhow::Error>>;

/// Bytes of a message before its content: length, type and number.
const MESSAGE: usize = 9;

struct Shared {
    pending: Mutex<HashMap<u32, oneshot::Sender<Reply>>>,
    /// Set when the channel died; later requests fail with this.
    dead: Mutex<Option<Arc<anyhow::Error>>>,
    stderr: Stderr,
    /// For the log.
    server: String,
}

/// Runs the sftp-server program from where systems install it. The marker
/// lets [`shell::skip_to_marker`] pass over what the login shell prints.
const SFTP_SERVER: &str = "exec sh -c 'printf \"SHELLSHIP-BEGIN\\n\"; for p in /usr/lib/openssh/sftp-server /usr/lib/ssh/sftp-server \
/usr/libexec/openssh/sftp-server /usr/libexec/sftp-server /usr/libexec/ssh/sftp-server /usr/lib/sftp-server \
/usr/local/libexec/sftp-server /usr/local/lib/sftp-server /usr/sbin/sftp-server /opt/libexec/sftp-server; do \
[ -x \"$p\" ] && exec \"$p\"; done; command -v sftp-server >/dev/null && exec sftp-server; echo no sftp-server >&2; exit 127'";

/// Longest answer to INIT. Text from a login shell read as a length is far more.
const MAX_VERSION: usize = 256 * 1024;

/// One session. Cheap to clone; all clones share the channel.
#[derive(Clone)]
pub struct Session {
    link: Link,
    codec: Option<crate::codec::NameCodec>,
}

#[derive(Clone)]
enum Link {
    Sftp(Arc<Sftp>),
    Shell(Arc<Shell>),
}

struct Sftp {
    out: mpsc::UnboundedSender<Bytes>,
    shared: Arc<Shared>,
    next_id: AtomicU32,
    /// Keeps the channel open.
    _channel: Mutex<Channel>,
    extensions: Vec<String>,
    limits: Limits,
}

/// The session is over, with what is known about the cause.
#[derive(Debug)]
pub struct SessionEnded(String);

impl SessionEnded {
    pub(crate) fn new(why: String) -> Self {
        SessionEnded(why)
    }
}

impl std::fmt::Display for SessionEnded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SessionEnded {}

/// Does this say that the connection was lost, or that the network is away? For
/// what `ssh` says, which has no other sign of it.
#[must_use]
pub fn says_lost(message: &str) -> bool {
    let m = message.to_ascii_lowercase();
    let denied = ["permission denied", "host key", "cancelled"].iter().any(|w| m.contains(w));
    !denied && ["connection", "broken pipe", "closed", "timed out", "timeout", "reset", "unreachable", "no route", "resolve"].iter().any(|w| m.contains(w))
}

/// The error with this text; a lost connection can be told from the others.
pub(crate) fn why_ended(message: String) -> anyhow::Error {
    if says_lost(&message) { SessionEnded(message).into() } else { anyhow::anyhow!(message) }
}

/// Old files that wait under these names until the new ones are in their place.
/// Each next try for a file has the same temporary name.
static ASIDE: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

/// A request that has been sent; await its reply with [`Pending::wait`].
pub struct Pending(oneshot::Receiver<Reply>);

/// Whether a name in a server's listing names an entry of that folder. Local
/// paths are built from these names, so one with a slash could lead out of the
/// download folder. Such names are left out, as OpenSSH's sftp does.
fn is_plain_name(name: &str) -> bool {
    !matches!(name, "" | "." | "..") && !name.contains(['/', '\0'])
}

impl Pending {
    pub async fn wait(mut self) -> Result<Response> {
        self.answer().await
    }

    /// The same for a request that stays in a list until it has its answer.
    pub(crate) async fn answer(&mut self) -> Result<Response> {
        match (&mut self.0).await {
            Ok(Ok(r)) => Ok(r),
            Ok(Err(e)) => Err(SessionEnded(format!("{e:#}")).into()),
            Err(_) => Err(SessionEnded("SFTP channel closed".into()).into()),
        }
    }
}

/// An open remote file or directory.
#[derive(Clone, Debug)]
pub struct Handle(pub Bytes);

impl Sftp {
    /// Encode and queue a request; returns immediately.
    fn send(&self, typ: u8, body: impl FnOnce(&mut BytesMut)) -> Result<Pending> {
        let mut b = BytesMut::with_capacity(64);
        b.put_bytes(0, MESSAGE);
        body(&mut b);
        self.send_message(typ, b)
    }

    /// A message whose first bytes ([`MESSAGE`]) are free: for its length, type and number.
    fn send_message(&self, typ: u8, mut b: BytesMut) -> Result<Pending> {
        if let Some(e) = self.shared.dead.lock().unwrap().as_ref() {
            return Err(SessionEnded(format!("SFTP channel closed: {e:#}")).into());
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let len = (b.len() - 4) as u32;
        b[..4].copy_from_slice(&len.to_be_bytes());
        b[4] = typ;
        b[5..MESSAGE].copy_from_slice(&id.to_be_bytes());
        log(Level::Debug, &self.shared.server, || request_text(typ, id, &b[9..]));
        let (tx, rx) = oneshot::channel();
        self.shared.pending.lock().unwrap().insert(id, tx);
        if self.out.send(b.freeze()).is_err() {
            self.shared.pending.lock().unwrap().remove(&id);
            return Err(SessionEnded("SFTP channel closed".into()).into());
        }
        Ok(Pending(rx))
    }

}

impl Session {
    /// Open a session on `master` with the protocol its target asks for.
    pub async fn open(master: &Master) -> Result<Self> {
        match master.negotiated() {
            Some(Negotiated::Subsystem) => return Self::subsystem(master).await,
            Some(Negotiated::ServerProgram) => return Self::server_program(master).await,
            Some(Negotiated::Shell(caps)) => return Self::shell_session(master, Some(caps)).await,
            None => {}
        }
        let protocol = master.target().protocol;
        // The user wants this one: no other in its place, which could have other rights.
        if master.has_own_sftp() {
            let s = Self::server_program(master).await.context("the SFTP server command of this connection does not work")?;
            master.set_negotiated(Negotiated::ServerProgram);
            return Ok(s);
        }
        if protocol != Protocol::Scp {
            match Self::subsystem(master).await {
                Ok(s) => {
                    master.set_negotiated(Negotiated::Subsystem);
                    return Ok(s);
                }
                // Go on when the login worked (the shared connection is up) but SFTP did not.
                Err(e) if format!("{e:#}").contains("subsystem request failed") || master.logs_in().await => {
                    log(Level::Normal, &master.label(), || format!("The server's SFTP does not work: {e:#}. Trying its sftp-server program"));
                }
                // No login and no word of ssh why.
                Err(e) if e.chain().any(|c| c.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::UnexpectedEof)) => {
                    return Err(e.context("the connection was closed during the login"));
                }
                Err(e) => return Err(e),
            }
            // Some servers switch the subsystem off but still have the program.
            match Self::server_program(master).await {
                Ok(s) => {
                    master.set_negotiated(Negotiated::ServerProgram);
                    return Ok(s);
                }
                Err(e) if protocol == Protocol::Sftp => {
                    return Err(e.context("this server has no SFTP. Choose Automatic or SCP as its protocol"));
                }
                Err(e) => log(Level::Normal, &master.label(), || format!("The program does not work: {e:#}. Trying SCP and shell commands")),
            }
        }
        let s = Self::shell_session(master, None).await.map_err(|e| match protocol {
            Protocol::Scp => e,
            _ => e.context("this server offers neither SFTP nor SCP"),
        })?;
        if let Some(shell) = s.shell() {
            master.set_negotiated(Negotiated::Shell(shell.caps()));
        }
        Ok(s)
    }

    async fn subsystem(master: &Master) -> Result<Self> {
        Self::open_on(master, master.open_sftp().await?, false).await
    }

    async fn server_program(master: &Master) -> Result<Self> {
        let own = master.target().sftp_server.as_ref().map(|c| {
            format!("exec sh -c {}", crate::ssh::shell_quote(&format!("printf \"SHELLSHIP-BEGIN\\n\"; {c}")))
        });
        log(Level::Detail, &master.label(), || if own.is_some() { "Runs the SFTP server command of this connection" } else { "Runs sftp-server" }.into());
        Self::open_on(master, master.open_exec(own.as_deref().unwrap_or(SFTP_SERVER).as_bytes()).await?, true).await
    }

    async fn shell_session(master: &Master, known: Option<Arc<shell::Caps>>) -> Result<Self> {
        let shell = Shell::open(master, known).await?;
        Ok(Session { link: Link::Shell(Arc::new(shell)), codec: master.target().codec.clone() })
    }

    /// Speak SFTP over an already started channel.
    async fn open_on(master: &Master, mut channel: Channel, marker: bool) -> Result<Self> {
        let mut stdin = channel.stdin.take().context("ssh stdin")?;
        let mut stdout = channel.stdout.take().context("ssh stdout")?;
        let stderr = channel.watch_stderr();

        // INIT / VERSION before anything else (VERSION has no request id).
        let mut init = BytesMut::with_capacity(9);
        init.put_u32(5);
        init.put_u8(SSH_FXP_INIT);
        init.put_u32(3);
        let handshake = async {
            if marker && shell::skip_to_marker(&mut stdout).await?.is_none() {
                return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof));
            }
            stdin.write_all(&init).await?;
            stdin.flush().await?;
            let len = stdout.read_u32().await? as usize;
            if len > MAX_VERSION {
                return Ok(Bytes::new());
            }
            let mut body = vec![0; len];
            stdout.read_exact(&mut body).await?;
            Ok(Bytes::from(body))
        };
        let mut version = match handshake.await {
            Ok(v) => v,
            Err(e) => {
                let _ = channel.wait().await;
                let msg = stderr.finish().await;
                if msg.is_empty() {
                    return Err(anyhow::Error::from(e).context("SFTP handshake failed"));
                }
                // ssh's own messages usually start with "ssh:" already.
                return Err(why_ended(if msg.starts_with("ssh:") { msg } else { format!("ssh: {msg}") }));
            }
        };
        if version.first() != Some(&SSH_FXP_VERSION) {
            bail!("the server did not answer the SFTP handshake");
        }
        let _ = version.split_to(1);
        let server_version = get_u32(&mut version)?;
        if server_version < 3 {
            bail!("server speaks SFTP version {server_version}; need 3");
        }
        let mut extensions = Vec::new();
        while !version.is_empty() {
            let name = get_utf8(&mut version)?;
            let _data = get_string(&mut version)?;
            extensions.push(name);
        }

        let server = master.label();
        log(Level::Detail, &server, || format!("SFTP version {server_version} with {}", if extensions.is_empty() { "no extensions".into() } else { extensions.join(", ") }));
        let shared = Arc::new(Shared { pending: Mutex::new(HashMap::new()), dead: Mutex::new(None), stderr, server });
        let (tx, rx) = mpsc::unbounded_channel();
        tokio::spawn(writer(stdin, rx, shared.clone()));
        tokio::spawn(reader(stdout, shared.clone()));

        let mut sftp = Sftp { out: tx, shared, next_id: AtomicU32::new(1), _channel: Mutex::new(channel), extensions, limits: Limits::default() };
        if sftp.extensions.iter().any(|e| e == "limits@openssh.com") {
            let p = sftp.send(SSH_FXP_EXTENDED, |b| put_string(b, b"limits@openssh.com"))?;
            if let Response::ExtendedReply(data) = p.wait().await? {
                sftp.limits = Limits::decode(data)?;
            }
        }
        Ok(Session { link: Link::Sftp(Arc::new(sftp)), codec: master.target().codec.clone() })
    }

    /// The shell backend, when the server has no SFTP.
    pub(crate) fn shell(&self) -> Option<&Arc<Shell>> {
        match &self.link {
            Link::Shell(s) => Some(s),
            Link::Sftp(_) => None,
        }
    }

    /// "SFTP" or "SCP".
    pub fn protocol(&self) -> &'static str {
        match &self.link {
            Link::Sftp(_) => "SFTP",
            Link::Shell(_) => "SCP",
        }
    }

    /// Folders move faster as one tar stream than file by file here.
    pub fn prefers_tar(&self) -> bool {
        // Tar would store names in the server's encoding.
        self.codec.is_none() && self.shell().is_some_and(|s| s.has_tar())
    }

    /// A path as the server expects it (its file-name encoding).
    fn enc<'a>(&self, path: &'a str) -> std::borrow::Cow<'a, [u8]> {
        match &self.codec {
            Some(c) => std::borrow::Cow::Owned(c.0.encode(path)),
            None => std::borrow::Cow::Borrowed(path.as_bytes()),
        }
    }

    /// A name from the server, decoded with its file-name encoding.
    fn dec(&self, mut e: DirEntry) -> DirEntry {
        if let Some(c) = &self.codec {
            e.name = c.0.decode(&e.raw_name);
        }
        e
    }

    pub fn has_extension(&self, name: &str) -> bool {
        matches!(&self.link, Link::Sftp(s) if s.extensions.iter().any(|e| e == name))
    }

    pub fn limits(&self) -> Limits {
        match &self.link {
            Link::Sftp(s) => s.limits,
            Link::Shell(_) => Limits::default(),
        }
    }

    /// Largest read/write payload the server accepts (OpenSSH: 256 KiB).
    pub fn max_read(&self) -> u32 {
        match self.limits().max_read {
            0 => 32 * 1024, // the safe size every server must accept
            n => n.min(4 * 1024 * 1024) as u32,
        }
    }

    pub fn max_write(&self) -> u32 {
        match self.limits().max_write {
            0 => 32 * 1024,
            n => n.min(4 * 1024 * 1024) as u32,
        }
    }

    /// Encode and queue a request; returns immediately.
    pub fn send(&self, typ: u8, body: impl FnOnce(&mut BytesMut)) -> Result<Pending> {
        match &self.link {
            Link::Sftp(s) => s.send(typ, body),
            Link::Shell(_) => bail!("this server has no SFTP"),
        }
    }

    /// Run a shell operation in the background, answered like a request.
    fn answer(&self, work: impl Future<Output = Result<()>> + Send + 'static) -> Result<Pending> {
        let (tx, rx) = oneshot::channel();
        tokio::spawn(async move {
            let _ = tx.send(match work.await {
                Ok(()) => Ok(Response::Status { code: StatusCode::Ok, message: String::new() }),
                Err(e) => match e.downcast_ref::<StatusError>() {
                    Some(s) => Ok(Response::Status { code: s.code, message: s.message.clone() }),
                    None => Err(Arc::new(e)),
                },
            });
        });
        Ok(Pending(rx))
    }

    // ---- request builders (send now, await later) --------------------------

    pub fn send_open(&self, path: &str, flags: u32, attrs: &Attrs) -> Result<Pending> {
        self.send(SSH_FXP_OPEN, |b| {
            put_string(b, &self.enc(path));
            b.put_u32(flags);
            attrs.encode(b);
        })
    }

    pub fn send_read(&self, h: &Handle, offset: u64, len: u32) -> Result<Pending> {
        self.send(SSH_FXP_READ, |b| {
            put_string(b, &h.0);
            b.put_u64(offset);
            b.put_u32(len);
        })
    }

    /// Write data that is read when the message is made, straight into it.
    pub fn send_write_from(&self, h: &Handle, offset: u64, len: usize, read: impl FnOnce(&mut [u8]) -> std::io::Result<()>) -> Result<Pending> {
        let mut data = BytesMut::with_capacity(MESSAGE + h.0.len() + 16 + len);
        data.put_bytes(0, MESSAGE);
        put_string(&mut data, &h.0);
        data.put_u64(offset);
        data.put_u32(len as u32);
        let from = data.len();
        data.put_bytes(0, len);
        read(&mut data[from..])?;
        match &self.link {
            Link::Sftp(s) => s.send_message(SSH_FXP_WRITE, data),
            Link::Shell(_) => bail!("this server has no SFTP"),
        }
    }

    pub fn send_close(&self, h: &Handle) -> Result<Pending> {
        self.send(SSH_FXP_CLOSE, |b| put_string(b, &h.0))
    }

    /// Have the file written to the server's disk. None: the server can't.
    pub fn send_sync(&self, h: &Handle) -> Result<Option<Pending>> {
        if !self.has_extension("fsync@openssh.com") {
            return Ok(None);
        }
        self.send(SSH_FXP_EXTENDED, |b| {
            put_string(b, b"fsync@openssh.com");
            put_string(b, &h.0);
        })
        .map(Some)
    }

    pub fn send_remove(&self, path: &str) -> Result<Pending> {
        if let Some(sh) = self.shell().cloned() {
            let path = path.to_owned();
            return self.answer(async move { sh.remove(&path).await });
        }
        self.send(SSH_FXP_REMOVE, |b| put_string(b, &self.enc(path)))
    }

    pub fn send_mkdir(&self, path: &str, attrs: &Attrs) -> Result<Pending> {
        if let Some(sh) = self.shell().cloned() {
            let path = path.to_owned();
            return self.answer(async move { sh.mkdir(&path).await });
        }
        self.send(SSH_FXP_MKDIR, |b| {
            put_string(b, &self.enc(path));
            attrs.encode(b);
        })
    }

    pub fn send_setstat(&self, path: &str, attrs: &Attrs) -> Result<Pending> {
        if let Some(sh) = self.shell().cloned() {
            let (path, attrs) = (path.to_owned(), attrs.clone());
            return self.answer(async move { sh.setstat(&path, &attrs).await });
        }
        self.send(SSH_FXP_SETSTAT, |b| {
            put_string(b, &self.enc(path));
            attrs.encode(b);
        })
    }

    /// The attributes of a link itself. None: the server can't.
    pub fn send_link_attrs(&self, path: &str, attrs: &Attrs) -> Result<Option<Pending>> {
        if !self.has_extension("lsetstat@openssh.com") {
            return Ok(None);
        }
        self.send(SSH_FXP_EXTENDED, |b| {
            put_string(b, b"lsetstat@openssh.com");
            put_string(b, &self.enc(path));
            attrs.encode(b);
        })
        .map(Some)
    }

    // ---- convenience calls (send and wait) -----------------------------------

    pub async fn open_file(&self, path: &str, flags: u32, attrs: &Attrs) -> Result<Handle> {
        expect_handle(self.send_open(path, flags, attrs)?.wait().await?).with_context(|| format!("opening {path}"))
    }

    pub async fn close(&self, h: &Handle) -> Result<()> {
        expect_ok(self.send_close(h)?.wait().await?)
    }

    pub async fn stat(&self, path: &str) -> Result<Attrs> {
        if let Some(sh) = self.shell() {
            return sh.stat(path, true).await.with_context(|| format!("stat {path}"));
        }
        let p = self.send(SSH_FXP_STAT, |b| put_string(b, &self.enc(path)))?;
        expect_attrs(p.wait().await?).with_context(|| format!("stat {path}"))
    }

    /// Bytes that this user can still store where `path` is. None: the server can't tell.
    pub async fn free_space(&self, path: &str) -> Result<Option<u64>> {
        if let Some(sh) = self.shell() {
            return sh.free_space(path).await;
        }
        if !self.has_extension("statvfs@openssh.com") {
            return Ok(None);
        }
        let p = self.send(SSH_FXP_EXTENDED, |b| {
            put_string(b, b"statvfs@openssh.com");
            put_string(b, &self.enc(path));
        })?;
        Ok(match p.wait().await? {
            // The sizes of a block and of a fragment, then blocks: all, free, and free for this user.
            Response::ExtendedReply(d) if d.len() >= 40 => {
                let n = |i: usize| u64::from_be_bytes(d[i * 8..][..8].try_into().expect("8 bytes"));
                Some(n(1).saturating_mul(n(4)))
            }
            _ => None,
        })
    }

    /// [`Session::stat`] of several paths together; None where it fails.
    pub async fn stat_many(&self, paths: &[String]) -> Result<Vec<Option<Attrs>>> {
        if let Some(sh) = self.shell() {
            return sh.stat_many(paths).await;
        }
        let sent: Vec<Pending> = paths.iter().map(|p| self.send(SSH_FXP_STAT, |b| put_string(b, &self.enc(p)))).collect::<Result<_>>()?;
        let mut out = Vec::with_capacity(sent.len());
        for p in sent {
            out.push(expect_attrs(p.wait().await?).ok());
        }
        Ok(out)
    }

    pub async fn lstat(&self, path: &str) -> Result<Attrs> {
        if let Some(sh) = self.shell() {
            return sh.stat(path, false).await.with_context(|| format!("lstat {path}"));
        }
        let p = self.send(SSH_FXP_LSTAT, |b| put_string(b, &self.enc(path)))?;
        expect_attrs(p.wait().await?).with_context(|| format!("lstat {path}"))
    }

    pub async fn fstat(&self, h: &Handle) -> Result<Attrs> {
        let p = self.send(SSH_FXP_FSTAT, |b| put_string(b, &h.0))?;
        expect_attrs(p.wait().await?)
    }

    pub async fn realpath(&self, path: &str) -> Result<String> {
        if let Some(sh) = self.shell() {
            return sh.realpath(path).await;
        }
        let p = self.send(SSH_FXP_REALPATH, |b| put_string(b, &self.enc(path)))?;
        match p.wait().await? {
            Response::Name(mut v) if !v.is_empty() => Ok(self.dec(v.swap_remove(0)).name),
            r => Err(unexpected(r)),
        }
    }

    /// Full directory listing (without `.` and `..`, and without names which
    /// are not plain ones, see [`is_plain_name`]).
    pub async fn read_dir(&self, path: &str) -> Result<Vec<DirEntry>> {
        if let Some(sh) = self.shell() {
            return Ok(sh.read_dir(path).await?.into_iter().map(|e| self.dec(e)).filter(|e| is_plain_name(&e.name)).collect());
        }
        let p = self.send(SSH_FXP_OPENDIR, |b| put_string(b, &self.enc(path)))?;
        let h = expect_handle(p.wait().await?).with_context(|| format!("listing {path}"))?;
        let mut out = Vec::new();
        // Two at a time: most listings end with the second answer.
        let more = || self.send(SSH_FXP_READDIR, |b| put_string(b, &h.0));
        let mut asked = std::collections::VecDeque::from([more()?, more()?]);
        while let Some(p) = asked.pop_front() {
            match p.wait().await? {
                Response::Name(entries) => out.extend(entries.into_iter().map(|e| self.dec(e)).filter(|e| is_plain_name(&e.name))),
                Response::Status { code: StatusCode::Eof, .. } => break,
                r => {
                    let _ = self.close(&h).await;
                    return Err(unexpected(r));
                }
            }
            asked.push_back(more()?);
        }
        // Its answer says nothing about the listing.
        drop(self.send_close(&h)?);
        Ok(out)
    }

    pub async fn mkdir(&self, path: &str) -> Result<()> {
        expect_ok(self.send_mkdir(path, &Attrs::default())?.wait().await?).with_context(|| format!("mkdir {path}"))
    }

    pub async fn rmdir(&self, path: &str) -> Result<()> {
        if let Some(sh) = self.shell() {
            return sh.rmdir(path).await.with_context(|| format!("rmdir {path}"));
        }
        expect_ok(self.send_rmdir(path)?.wait().await?).with_context(|| format!("rmdir {path}"))
    }

    pub(crate) fn send_rmdir(&self, path: &str) -> Result<Pending> {
        self.send(SSH_FXP_RMDIR, |b| put_string(b, &self.enc(path)))
    }

    pub async fn remove(&self, path: &str) -> Result<()> {
        expect_ok(self.send_remove(path)?.wait().await?).with_context(|| format!("remove {path}"))
    }

    /// Rename, replacing the target atomically when the server supports
    /// `posix-rename@openssh.com` (plain SFTP v3 rename refuses to overwrite).
    pub async fn rename(&self, from: &str, to: &str) -> Result<()> {
        if let Some(sh) = self.shell() {
            return sh.rename(from, to).await.with_context(|| format!("rename {from} -> {to}"));
        }
        let p = if self.has_extension("posix-rename@openssh.com") {
            self.send(SSH_FXP_EXTENDED, |b| {
                put_string(b, b"posix-rename@openssh.com");
                put_string(b, &self.enc(from));
                put_string(b, &self.enc(to));
            })?
        } else {
            self.send(SSH_FXP_RENAME, |b| {
                put_string(b, &self.enc(from));
                put_string(b, &self.enc(to));
            })?
        };
        expect_ok(p.wait().await?).with_context(|| format!("rename {from} -> {to}"))
    }

    /// Put a complete file in the place of `to`, which `exists` or not.
    pub(crate) async fn replace(&self, from: &str, to: &str, exists: bool) -> Result<()> {
        if self.shell().is_none() && !self.has_extension("posix-rename@openssh.com") {
            // This server renames only to names that are free.
            let old = format!("{from}-old");
            if !exists {
                self.rename(from, to).await?;
                // From a try that lost its connection between the two renames.
                return self.remove_aside(from).await;
            }
            let _ = self.send_remove(&old)?;
            // Also when the answer is lost.
            ASIDE.lock().unwrap().insert(old.clone());
            self.rename(to, &old).await?;
            if let Err(e) = self.rename(from, to).await {
                self.rename(&old, to).await.with_context(|| format!("the old file is now {old}"))?;
                return Err(e);
            }
            return self.remove_aside(from).await;
        }
        self.rename(from, to).await
    }

    /// Remove the old file that [`Session::replace`] has moved aside for `from`,
    /// in this try or in an earlier one, if there is one.
    pub(crate) async fn remove_aside(&self, from: &str) -> Result<()> {
        let old = format!("{from}-old");
        if !ASIDE.lock().unwrap().contains(&old) {
            return Ok(());
        }
        match self.remove(&old).await {
            Err(e) if !crate::transfer::is_not_found(&e) => return Err(e),
            _ => ASIDE.lock().unwrap().remove(&old),
        };
        Ok(())
    }

    pub async fn readlink(&self, path: &str) -> Result<String> {
        if let Some(sh) = self.shell() {
            return sh.readlink(path).await;
        }
        let p = self.send(SSH_FXP_READLINK, |b| put_string(b, &self.enc(path)))?;
        match p.wait().await? {
            Response::Name(mut v) if !v.is_empty() => Ok(self.dec(v.swap_remove(0)).name),
            r => Err(unexpected(r)),
        }
    }

    /// Make a link at `path` that leads to `target`.
    pub async fn symlink(&self, target: &str, path: &str) -> Result<()> {
        if let Some(sh) = self.shell() {
            return sh.symlink(target, path).await;
        }
        // In the order of OpenSSH, which other servers follow: the draft has it the other way round.
        let p = self.send(SSH_FXP_SYMLINK, |b| {
            put_string(b, &self.enc(target));
            put_string(b, &self.enc(path));
        })?;
        expect_ok(p.wait().await?).with_context(|| format!("link {path}"))
    }

    /// Have the server copy `len` bytes between two open files, both from `at` on.
    /// Only where it has the extension `copy-data`.
    pub(crate) fn send_copy(&self, from: &Handle, to: &Handle, at: u64, len: u64) -> Result<Pending> {
        self.send(SSH_FXP_EXTENDED, |b| {
            put_string(b, b"copy-data");
            put_string(b, &from.0);
            b.put_u64(at);
            b.put_u64(len);
            put_string(b, &to.0);
            b.put_u64(at);
        })
    }

    /// True once the channel has failed or closed; every request would fail.
    pub fn is_closed(&self) -> bool {
        match &self.link {
            Link::Sftp(s) => s.shared.dead.lock().unwrap().is_some(),
            Link::Shell(s) => s.is_closed(),
        }
    }
}

// ---- reply helpers --------------------------------------------------------

pub fn status_error(code: StatusCode, message: String) -> anyhow::Error {
    StatusError { code, message }.into()
}

fn unexpected(r: Response) -> anyhow::Error {
    match r {
        Response::Status { code, message } => status_error(code, message),
        other => anyhow!("unexpected SFTP reply: {other:?}"),
    }
}

pub fn expect_ok(r: Response) -> Result<()> {
    match r {
        Response::Status { code: StatusCode::Ok, .. } => Ok(()),
        r => Err(unexpected(r)),
    }
}

pub fn expect_handle(r: Response) -> Result<Handle> {
    match r {
        Response::Handle(h) => Ok(Handle(h)),
        r => Err(unexpected(r)),
    }
}

pub fn expect_attrs(r: Response) -> Result<Attrs> {
    match r {
        Response::Attrs(a) => Ok(a),
        r => Err(unexpected(r)),
    }
}

/// `Some(data)`, or `None` at end of file. More than the `asked` bytes would
/// go over other parts of the file, and none at all would never end.
pub fn expect_data(r: Response, asked: u64) -> Result<Option<Bytes>> {
    match r {
        Response::Data(d) if d.is_empty() || d.len() as u64 > asked => bail!("the server sent {} bytes instead of {asked}", d.len()),
        Response::Data(d) => Ok(Some(d)),
        Response::Status { code: StatusCode::Eof, .. } => Ok(None),
        r => Err(unexpected(r)),
    }
}

// ---- I/O tasks --------------------------------------------------------------

async fn writer(stdin: Writer, mut rx: mpsc::UnboundedReceiver<Bytes>, shared: Arc<Shared>) {
    let mut w = BufWriter::with_capacity(1 << 20, stdin);
    let res: Result<()> = async {
        while let Some(first) = rx.recv().await {
            w.write_all(&first).await?;
            // Batch everything already queued into as few writes as possible.
            while let Ok(more) = rx.try_recv() {
                w.write_all(&more).await?;
            }
            w.flush().await?;
        }
        Ok(())
    }
    .await;
    if let Err(e) = res {
        fail_all(&shared, e.context("writing to ssh"));
    }
}

async fn reader(stdout: Reader, shared: Arc<Shared>) {
    let mut r = BufReader::with_capacity(1 << 20, stdout);
    let res: Result<()> = async {
        loop {
            let len = match r.read_u32().await {
                Ok(n) => n as usize,
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => bail!("connection closed"),
                Err(e) => return Err(e.into()),
            };
            if !(5..=(64 << 20)).contains(&len) {
                bail!("bad SFTP packet length {len}");
            }
            let mut buf = BytesMut::zeroed(len);
            r.read_exact(&mut buf).await?;
            let mut body = buf.freeze();
            let typ = body[0];
            let id = u32::from_be_bytes(body[1..5].try_into().unwrap());
            let _ = body.split_to(5);
            let reply = Response::decode(typ, body).map_err(Arc::new);
            if let Ok(Response::Status { code, message }) = &reply
                && !matches!(code, StatusCode::Ok | StatusCode::Eof)
            {
                log(Level::Debug, &shared.server, || format!("#{id}: {code:?} {message}"));
            }
            if let Some(tx) = shared.pending.lock().unwrap().remove(&id) {
                let _ = tx.send(reply);
            }
        }
    }
    .await;
    if let Err(e) = res {
        let detail = shared.stderr.so_far();
        let e = if detail.is_empty() { e } else { e.context(detail) };
        fail_all(&shared, e);
    }
}

/// For the log: requests with a name. Those for the data of a file are many.
fn request_text(typ: u8, id: u32, body: &[u8]) -> String {
    let name = match typ {
        SSH_FXP_OPEN => "open",
        SSH_FXP_OPENDIR => "list",
        SSH_FXP_REMOVE => "remove",
        SSH_FXP_MKDIR => "make folder",
        SSH_FXP_RMDIR => "remove folder",
        SSH_FXP_STAT => "stat",
        SSH_FXP_LSTAT => "lstat",
        SSH_FXP_SETSTAT => "set attributes",
        SSH_FXP_RENAME => "rename",
        SSH_FXP_REALPATH => "resolve",
        SSH_FXP_READLINK => "read link",
        SSH_FXP_SYMLINK => "make link",
        SSH_FXP_EXTENDED => "extension",
        _ => return String::new(),
    };
    let first = get_string(&mut Bytes::copy_from_slice(body)).unwrap_or_default();
    format!("#{id}: {name} {}", String::from_utf8_lossy(&first))
}

fn fail_all(shared: &Shared, e: anyhow::Error) {
    log(Level::Detail, &shared.server, || format!("The SFTP channel ended: {e:#}"));
    let e = Arc::new(e);
    *shared.dead.lock().unwrap() = Some(e.clone());
    for (_, tx) in shared.pending.lock().unwrap().drain() {
        let _ = tx.send(Err(e.clone()));
    }
}

#[cfg(test)]
mod tests {
    use super::is_plain_name;

    #[test]
    fn names_outside_the_folder() {
        for bad in ["", ".", "..", "/etc/passwd", "../x", "a/../../x", "a/b", "a\0b"] {
            assert!(!is_plain_name(bad), "{bad:?}");
        }
        for good in ["a", "...", "..a", ".bashrc", "a\\b", "two words", "new\nline"] {
            assert!(is_plain_name(good), "{good:?}");
        }
    }
}
