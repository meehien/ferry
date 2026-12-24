//! A russh channel as three byte streams and an exit status.

use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context as Cx, Poll};

use anyhow::{Result, bail};
use bytes::{Buf, Bytes};
use russh::client::Msg;
use russh::{ChannelMsg, ChannelWriteHalf};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::{mpsc, oneshot};

use super::{Connection, Lease, Request, lost};
use crate::channel::Channel;
use crate::sftp::SessionEnded;

/// Packets waiting for a slow reader.
const QUEUE: usize = 32;

struct Out {
    rx: mpsc::Receiver<Bytes>,
    rest: Bytes,
}

impl AsyncRead for Out {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Cx<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        while self.rest.is_empty() {
            match std::task::ready!(self.rx.poll_recv(cx)) {
                Some(b) => self.rest = b,
                None => return Poll::Ready(Ok(())),
            }
        }
        let n = self.rest.len().min(buf.remaining());
        buf.put_slice(&self.rest[..n]);
        self.rest.advance(n);
        Poll::Ready(Ok(()))
    }
}

struct In {
    to: Pin<Box<dyn AsyncWrite + Send>>,
    half: Arc<ChannelWriteHalf<Msg>>,
    /// Ends when the channel does: the server then takes nothing more.
    gone: oneshot::Receiver<()>,
    ended: bool,
}

impl In {
    fn check(&mut self, cx: &mut Cx<'_>) -> io::Result<()> {
        // A finished receiver must not be polled again.
        if self.gone.is_terminated() || Pin::new(&mut self.gone).poll(cx).is_ready() {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        Ok(())
    }
}

impl AsyncWrite for In {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Cx<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        self.check(cx)?;
        if buf.is_empty() {
            return Poll::Ready(Ok(0));
        }
        self.to.as_mut().poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Cx<'_>) -> Poll<io::Result<()>> {
        self.to.as_mut().poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Cx<'_>) -> Poll<io::Result<()>> {
        self.check(cx)?;
        std::task::ready!(self.to.as_mut().poll_shutdown(cx))?;
        self.ended = true;
        Poll::Ready(Ok(()))
    }
}

impl Drop for In {
    // Closing the pipe is the end of input.
    fn drop(&mut self) {
        if let (false, false, Ok(rt)) = (self.ended, self.gone.is_terminated(), tokio::runtime::Handle::try_current()) {
            let half = self.half.clone();
            rt.spawn(async move {
                let _ = half.eof().await;
            });
        }
    }
}

/// Closes the channel when the [`Channel`] is dropped.
struct Close(Option<Arc<ChannelWriteHalf<Msg>>>);

impl Drop for Close {
    fn drop(&mut self) {
        if let (Some(half), Ok(rt)) = (self.0.take(), tokio::runtime::Handle::try_current()) {
            rt.spawn(async move {
                let _ = half.close().await;
            });
        }
    }
}

/// Tells the server the terminal's size.
pub struct Size(Arc<ChannelWriteHalf<Msg>>);

impl Size {
    pub async fn set(&self, columns: u32, rows: u32) {
        let _ = self.0.window_change(columns, rows, 0, 0).await;
    }
}

pub(super) async fn start(ch: russh::Channel<Msg>, c: Arc<Connection>, request: Request<'_>, lease: Option<Lease>) -> Result<Channel> {
    Ok(start_sized(ch, c, request, lease).await?.0)
}

pub(super) async fn start_sized(mut ch: russh::Channel<Msg>, c: Arc<Connection>, request: Request<'_>, lease: Option<Lease>) -> Result<(Channel, Size)> {
    let what = match request {
        Request::Exec(command) => {
            ch.exec(true, command).await.map_err(|e| lost(&c, &e))?;
            "exec"
        }
        Request::Subsystem(name) => {
            ch.request_subsystem(true, name).await.map_err(|e| lost(&c, &e))?;
            "subsystem"
        }
        Request::Terminal(command, term, columns, rows) => {
            ch.request_pty(false, &term, columns, rows, 0, 0, &[(russh::Pty::IUTF8, 1)]).await.map_err(|e| lost(&c, &e))?;
            match command {
                Some(command) => ch.exec(true, command).await,
                None => ch.request_shell(true).await,
            }
            .map_err(|e| lost(&c, &e))?;
            "shell"
        }
    };
    let mut early = Vec::new();
    loop {
        match ch.wait().await {
            Some(ChannelMsg::Success) => break,
            // The wording of ssh, which Session::open looks for.
            Some(ChannelMsg::Failure | ChannelMsg::Close) => bail!("ssh: {what} request failed on channel 0"),
            Some(m @ (ChannelMsg::Data { .. } | ChannelMsg::ExtendedData { .. })) => early.push(m),
            Some(_) => {}
            None => return Err(SessionEnded::new(format!("ssh: {}", c.why_closed())).into()),
        }
    }
    let (mut from, half) = ch.split();
    let half = Arc::new(half);
    let (out_tx, out_rx) = mpsc::channel(QUEUE);
    let (err_tx, err_rx) = mpsc::channel(QUEUE);
    let (exit_tx, exit_rx) = oneshot::channel();
    let (gone_tx, gone) = oneshot::channel::<()>();
    let stdin = In { to: Box::pin(half.make_writer()), half: half.clone(), gone, ended: false };

    tokio::spawn(async move {
        let _gone = gone_tx;
        let (mut out, mut err) = (Some(out_tx), Some(err_tx));
        let mut code = None;
        let mut early = early.into_iter();
        loop {
            let m = match early.next() {
                Some(m) => Some(m),
                None => from.wait().await,
            };
            // Keeps reading when nobody listens any more: the server must get its room back.
            match m {
                Some(ChannelMsg::Data { data }) => {
                    if let Some(tx) = &out
                        && tx.send(data).await.is_err()
                    {
                        out = None;
                    }
                }
                Some(ChannelMsg::ExtendedData { data, ext: 1 }) => {
                    if let Some(tx) = &err
                        && tx.send(data).await.is_err()
                    {
                        err = None;
                    }
                }
                Some(ChannelMsg::Eof) => (out, err) = (None, err),
                Some(ChannelMsg::ExitStatus { exit_status }) => code = Some(exit_status as i32),
                Some(ChannelMsg::ExitSignal { .. }) => code = Some(-1),
                Some(ChannelMsg::Close) => break,
                Some(_) => {}
                None => {
                    if let (Some(tx), None) = (&err, code) {
                        let _ = tx.try_send(format!("ssh: {}\n", c.why_closed()).into());
                    }
                    break;
                }
            }
        }
        drop((out, err));
        drop(lease);
        // Without a status: what ssh reports when the connection is lost.
        let _ = exit_tx.send(code.unwrap_or(255));
    });

    let size = Size(half.clone());
    let close = Close(Some(half));
    let channel = Channel::new(Box::new(stdin), Box::new(Out { rx: out_rx, rest: Bytes::new() }), Box::new(Out { rx: err_rx, rest: Bytes::new() }), async move {
        let mut close = close;
        let code = exit_rx.await.unwrap_or(255);
        // It has ended by itself.
        close.0.take();
        Ok(code)
    });
    Ok((channel, size))
}
