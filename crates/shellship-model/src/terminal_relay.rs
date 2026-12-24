//! What the user's terminal program shows for ShellShip: a server's terminal over
//! the built-in SSH engine, or a command on this computer.
//!
//! The terminal program runs `shellship --server-terminal <socket> <number>`. That
//! process ([`client_main`]) connects to the running app, which knows what the
//! number stands for. The command of a server gets a terminal there, over the
//! connection that ShellShip already has, and the bytes pass both ways. A command
//! on this computer is told to the process, which runs it. So the terminal
//! program has nothing to quote, and a second tab with the same command works.
//!
//! Messages are a type byte, a big-endian length and that many bytes.

use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Once};

use shellship_core::os::{self, RawTerminal, TerminalEvent};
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
/// To the client: run this, a folder, a title for the terminal and a command with its arguments, with 0 between them.
const RUN: u8 = 3;

const MAX: usize = 1 << 20;

fn message(kind: u8, data: &[u8]) -> Vec<u8> {
    let mut m = Vec::with_capacity(5 + data.len());
    m.push(kind);
    m.extend((data.len() as u32).to_be_bytes());
    m.extend(data);
    m
}

/// What gives the terminal this title. Without one, Windows Terminal shows the path of the program.
fn title(name: &str) -> Vec<u8> {
    format!("\x1b]0;{}\x07", name.replace(char::is_control, "")).into_bytes()
}

fn size_bytes((columns, rows): (u16, u16)) -> [u8; 4] {
    let (c, r) = (columns.to_be_bytes(), rows.to_be_bytes());
    [c[0], c[1], r[0], r[1]]
}

fn parse_size(b: &[u8]) -> Option<(u32, u32)> {
    let b: [u8; 4] = b.try_into().ok()?;
    Some((u16::from_be_bytes([b[0], b[1]]).into(), u16::from_be_bytes([b[2], b[3]]).into()))
}

async fn next(from: &mut (impl AsyncReadExt + Unpin)) -> std::io::Result<(u8, Vec<u8>)> {
    let kind = from.read_u8().await?;
    let len = from.read_u32().await? as usize;
    if len > MAX {
        return Err(std::io::Error::other("message too long"));
    }
    let mut data = vec![0; len];
    from.read_exact(&mut data).await?;
    Ok((kind, data))
}

// ---- the terminal's side ------------------------------------------------------------

/// How the client's work ended.
enum Ended {
    Code(i32),
    /// With this to say.
    Message(String),
}

/// `shellship --server-terminal …`: the exit code; None for a normal start.
pub fn client_main() -> Option<i32> {
    let mut args = std::env::args().skip(1);
    if args.next()? != FLAG {
        return None;
    }
    let (Some(socket), Some(number)) = (args.next(), args.next()) else { return Some(2) };
    let message = match crate::rt::alone(client(&socket, &number)) {
        Ok(Ended::Code(c)) => return Some(c),
        Ok(Ended::Message(m)) => m,
        Err(e) => format!("ShellShip does not answer: {e}"),
    };
    // The window would close at once and take the message with it.
    eprintln!("{message}");
    wait_for_enter();
    Some(1)
}

fn wait_for_enter() {
    eprintln!("Press Enter to close.");
    let _ = std::io::stdin().read_line(&mut String::new());
}

async fn client(socket: &str, number: &str) -> std::io::Result<Ended> {
    let (mut from, mut to) = tokio::io::split(os::connect(socket.as_ref()).await?);
    let term = std::env::var("TERM").unwrap_or_else(|_| "xterm-256color".into());
    to.write_all(&[message(DATA, number.as_bytes()), message(DATA, term.as_bytes()), message(SIZE, &size_bytes(RawTerminal::size()))].concat()).await?;
    let mut first = next(&mut from).await?;
    if first.0 == RUN {
        return run(&first.1);
    }
    let raw = RawTerminal::new()?;
    let (keys, mut pressed) = mpsc::unbounded_channel();
    raw.listen(move |e| {
        keys.send(match e {
            TerminalEvent::Keys(k) => message(DATA, k),
            TerminalEvent::Resized => message(SIZE, &size_bytes(RawTerminal::size())),
        })
        .is_ok()
    });
    tokio::spawn(async move {
        while let Some(m) = pressed.recv().await {
            if to.write_all(&m).await.is_err() {
                break;
            }
        }
        // The app knows by the end of the connection that the terminal is gone.
    });
    // A screen that is stopped must not keep the keys back.
    let (shown, mut data) = mpsc::channel::<Vec<u8>>(16);
    let show = std::thread::spawn(move || {
        let Ok(mut screen) = RawTerminal::output() else { return };
        while let Some(d) = data.blocking_recv() {
            if screen.write_all(&d).and_then(|()| screen.flush()).is_err() {
                break;
            }
        }
    });
    let ended = loop {
        let (kind, data) = first;
        if kind == END {
            break if data.is_empty() { Ended::Code(0) } else { Ended::Message(String::from_utf8_lossy(&data).into_owned()) };
        }
        if shown.send(data).await.is_err() {
            break Ended::Code(1);
        }
        first = match next(&mut from).await {
            Ok(m) => m,
            Err(_) => break Ended::Message("ShellShip was closed.".into()),
        };
    };
    drop(shown);
    let _ = show.join();
    drop(raw);
    Ok(ended)
}

/// Run a command in this terminal.
fn run(what: &[u8]) -> std::io::Result<Ended> {
    let text = String::from_utf8_lossy(what);
    let mut parts = text.split('\0');
    let (Some(dir), Some(name), Some(program)) = (parts.next(), parts.next(), parts.next()) else { return Ok(Ended::Code(2)) };
    if !name.is_empty()
        && let Ok(raw) = RawTerminal::new()
    {
        RawTerminal::output()?.write_all(&title(name))?;
        drop(raw);
    }
    match std::process::Command::new(program).args(parts).current_dir(dir).status() {
        Ok(s) => {
            let code = s.code().unwrap_or(1);
            // This is how ssh says that it has no connection.
            if code == 255 {
                wait_for_enter();
            }
            Ok(Ended::Code(code))
        }
        Err(e) => Ok(Ended::Message(format!("Can't start {program}: {e}"))),
    }
}

// ---- the app's side -----------------------------------------------------------------

/// What a terminal can show.
#[derive(Clone, PartialEq)]
pub enum What {
    /// The output of a command on a server, or the user's shell there, with a title for the terminal.
    Server(Server, String, Option<String>),
    /// A command with its arguments in a folder of this computer, and a title for the terminal ("": none).
    Here(PathBuf, String, Vec<String>),
}

type Asked = (Server, oneshot::Sender<Result<Arc<Conn>, String>>);

/// By numbers that nobody can guess. They stay: the user can open the same tab again.
static KNOWN: Mutex<Vec<(String, What)>> = Mutex::new(Vec::new());

fn socket_path() -> PathBuf {
    os::socket(&crate::askpass::socket_dir(), &format!("terminal-{}.sock", std::process::id()))
}

pub fn remove_socket() {
    os::remove_socket(&socket_path());
}

/// The command for a terminal program that shows this.
pub fn command(what: What) -> Vec<String> {
    listen();
    let mut known = KNOWN.lock().unwrap();
    let number = match known.iter().find(|k| k.1 == what) {
        Some(k) => k.0.clone(),
        None => {
            let n = format!("{:016x}{:016x}", shellship_core::random(), shellship_core::random());
            known.push((n.clone(), what));
            n
        }
    };
    vec![crate::util::console_program(), FLAG.into(), socket_path().display().to_string(), number]
}

/// Accept terminals from now on.
fn listen() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let path = socket_path();
        let made = {
            let path = path.clone();
            crate::rt::block_on(async move { os::listen(&path) })
        };
        let mut listener = match made {
            Ok(l) => l,
            Err(e) => return eprintln!("shellship: terminal socket {}: {e}", path.display()),
        };
        let (tx, mut asked) = mpsc::unbounded_channel::<Asked>();
        crate::rt::spawn(async move {
            while let Ok(stream) = os::accept(&mut listener).await {
                let tx = tx.clone();
                tokio::spawn(async move {
                    let (from, mut to) = tokio::io::split(stream);
                    let end = match serve(from, &mut to, tx).await {
                        Ok(()) => String::new(),
                        Err(e) => format!("{e:#}"),
                    };
                    let _ = to.write_all(&message(END, end.as_bytes())).await;
                    let _ = to.shutdown().await;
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

async fn serve(mut from: impl AsyncReadExt + Unpin, to: &mut (impl AsyncWriteExt + Unpin), connections: mpsc::UnboundedSender<Asked>) -> anyhow::Result<()> {
    use anyhow::{Context, anyhow, bail};
    let number = String::from_utf8_lossy(&next(&mut from).await?.1).into_owned();
    let term = String::from_utf8_lossy(&next(&mut from).await?.1).into_owned();
    let size = parse_size(&next(&mut from).await?.1).unwrap_or((80, 24));
    let what = KNOWN.lock().unwrap().iter().find(|k| k.0 == number).map(|k| k.1.clone());
    let (server, name, command) = match what.context("ShellShip does not know this terminal")? {
        What::Server(s, title, c) => (s, title, c),
        What::Here(dir, title, command) => {
            let parts: Vec<String> = [dir.display().to_string(), title].into_iter().chain(command).collect();
            to.write_all(&message(RUN, parts.join("\0").as_bytes())).await?;
            return Ok(());
        }
    };
    // From now on the terminal passes on every key.
    to.write_all(&message(DATA, &title(&name))).await?;
    let (reply, answer) = oneshot::channel();
    connections.send((server, reply))?;
    let conn = answer.await?.map_err(|e| anyhow!("{e}"))?;
    let native = conn.master.native().context("this connection uses OpenSSH")?;
    let (mut channel, window) = native.open_terminal(0, command.as_ref().map(String::as_bytes), &term, size).await?;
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
        assert_eq!(title("My\x1b]0;box\x07"), b"\x1b]0;My]0;box\x07");
    }

    /// Only a number that ShellShip gave out runs anything.
    #[test]
    fn numbers() {
        let here = What::Here("/a b".into(), "My box".into(), vec!["ssh".into(), "x;y".into()]);
        KNOWN.lock().unwrap().push(("7".into(), here));
        let ask = |number: &'static str| {
            crate::rt::block_on(async move {
                let (mine, theirs) = tokio::io::duplex(4096);
                let (from, mut to) = tokio::io::split(theirs);
                let (mut answers, mut asks) = tokio::io::split(mine);
                asks.write_all(&[message(DATA, number.as_bytes()), message(DATA, b"xterm"), message(SIZE, &[0; 4])].concat()).await.unwrap();
                let r = serve(from, &mut to, mpsc::unbounded_channel().0).await.map_err(|e| e.to_string());
                drop(to);
                (r, if number == "7" { next(&mut answers).await.ok() } else { None })
            })
        };
        assert_eq!(ask("7"), (Ok(()), Some((RUN, b"/a b\0My box\0ssh\0x;y".to_vec()))));
        assert!(ask("8").0.is_err());
    }
}
