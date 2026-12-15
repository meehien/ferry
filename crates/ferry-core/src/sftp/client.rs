//! SFTP v3 session over one OpenSSH `-s sftp` channel.
//!
//! Requests are encoded and queued without waiting (`send_*` returns a
//! [`Pending`]), so callers keep many requests in flight; a writer task
//! batches them onto the pipe and a reader task routes replies by id.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, anyhow, bail};
use bytes::{BufMut, Bytes, BytesMut};
use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader, BufWriter};
use tokio::process::{Child, ChildStdin, ChildStdout};
use tokio::sync::{mpsc, oneshot};

use super::proto::*;
use crate::ssh::Master;

type Reply = Result<Response, Arc<anyhow::Error>>;

struct Shared {
    pending: Mutex<HashMap<u32, oneshot::Sender<Reply>>>,
    /// Set when the channel died; later requests fail with this.
    dead: Mutex<Option<Arc<anyhow::Error>>>,
    stderr: Arc<Mutex<String>>,
}

/// Where distributions install OpenSSH's sftp-server (and BusyBox/Dropbear setups).
const SFTP_SERVER_SEARCH: &str = "for p in /usr/lib/openssh/sftp-server /usr/lib/ssh/sftp-server /usr/libexec/openssh/sftp-server \
/usr/libexec/sftp-server /usr/libexec/ssh/sftp-server /usr/lib/sftp-server /usr/local/libexec/sftp-server \
/usr/local/lib/sftp-server /usr/sbin/sftp-server /opt/libexec/sftp-server; do [ -x \"$p\" ] && exec \"$p\"; done; \
command -v sftp-server >/dev/null && exec sftp-server; echo 'no sftp-server' >&2; exit 127";

/// One SFTP session. Cheap to clone; all clones share the channel.
#[derive(Clone)]
pub struct Session {
    out: mpsc::UnboundedSender<Bytes>,
    shared: Arc<Shared>,
    next_id: Arc<AtomicU32>,
    _child: Arc<tokio::sync::Mutex<Child>>,
    extensions: Arc<Vec<String>>,
    limits: Limits,
    codec: Option<crate::codec::NameCodec>,
}

/// A request that has been sent; await its reply with [`Pending::wait`].
pub struct Pending(oneshot::Receiver<Reply>);

impl Pending {
    pub async fn wait(self) -> Result<Response> {
        match self.0.await {
            Ok(Ok(r)) => Ok(r),
            Ok(Err(e)) => Err(anyhow!("{e:#}")),
            Err(_) => bail!("SFTP channel closed"),
        }
    }
}

/// An open remote file or directory.
#[derive(Clone, Debug)]
pub struct Handle(pub Bytes);

impl Session {
    /// Open an SFTP channel on `master` and negotiate the protocol.
    pub async fn open(master: &Master) -> Result<Self> {
        match Self::open_on(master, master.spawn_sftp()?).await {
            // Some servers switch the sftp subsystem off but still have the
            // sftp-server program: run it over an ordinary command channel.
            // The login worked (the shared connection is up) but SFTP did not.
            Err(e) if format!("{e:#}").contains("subsystem request failed") || master.is_connected().await => {
                Self::open_on(master, master.spawn_exec(SFTP_SERVER_SEARCH)?)
                    .await
                    .map_err(|e2| e2.context("the server has no SFTP subsystem, and no sftp-server program was found"))
            }
            r => r,
        }
    }

    /// Speak SFTP over an already started ssh channel.
    async fn open_on(master: &Master, mut child: Child) -> Result<Self> {
        let mut stdin = child.stdin.take().context("ssh stdin")?;
        let mut stdout = child.stdout.take().context("ssh stdout")?;
        let stderr_text = Arc::new(Mutex::new(String::new()));
        // Collect ssh's stderr as it arrives (a backgrounded ControlMaster may
        // keep the pipe open, so don't wait for end-of-file to see the text).
        let stderr_task = child.stderr.take().map(|mut err| {
            let sink = stderr_text.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                while let Ok(n) = err.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                    sink.lock().unwrap().push_str(&String::from_utf8_lossy(&buf[..n]));
                }
            })
        });

        // INIT / VERSION before anything else (VERSION has no request id).
        let mut init = BytesMut::with_capacity(9);
        init.put_u32(5);
        init.put_u8(SSH_FXP_INIT);
        init.put_u32(3);
        let handshake = async {
            stdin.write_all(&init).await?;
            stdin.flush().await?;
            let len = stdout.read_u32().await? as usize;
            let mut body = vec![0; len];
            stdout.read_exact(&mut body).await?;
            anyhow::Ok(Bytes::from(body))
        };
        let mut version = match handshake.await {
            Ok(v) => v,
            Err(e) => {
                let _ = child.wait().await;
                // ssh has exited: give the collector a moment to drain the pipe.
                if let Some(t) = stderr_task {
                    let _ = tokio::time::timeout(std::time::Duration::from_secs(2), t).await;
                }
                let msg = stderr_text.lock().unwrap().trim().to_owned();
                if msg.is_empty() {
                    return Err(e.context("SFTP handshake failed"));
                }
                // ssh's own messages usually start with "ssh:" already.
                if msg.starts_with("ssh:") {
                    bail!("{msg}");
                }
                bail!("ssh: {msg}");
            }
        };
        if version.first() != Some(&SSH_FXP_VERSION) {
            bail!("server did not answer the SFTP handshake");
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

        let shared = Arc::new(Shared { pending: Mutex::new(HashMap::new()), dead: Mutex::new(None), stderr: stderr_text });
        let (tx, rx) = mpsc::unbounded_channel();
        tokio::spawn(writer(stdin, rx, shared.clone()));
        tokio::spawn(reader(stdout, shared.clone()));

        let mut session = Session {
            out: tx,
            shared,
            next_id: Arc::new(AtomicU32::new(1)),
            _child: Arc::new(tokio::sync::Mutex::new(child)),
            extensions: Arc::new(extensions),
            limits: Limits::default(),
            codec: master.target().codec.clone(),
        };
        if session.has_extension("limits@openssh.com") {
            let p = session.send(SSH_FXP_EXTENDED, |b| put_string(b, b"limits@openssh.com"))?;
            if let Response::ExtendedReply(data) = p.wait().await? {
                session.limits = Limits::decode(data)?;
            }
        }
        Ok(session)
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
        self.extensions.iter().any(|e| e == name)
    }

    pub fn limits(&self) -> Limits {
        self.limits
    }

    /// Largest read/write payload the server accepts (OpenSSH: 256 KiB).
    pub fn max_read(&self) -> u32 {
        match self.limits.max_read {
            0 => 32 * 1024, // the safe size every server must accept
            n => n.min(4 * 1024 * 1024) as u32,
        }
    }

    pub fn max_write(&self) -> u32 {
        match self.limits.max_write {
            0 => 32 * 1024,
            n => n.min(4 * 1024 * 1024) as u32,
        }
    }

    /// Encode and queue a request; returns immediately.
    pub fn send(&self, typ: u8, body: impl FnOnce(&mut BytesMut)) -> Result<Pending> {
        if let Some(e) = self.shared.dead.lock().unwrap().as_ref() {
            bail!("SFTP channel closed: {e:#}");
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let mut b = BytesMut::with_capacity(64);
        b.put_u32(0); // length, filled below
        b.put_u8(typ);
        b.put_u32(id);
        body(&mut b);
        let len = (b.len() - 4) as u32;
        b[..4].copy_from_slice(&len.to_be_bytes());
        let (tx, rx) = oneshot::channel();
        self.shared.pending.lock().unwrap().insert(id, tx);
        if self.out.send(b.freeze()).is_err() {
            self.shared.pending.lock().unwrap().remove(&id);
            bail!("SFTP channel closed");
        }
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

    pub fn send_write(&self, h: &Handle, offset: u64, data: &[u8]) -> Result<Pending> {
        self.send(SSH_FXP_WRITE, |b| {
            b.reserve(h.0.len() + data.len() + 16);
            put_string(b, &h.0);
            b.put_u64(offset);
            put_string(b, data);
        })
    }

    pub fn send_close(&self, h: &Handle) -> Result<Pending> {
        self.send(SSH_FXP_CLOSE, |b| put_string(b, &h.0))
    }

    pub fn send_remove(&self, path: &str) -> Result<Pending> {
        self.send(SSH_FXP_REMOVE, |b| put_string(b, &self.enc(path)))
    }

    pub fn send_mkdir(&self, path: &str, attrs: &Attrs) -> Result<Pending> {
        self.send(SSH_FXP_MKDIR, |b| {
            put_string(b, &self.enc(path));
            attrs.encode(b);
        })
    }

    pub fn send_setstat(&self, path: &str, attrs: &Attrs) -> Result<Pending> {
        self.send(SSH_FXP_SETSTAT, |b| {
            put_string(b, &self.enc(path));
            attrs.encode(b);
        })
    }

    // ---- convenience calls (send and wait) -----------------------------------

    pub async fn open_file(&self, path: &str, flags: u32, attrs: &Attrs) -> Result<Handle> {
        expect_handle(self.send_open(path, flags, attrs)?.wait().await?).with_context(|| format!("opening {path}"))
    }

    pub async fn close(&self, h: &Handle) -> Result<()> {
        expect_ok(self.send_close(h)?.wait().await?)
    }

    pub async fn stat(&self, path: &str) -> Result<Attrs> {
        let p = self.send(SSH_FXP_STAT, |b| put_string(b, &self.enc(path)))?;
        expect_attrs(p.wait().await?).with_context(|| format!("stat {path}"))
    }

    pub async fn lstat(&self, path: &str) -> Result<Attrs> {
        let p = self.send(SSH_FXP_LSTAT, |b| put_string(b, &self.enc(path)))?;
        expect_attrs(p.wait().await?).with_context(|| format!("lstat {path}"))
    }

    pub async fn fstat(&self, h: &Handle) -> Result<Attrs> {
        let p = self.send(SSH_FXP_FSTAT, |b| put_string(b, &h.0))?;
        expect_attrs(p.wait().await?)
    }

    pub async fn realpath(&self, path: &str) -> Result<String> {
        let p = self.send(SSH_FXP_REALPATH, |b| put_string(b, &self.enc(path)))?;
        match p.wait().await? {
            Response::Name(mut v) if !v.is_empty() => Ok(self.dec(v.swap_remove(0)).name),
            r => Err(unexpected(r)),
        }
    }

    /// Full directory listing (without `.` and `..`).
    pub async fn read_dir(&self, path: &str) -> Result<Vec<DirEntry>> {
        let p = self.send(SSH_FXP_OPENDIR, |b| put_string(b, &self.enc(path)))?;
        let h = expect_handle(p.wait().await?).with_context(|| format!("listing {path}"))?;
        let mut out = Vec::new();
        loop {
            let p = self.send(SSH_FXP_READDIR, |b| put_string(b, &h.0))?;
            match p.wait().await? {
                Response::Name(entries) => out.extend(entries.into_iter().map(|e| self.dec(e)).filter(|e| e.name != "." && e.name != "..")),
                Response::Status { code: StatusCode::Eof, .. } => break,
                r => {
                    let _ = self.close(&h).await;
                    return Err(unexpected(r));
                }
            }
        }
        self.close(&h).await?;
        Ok(out)
    }

    pub async fn mkdir(&self, path: &str) -> Result<()> {
        expect_ok(self.send_mkdir(path, &Attrs::default())?.wait().await?).with_context(|| format!("mkdir {path}"))
    }

    pub async fn rmdir(&self, path: &str) -> Result<()> {
        let p = self.send(SSH_FXP_RMDIR, |b| put_string(b, &self.enc(path)))?;
        expect_ok(p.wait().await?).with_context(|| format!("rmdir {path}"))
    }

    pub async fn remove(&self, path: &str) -> Result<()> {
        let p = self.send(SSH_FXP_REMOVE, |b| put_string(b, &self.enc(path)))?;
        expect_ok(p.wait().await?).with_context(|| format!("remove {path}"))
    }

    /// Rename, replacing the target atomically when the server supports
    /// `posix-rename@openssh.com` (plain SFTP v3 rename refuses to overwrite).
    pub async fn rename(&self, from: &str, to: &str) -> Result<()> {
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

    pub async fn readlink(&self, path: &str) -> Result<String> {
        let p = self.send(SSH_FXP_READLINK, |b| put_string(b, &self.enc(path)))?;
        match p.wait().await? {
            Response::Name(mut v) if !v.is_empty() => Ok(self.dec(v.swap_remove(0)).name),
            r => Err(unexpected(r)),
        }
    }

    /// True once the channel has failed or closed; every request would fail.
    pub fn is_closed(&self) -> bool {
        self.shared.dead.lock().unwrap().is_some()
    }

    /// Text the ssh process wrote to stderr (connection errors, banners).
    pub fn stderr(&self) -> String {
        self.shared.stderr.lock().unwrap().clone()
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

/// `Some(data)`, or `None` at end of file.
pub fn expect_data(r: Response) -> Result<Option<Bytes>> {
    match r {
        Response::Data(d) => Ok(Some(d)),
        Response::Status { code: StatusCode::Eof, .. } => Ok(None),
        r => Err(unexpected(r)),
    }
}

// ---- I/O tasks --------------------------------------------------------------

async fn writer(stdin: ChildStdin, mut rx: mpsc::UnboundedReceiver<Bytes>, shared: Arc<Shared>) {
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

async fn reader(stdout: ChildStdout, shared: Arc<Shared>) {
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
            if let Some(tx) = shared.pending.lock().unwrap().remove(&id) {
                let _ = tx.send(reply);
            }
        }
    }
    .await;
    if let Err(e) = res {
        let detail = shared.stderr.lock().unwrap().trim().to_owned();
        let e = if detail.is_empty() { e } else { e.context(detail) };
        fail_all(&shared, e);
    }
}

fn fail_all(shared: &Shared, e: anyhow::Error) {
    let e = Arc::new(e);
    *shared.dead.lock().unwrap() = Some(e.clone());
    for (_, tx) in shared.pending.lock().unwrap().drain() {
        let _ = tx.send(Err(e.clone()));
    }
}
