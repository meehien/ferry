//! Folder watching for edit sessions, with Linux inotify: a thread reads
//! events and passes the names of files written, created, moved in or renamed
//! to the UI thread. Dropping the handle stops it.

use std::ffi::{CString, OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::Path;

struct Watch {
    fd: i32,
    wd: i32,
}

impl Drop for Watch {
    fn drop(&mut self) {
        // The reader thread sees IN_IGNORED, stops and closes the descriptor.
        unsafe { libc::inotify_rm_watch(self.fd, self.wd) };
    }
}

pub fn watch_dir(dir: &Path, changed: Box<dyn Fn(&OsStr)>) -> Option<Box<dyn std::any::Any>> {
    let path = CString::new(dir.as_os_str().as_bytes()).ok()?;
    // SAFETY: plain system calls on a descriptor this function owns.
    let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
    if fd < 0 {
        return None;
    }
    let mask = libc::IN_CLOSE_WRITE | libc::IN_CREATE | libc::IN_MOVED_TO | libc::IN_MODIFY;
    let wd = unsafe { libc::inotify_add_watch(fd, path.as_ptr(), mask) };
    if wd < 0 {
        unsafe { libc::close(fd) };
        return None;
    }
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<OsString>();
    std::thread::Builder::new()
        .name("shellship-watch".into())
        .spawn(move || {
            let mut buf = [0u8; 4096];
            'read: loop {
                let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
                if n <= 0 {
                    break;
                }
                let mut off = 0usize;
                let header = std::mem::size_of::<libc::inotify_event>();
                while off + header <= n as usize {
                    // SAFETY: the kernel wrote whole events into buf.
                    let ev: libc::inotify_event = unsafe { std::ptr::read_unaligned(buf.as_ptr().add(off).cast()) };
                    let name_bytes = &buf[off + header..off + header + ev.len as usize];
                    off += header + ev.len as usize;
                    if ev.mask & libc::IN_IGNORED != 0 {
                        break 'read;
                    }
                    let name: Vec<u8> = name_bytes.iter().copied().take_while(|&b| b != 0).collect();
                    if !name.is_empty() && tx.send(OsString::from_vec(name)).is_err() {
                        break 'read;
                    }
                }
            }
            unsafe { libc::close(fd) };
        })
        .ok()?;
    shellship_model::exec::spawn_local(async move {
        while let Some(name) = rx.recv().await {
            changed(&name);
        }
    });
    Some(Box::new(Watch { fd, wd }))
}
