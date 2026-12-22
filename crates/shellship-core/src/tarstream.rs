//! Tar over SSH: one stream instead of one SFTP exchange per file.
//!
//! For trees of many small files this removes the per-file round trips
//! entirely. Needs `tar` on the remote side (GNU, BSD and busybox all work);
//! the local side uses the `tar` crate, so nothing extra is needed locally.

use std::io::{ErrorKind, Read, Write};
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::runtime::Handle;

use crate::channel::Channel;
use crate::shell::{Remote, command_line, not_run, skip_to_marker};
use crate::ssh::Master;
use crate::transfer::{Cancelled, Progress};

/// A channel's stream for the blocking tar code: counts the bytes and obeys
/// pause, stop and the speed limit.
struct Blocking<S> {
    inner: S,
    runtime: Handle,
    progress: Arc<Progress>,
}

impl<S: tokio::io::AsyncRead + Unpin> Read for Blocking<S> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.runtime.block_on(async {
            self.progress.gate().await.map_err(std::io::Error::other)?;
            let n = self.inner.read(buf).await?;
            self.progress.add(n as u64);
            Ok(n)
        })
    }
}

impl<S: tokio::io::AsyncWrite + Unpin> Write for Blocking<S> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.runtime.block_on(async {
            self.progress.gate().await.map_err(std::io::Error::other)?;
            let n = self.inner.write(buf).await?;
            self.progress.add(n as u64);
            Ok(n)
        })
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.runtime.block_on(self.inner.flush())
    }
}

/// The result of the local side, unless the remote tar says why it ended.
async fn finish(mut channel: Channel, errors: crate::channel::Stderr, remote: Option<Remote>, local: Result<()>, progress: &Progress) -> Result<()> {
    if progress.is_cancelled() {
        // Dropping both ends the remote tar.
        return Err(Cancelled.into());
    }
    // A full disk here also makes the remote tar fail.
    if let Err(e) = &local
        && let Some(io) = e.downcast_ref::<std::io::Error>()
        && !matches!(io.kind(), ErrorKind::UnexpectedEof | ErrorKind::BrokenPipe | ErrorKind::ConnectionReset | ErrorKind::WriteZero | ErrorKind::Other)
    {
        return local;
    }
    let code = channel.wait().await?;
    if let Some(mut r) = remote {
        r.ended();
    }
    if code != 0 {
        let text = errors.finish().await;
        if code == 255 {
            return Err(not_run(code, &text));
        }
        bail!("remote tar failed: {text}");
    }
    local
}

/// Download `remote_dir` into `local_dir` as one tar stream.
pub async fn get_tree(master: &Master, remote_dir: &str, local_dir: &Path, progress: Arc<Progress>) -> Result<()> {
    let mut channel = master.open_bulk(&command_line(&master.encode(remote_dir), "exec tar -C \"$p\" -cf - .")).await?;
    let errors = channel.watch_stderr();
    drop(channel.stdin.take());
    let mut stdout = channel.stdout.take().context("ssh stdout")?;
    let Some(before) = skip_to_marker(&mut stdout).await? else {
        let code = channel.wait().await?;
        return Err(not_run(code, &errors.finish().await));
    };
    let remote = Remote::new(master, &before);
    let local_dir = local_dir.to_owned();
    let stream = Blocking { inner: stdout, runtime: Handle::current(), progress: progress.clone() };
    let unpacked = tokio::task::spawn_blocking(move || -> Result<()> {
        std::fs::create_dir_all(&local_dir)?;
        let mut stream = std::io::BufReader::with_capacity(1 << 20, stream);
        let mut archive = tar::Archive::new(&mut stream);
        archive.set_preserve_mtime(true);
        // Read, write and execute only: no set-user-ID from a server.
        archive.set_preserve_permissions(false);
        archive.set_overwrite(true);
        archive.unpack(&local_dir).context("unpacking")?;
        // The padding after the archive, so that the remote tar ends well.
        std::io::copy(&mut stream, &mut std::io::sink())?;
        Ok(())
    })
    .await?;
    finish(channel, errors, Some(remote), unpacked, &progress).await
}

/// Upload `local_dir` into `remote_dir` (created if needed) as one tar stream.
pub async fn put_tree(master: &Master, local_dir: &Path, remote_dir: &str, progress: Arc<Progress>) -> Result<()> {
    // -o: files belong to the login user, also when that is root.
    let body = "mkdir -p \"$p\" && exec tar -C \"$p\" -xof -";
    let mut channel = master.open_bulk(&command_line(&master.encode(remote_dir), body)).await?;
    let errors = channel.watch_stderr();
    let stdin = channel.stdin.take().context("ssh stdin")?;
    let local_dir = local_dir.to_owned();
    let stream = Blocking { inner: stdin, runtime: Handle::current(), progress: progress.clone() };
    let packed = tokio::task::spawn_blocking(move || -> Result<()> {
        let mut builder = tar::Builder::new(std::io::BufWriter::with_capacity(1 << 20, stream));
        builder.follow_symlinks(false);
        builder.append_dir_all(".", &local_dir).context("packing")?;
        let mut stream = builder.into_inner()?.into_inner().map_err(|e| e.into_error())?;
        stream.flush()?;
        // The end of the stream ends the remote tar.
        stream.runtime.block_on(stream.inner.shutdown())?;
        Ok(())
    })
    .await?;
    finish(channel, errors, None, packed, &progress).await
}
