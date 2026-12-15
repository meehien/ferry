//! Tar over SSH: one stream instead of one SFTP exchange per file.
//!
//! For trees of many small files this removes the per-file round trips
//! entirely. Needs `tar` on the remote side (GNU, BSD and busybox all work);
//! the local side uses the `tar` crate, so nothing extra is needed locally.

use std::io::{Read, Write};
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use anyhow::{Context, Result, bail};

use crate::ssh::{Master, shell_quote};
use crate::transfer::Progress;

struct Counting<R> {
    inner: R,
    progress: Arc<Progress>,
}

impl<R: Read> Read for Counting<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.progress.bytes.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}

struct CountingW<W> {
    inner: W,
    progress: Arc<Progress>,
}

impl<W: Write> Write for CountingW<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.progress.bytes.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

/// Download `remote_dir` into `local_dir` as one tar stream.
pub async fn get_tree(master: &Master, remote_dir: &str, local_dir: &Path, progress: Arc<Progress>) -> Result<()> {
    let mut cmd = master.std_command();
    cmd.arg("-T").arg("--").arg(&master.target().host)
        .arg(format!("tar -C {} -cf - .", shell_quote(remote_dir)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let local_dir = local_dir.to_owned();
    tokio::task::spawn_blocking(move || -> Result<()> {
        std::fs::create_dir_all(&local_dir)?;
        let mut child = cmd.spawn().context("starting ssh")?;
        let stdout = child.stdout.take().context("ssh stdout")?;
        let mut archive = tar::Archive::new(std::io::BufReader::with_capacity(1 << 20, Counting { inner: stdout, progress }));
        archive.set_preserve_mtime(true);
        archive.set_preserve_permissions(true);
        archive.set_overwrite(true);
        let unpacked = archive.unpack(&local_dir);
        let out = child.wait_with_output()?;
        if !out.status.success() {
            bail!("remote tar failed: {}", String::from_utf8_lossy(&out.stderr).trim());
        }
        unpacked.context("unpacking")
    })
    .await?
}

/// Upload `local_dir` into `remote_dir` (created if needed) as one tar stream.
pub async fn put_tree(master: &Master, local_dir: &Path, remote_dir: &str, progress: Arc<Progress>) -> Result<()> {
    let q = shell_quote(remote_dir);
    let mut cmd = master.std_command();
    cmd.arg("-T").arg("--").arg(&master.target().host)
        .arg(format!("mkdir -p {q} && tar -C {q} -xf -"))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let local_dir = local_dir.to_owned();
    tokio::task::spawn_blocking(move || -> Result<()> {
        let mut child = cmd.spawn().context("starting ssh")?;
        let stdin = child.stdin.take().context("ssh stdin")?;
        let w = std::io::BufWriter::with_capacity(1 << 20, CountingW { inner: stdin, progress });
        let mut builder = tar::Builder::new(w);
        builder.follow_symlinks(false);
        // The writer (and with it ssh's stdin) is dropped after the final
        // flush, which ends the remote tar.
        let packed = builder.append_dir_all(".", &local_dir).and_then(|_| builder.into_inner()).and_then(|mut w| w.flush());
        let out = child.wait_with_output()?;
        packed.context("packing")?;
        if !out.status.success() {
            bail!("remote tar failed: {}", String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok(())
    })
    .await?
}
