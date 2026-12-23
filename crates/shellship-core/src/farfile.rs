//! A file on a server for code that reads files here and there: only the parts that it asks for are fetched.

use std::io::{Error, ErrorKind, Read, Result, Seek, SeekFrom};
use std::sync::Arc;

use crate::sftp::proto::SSH_FXF_READ;
use crate::sftp::{Attrs, Handle, Session, expect_data};

/// A server without SFTP sends files only whole.
const WHOLE: u64 = 50 << 20;
const BLOCK: u32 = 32 << 10;

pub trait Source: Read + Seek + Send {}
impl<T: Read + Seek + Send> Source for T {}

/// `size`: as the folder said. The result reads on a thread that may block.
pub async fn open(s: &Session, path: &str, size: u64) -> anyhow::Result<Box<dyn Source>> {
    if let Some(shell) = s.shell() {
        anyhow::ensure!(size <= WHOLE, "{path}: too large to read whole");
        let mut file = nameless()?;
        shell.get(path, &file, &Arc::default()).await?;
        file.rewind()?;
        return Ok(Box::new(file));
    }
    // Not a pipe or device, which might have no end.
    let attrs = s.stat(path).await?;
    anyhow::ensure!(attrs.is_file(), "{path}: not a file");
    let handle = s.open_file(path, SSH_FXF_READ, &Attrs::default()).await?;
    Ok(Box::new(Far { session: s.clone(), handle, size: attrs.size.unwrap_or(size), at: 0, block: Vec::new(), start: 0, runtime: tokio::runtime::Handle::current() }))
}

/// A temporary file without a name, so that nothing of it can stay.
pub(crate) fn nameless() -> anyhow::Result<std::fs::File> {
    let dir = crate::private::new_temp_dir("shellship-copy")?;
    let temp = dir.join("file");
    let file = std::fs::File::options().read(true).write(true).create_new(true).open(&temp);
    let _ = std::fs::remove_file(&temp);
    let _ = std::fs::remove_dir(&dir);
    Ok(file?)
}

struct Far {
    session: Session,
    handle: Handle,
    size: u64,
    at: u64,
    /// The last block, which begins at `start`.
    block: Vec<u8>,
    start: u64,
    runtime: tokio::runtime::Handle,
}

impl Far {
    /// Where the next byte is in the block.
    fn place(&self) -> Option<usize> {
        self.at.checked_sub(self.start).and_then(|n| usize::try_from(n).ok()).filter(|n| *n < self.block.len())
    }
}

impl Drop for Far {
    fn drop(&mut self) {
        // Nobody needs the answer.
        let _ = self.session.send_close(&self.handle);
    }
}

impl Read for Far {
    fn read(&mut self, to: &mut [u8]) -> Result<usize> {
        if self.place().is_none() {
            if self.at >= self.size {
                return Ok(0);
            }
            let asked = BLOCK.min(self.session.max_read());
            let data = self.runtime.block_on(async { expect_data(self.session.send_read(&self.handle, self.at, asked)?.wait().await?, asked.into()) }).map_err(Error::other)?;
            self.block = data.map(|d| d.to_vec()).unwrap_or_default();
            self.start = self.at;
        }
        let Some(from) = self.place() else { return Ok(0) };
        let n = (self.block.len() - from).min(to.len());
        to[..n].copy_from_slice(&self.block[from..from + n]);
        self.at += n as u64;
        Ok(n)
    }
}

impl Seek for Far {
    fn seek(&mut self, to: SeekFrom) -> Result<u64> {
        let at = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(n) => self.size.checked_add_signed(n),
            SeekFrom::Current(n) => self.at.checked_add_signed(n),
        };
        self.at = at.ok_or(ErrorKind::InvalidInput)?;
        Ok(self.at)
    }
}
