//! A command or subsystem running on the server, whatever carries it.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::process::Child;

use crate::log::{Level, log};

pub type Reader = Box<dyn AsyncRead + Send + Unpin>;
pub type Writer = Box<dyn AsyncWrite + Send + Unpin>;
type Exit = Pin<Box<dyn Future<Output = Result<i32>> + Send>>;

/// Its three streams and its exit status. Dropping it ends the channel.
pub struct Channel {
    pub stdin: Option<Writer>,
    pub stdout: Option<Reader>,
    pub stderr: Option<Reader>,
    exit: Exit,
    /// Set for `ssh -v`, whose lines go into the log of this server.
    pub(crate) verbose: Option<String>,
}

/// What a finished command left behind.
pub struct Output {
    /// Exit status; 255 also means that ssh itself failed.
    pub code: i32,
    pub stdout: Vec<u8>,
    pub stderr: String,
}

impl Channel {
    pub fn new(stdin: Writer, stdout: Reader, stderr: Reader, exit: impl Future<Output = Result<i32>> + Send + 'static) -> Self {
        Channel { stdin: Some(stdin), stdout: Some(stdout), stderr: Some(stderr), exit: Box::pin(exit), verbose: None }
    }

    /// An `ssh` process with piped streams (started with kill_on_drop).
    pub fn from_child(mut child: Child) -> Result<Self> {
        let stdin = child.stdin.take().context("ssh stdin")?;
        let stdout = child.stdout.take().context("ssh stdout")?;
        let stderr = child.stderr.take().context("ssh stderr")?;
        Ok(Channel::new(Box::new(stdin), Box::new(stdout), Box::new(stderr), async move {
            // No code: killed by a signal.
            Ok(child.wait().await?.code().unwrap_or(-1))
        }))
    }

    /// The exit status, once the command has ended.
    pub async fn wait(&mut self) -> Result<i32> {
        (&mut self.exit).await
    }

    /// Collect stderr in the background.
    pub fn watch_stderr(&mut self) -> Stderr {
        let text = Arc::new(Mutex::new(String::new()));
        let verbose = self.verbose.clone();
        let task = self.stderr.take().map(|mut err| {
            let sink = text.clone();
            tokio::spawn(async move {
                if let Some(server) = verbose {
                    let (mut lines, mut line) = (tokio::io::BufReader::new(err), Vec::new());
                    while let Ok(n @ 1..) = lines.read_until(b'\n', &mut line).await {
                        let said = String::from_utf8_lossy(&line[..n]);
                        match crate::log::from_ssh(&said) {
                            Some(t) => log(Level::Debug, &server, || t.to_string()),
                            None => sink.lock().unwrap().push_str(&said),
                        }
                        line.clear();
                    }
                    return;
                }
                let mut buf = [0u8; 4096];
                while let Ok(n) = err.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                    sink.lock().unwrap().push_str(&String::from_utf8_lossy(&buf[..n]));
                }
            })
        });
        Stderr { text, task }
    }

    /// Send `input`, then run to the end.
    pub async fn output(mut self, input: &[u8]) -> Result<Output> {
        let errors = self.watch_stderr();
        let stdin = self.stdin.take();
        let mut stdout = self.stdout.take().context("stdout already taken")?;
        let mut out = Vec::new();
        let feed = async {
            if let Some(mut w) = stdin {
                // A command may end without reading all of it: its exit status tells.
                let _ = w.write_all(input).await;
                let _ = w.shutdown().await;
            }
        };
        let (_, read) = tokio::join!(feed, stdout.read_to_end(&mut out));
        read?;
        let code = self.wait().await?;
        let stderr = if code == 0 { errors.so_far() } else { errors.finish().await };
        Ok(Output { code, stdout: out, stderr })
    }
}

/// Text arriving on a channel's stderr.
pub struct Stderr {
    pub text: Arc<Mutex<String>>,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl Stderr {
    pub fn so_far(&self) -> String {
        self.text.lock().unwrap().trim().to_owned()
    }

    /// The whole text, after the command has ended. The background process
    /// that keeps an OpenSSH connection open can hold the pipe (through a
    /// ProxyCommand), so the end of the stream may never come.
    pub async fn finish(mut self) -> String {
        if let Some(t) = self.task.take() {
            let _ = tokio::time::timeout(Duration::from_secs(2), t).await;
        }
        self.so_far()
    }
}
