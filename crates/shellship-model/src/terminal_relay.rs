//! A terminal on a server over the built-in SSH engine.
//!
//! The terminal program runs `shellship --server-terminal <socket> <server>
//! <command>`. That process ([`client_main`]) connects to the running app,
//! which opens the command on a terminal of the server, over the connection
//! it already has, and passes the bytes both ways.
//!
//! Messages are a type byte, a big-endian length and that many bytes.

use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Once};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot};

use crate::conn::Conn;
use crate::vfs::Server;

pub const FLAG: &str = "--server-terminal";

/// Both ways.
const DATA: u8 = 0;
/// To the app: columns and rows, u16 each.
const SIZE: u8 = 1;
/// To the client: it ended, with a message to show or none.
const END: u8 = 2;

const MAX: usize = 1 << 20;

fn message(kind: u8, data: &[u8]) -> Vec<u8> {
    let mut m = Vec::with_capacity(5 + data.len());
    m.push(kind);
    m.extend((data.len() as u32).to_be_bytes());
    m.extend(data);
    m
}

fn size_bytes((columns, rows): (u16, u16)) -> [u8; 4] {
    let (c, r) = (columns.to_be_bytes(), rows.to_be_bytes());
    [c[0], c[1], r[0], r[1]]
}

fn parse_size(b: &[u8]) -> Option<(u32, u32)> {
    let b: [u8; 4] = b.try_into().ok()?;
    Some((u16::from_be_bytes([b[0], b[1]]).into(), u16::from_be_bytes([b[2], b[3]]).into()))
}

// ---- the terminal's side ------------------------------------------------------------

/// The terminal's settings, put back at the end.
struct Raw(libc::termios);

impl Raw {
    fn new() -> std::io::Result<Raw> {
        let mut old: libc::termios = unsafe { std::mem::zeroed() };
        if unsafe { libc::tcgetattr(0, &mut old) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        let mut raw = old;
        unsafe {
            libc::cfmakeraw(&mut raw);
            libc::tcsetattr(0, libc::TCSAFLUSH, &raw);
        }
        Ok(Raw(old))
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        unsafe { libc::tcsetattr(0, libc::TCSAFLUSH, &self.0) };
    }
}

fn terminal_size() -> (u16, u16) {
    let mut w: libc::winsize = unsafe { std::mem::zeroed() };
    if unsafe { libc::ioctl(std::io::stdout().as_raw_fd(), libc::TIOCGWINSZ, &mut w) } == 0 && w.ws_col > 0 {
        (w.ws_col, w.ws_row)
    } else {
        (80, 24)
    }
}

/// `shellship --server-terminal …`: the exit code; None for a normal start.
pub fn client_main() -> Option<i32> {
    let mut args = std::env::args().skip(1);
    if args.next()? != FLAG {
        return None;
    }
    let (Some(socket), Some(server), Some(command)) = (args.next(), args.next(), args.next()) else { return Some(2) };
    Some(match client(&socket, &server, &command) {
        Ok(None) => 0,
        Ok(Some(message)) => {
            // The window would close at once and take the message with it.
            eprintln!("{message}\r\nPress Enter to close.");
            let _ = std::io::stdin().read_line(&mut String::new());
            1
        }
        Err(e) => {
            eprintln!("ShellShip does not answer: {e}\r\nPress Enter to close.");
            let _ = std::io::stdin().read_line(&mut String::new());
            1
        }
    })
}

fn client(socket: &str, server: &str, command: &str) -> std::io::Result<Option<String>> {
    // Blocked before any thread starts, so that only sigwait below sees it.
    let mut resized: libc::sigset_t = unsafe { std::mem::zeroed() };
    unsafe {
        libc::sigemptyset(&mut resized);
        libc::sigaddset(&mut resized, libc::SIGWINCH);
        libc::pthread_sigmask(libc::SIG_BLOCK, &resized, std::ptr::null_mut());
    }
    let mut from = UnixStream::connect(socket)?;
    let to = Arc::new(Mutex::new(from.try_clone()?));
    let send = |to: &Mutex<UnixStream>, m: &[u8]| to.lock().unwrap().write_all(m);
    for part in [server, command, &std::env::var("TERM").unwrap_or_else(|_| "xterm-256color".into())] {
        send(&to, &message(DATA, part.as_bytes()))?;
    }
    send(&to, &message(SIZE, &size_bytes(terminal_size())))?;
    let raw = Raw::new()?;
    let keys = to.clone();
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        while let Ok(n) = std::io::stdin().read(&mut buf) {
            if n == 0 || send(&keys, &message(DATA, &buf[..n])).is_err() {
                break;
            }
        }
    });
    std::thread::spawn(move || {
        let mut signal = 0;
        while unsafe { libc::sigwait(&resized, &mut signal) } == 0 {
            if send(&to, &message(SIZE, &size_bytes(terminal_size()))).is_err() {
                break;
            }
        }
    });
    let mut out = std::io::stdout().lock();
    let mut head = [0u8; 5];
    let result = loop {
        if from.read_exact(&mut head).is_err() {
            break Some("ShellShip was closed.".to_string());
        }
        let len = u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize;
        let mut data = vec![0; len.min(MAX)];
        from.read_exact(&mut data)?;
        if head[0] == END {
            break (!data.is_empty()).then(|| String::from_utf8_lossy(&data).into_owned());
        }
        out.write_all(&data)?;
        out.flush()?;
    };
    drop(raw);
    Ok(result)
}

// ---- the app's side -----------------------------------------------------------------

type Asked = (Server, oneshot::Sender<Result<Arc<Conn>, String>>);

fn socket_path() -> PathBuf {
    crate::askpass::socket_dir().join(format!("terminal-{}.sock", std::process::id()))
}

pub fn remove_socket() {
    let _ = std::fs::remove_file(socket_path());
}

/// The command for a terminal program that shows `command` on `server`.
pub fn command(server: &Server, command: &str) -> Vec<String> {
    listen();
    let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_else(|_| "shellship".into());
    vec![exe, FLAG.into(), socket_path().display().to_string(), server.label(), command.into()]
}

/// Accept terminals from now on.
fn listen() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let path = socket_path();
        let _ = std::fs::remove_file(&path);
        let listener = match std::os::unix::net::UnixListener::bind(&path) {
            Ok(l) => l,
            Err(e) => return eprintln!("shellship: terminal socket {}: {e}", path.display()),
        };
        let (tx, mut asked) = mpsc::unbounded_channel::<Asked>();
        crate::rt::spawn(async move {
            let Ok(listener) = listener.set_nonblocking(true).and_then(|_| tokio::net::UnixListener::from_std(listener)) else { return };
            while let Ok((stream, _)) = listener.accept().await {
                let tx = tx.clone();
                tokio::spawn(async move {
                    let (from, mut to) = stream.into_split();
                    let end = match serve(from, &mut to, tx).await {
                        Ok(()) => String::new(),
                        Err(e) => format!("{e:#}"),
                    };
                    let _ = to.write_all(&message(END, end.as_bytes())).await;
                });
            }
        });
        // Connections belong to the UI thread.
        crate::exec::spawn_local(async move {
            while let Some((server, reply)) = asked.recv().await {
                crate::exec::spawn_local(async move {
                    let _ = reply.send(crate::conn::get(&server).await);
                });
            }
        });
    });
}

async fn next(from: &mut (impl AsyncReadExt + Unpin)) -> anyhow::Result<(u8, Vec<u8>)> {
    let kind = from.read_u8().await?;
    let len = from.read_u32().await? as usize;
    anyhow::ensure!(len <= MAX, "message too long");
    let mut data = vec![0; len];
    from.read_exact(&mut data).await?;
    Ok((kind, data))
}

async fn serve(mut from: tokio::net::unix::OwnedReadHalf, to: &mut tokio::net::unix::OwnedWriteHalf, connections: mpsc::UnboundedSender<Asked>) -> anyhow::Result<()> {
    use anyhow::{Context, anyhow, bail};
    let mut text = Vec::new();
    for _ in 0..3 {
        text.push(String::from_utf8_lossy(&next(&mut from).await?.1).into_owned());
    }
    let size = parse_size(&next(&mut from).await?.1).unwrap_or((80, 24));
    let [server, command, term] = &text[..] else { bail!("incomplete request") };
    let server = Server::parse(server).context("unknown server")?;
    let (reply, answer) = oneshot::channel();
    connections.send((server, reply))?;
    let conn = answer.await?.map_err(|e| anyhow!("{e}"))?;
    let native = conn.master.native().context("this connection uses OpenSSH")?;
    let (mut channel, window) = native.open_terminal(0, command.as_bytes(), term, size).await?;
    let mut keys = channel.stdin.take().context("no input")?;
    let mut screen = channel.stdout.take().context("no output")?;
    let input = async {
        while let Ok((kind, data)) = next(&mut from).await {
            match kind {
                DATA => {
                    if keys.write_all(&data).await.is_err() {
                        // The command has ended; the screen says when.
                        std::future::pending::<()>().await;
                    }
                }
                SIZE => {
                    if let Some((c, r)) = parse_size(&data) {
                        window.set(c, r).await;
                    }
                }
                _ => {}
            }
        }
    };
    let output = async {
        let mut buf = vec![0u8; 32 * 1024];
        loop {
            match screen.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if to.write_all(&message(DATA, &buf[..n])).await.is_err() {
                        break;
                    }
                }
            }
        }
    };
    tokio::select! {
        // The terminal was closed: dropping the channel ends the command.
        _ = input => return Ok(()),
        _ = output => {}
    }
    if channel.wait().await? == 255 && !conn.master.is_connected().await {
        bail!("The connection was lost.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages() {
        assert_eq!(message(DATA, b"ab"), [0, 0, 0, 0, 2, b'a', b'b']);
        assert_eq!(parse_size(&size_bytes((300, 50))), Some((300, 50)));
        assert_eq!(parse_size(b"abc"), None);
    }
}
