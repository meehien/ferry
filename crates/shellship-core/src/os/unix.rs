//! Linux and macOS.

use std::borrow::Cow;
use std::ffi::{CStr, CString, OsStr};
use std::fs::{File, Metadata, OpenOptions, Permissions};
use std::io::{Error, Read, Result, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

pub use std::os::unix::fs::{FileExt, MetadataExt};
pub use tokio::net::{UnixListener as Listener, UnixStream as Stream};

use super::{How, TerminalEvent};

pub(super) fn root() -> PathBuf {
    "/".into()
}

// ---- the user and the computer ------------------------------------------------------

pub fn uid() -> u32 {
    // SAFETY: always works.
    unsafe { libc::getuid() }
}

pub fn user_name() -> String {
    let mut buf = vec![0u8; 4096];
    // SAFETY: the names it points to are in `buf`, which lives longer.
    unsafe {
        let mut pw: libc::passwd = std::mem::zeroed();
        let mut found = std::ptr::null_mut();
        if libc::getpwuid_r(uid(), &mut pw, buf.as_mut_ptr().cast(), buf.len(), &mut found) == 0 && !found.is_null() {
            return CStr::from_ptr(pw.pw_name).to_string_lossy().into_owned();
        }
    }
    std::env::var("USER").unwrap_or_else(|_| "root".into())
}

/// The name of a user or group of macOS, which has few of them in files.
#[cfg(target_os = "macos")]
pub fn account(id: u32, group: bool) -> Option<String> {
    let mut buf = vec![0 as libc::c_char; 4096];
    // SAFETY: the records are filled in when they are found, and point into `buf`, which is still there.
    unsafe {
        let name = if group {
            let (mut g, mut found) = (std::mem::zeroed::<libc::group>(), std::ptr::null_mut());
            libc::getgrgid_r(id, &mut g, buf.as_mut_ptr(), buf.len(), &mut found);
            if found.is_null() { return None } else { g.gr_name }
        } else {
            let (mut p, mut found) = (std::mem::zeroed::<libc::passwd>(), std::ptr::null_mut());
            libc::getpwuid_r(id, &mut p, buf.as_mut_ptr(), buf.len(), &mut found);
            if found.is_null() { return None } else { p.pw_name }
        };
        Some(CStr::from_ptr(name).to_string_lossy().into_owned())
    }
}

pub fn computer_name() -> String {
    let mut buf = [0u8; 256];
    // SAFETY: it writes at most the length that is passed.
    if unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len() - 1) } != 0 {
        return "localhost".into();
    }
    let end = buf.iter().position(|b| *b == 0).unwrap_or(0);
    String::from_utf8_lossy(&buf[..end]).into_owned()
}

/// The folder of OpenSSH's settings for all users.
pub fn ssh_for_all() -> PathBuf {
    "/etc/ssh".into()
}

/// The user's ssh-agent.
pub fn usual_agent() -> Option<PathBuf> {
    std::env::var_os("SSH_AUTH_SOCK").filter(|s| !s.is_empty()).map(PathBuf::from)
}

// ---- files --------------------------------------------------------------------------

/// Does it belong to this user?
pub fn is_mine(_: &Path, m: &Metadata) -> bool {
    m.uid() == uid()
}

/// Can others change it, so that ssh does not trust it?
pub fn others_write(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| (m.uid() != 0 && m.uid() != uid()) || m.mode() & 0o022 != 0)
}

/// Is a private key of this user open for others?
pub fn others_read(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.uid() == uid() && m.mode() & 0o077 != 0)
}

pub fn is_program(path: &Path) -> bool {
    path.metadata().is_ok_and(|m| m.is_file() && m.mode() & 0o111 != 0)
}

/// The folder DESKTOP, DOCUMENTS or DOWNLOAD, where the system says it itself.
pub fn user_folder(name: &str) -> Option<PathBuf> {
    let folder = match name {
        "DESKTOP" => "Desktop",
        "DOCUMENTS" => "Documents",
        "DOWNLOAD" => "Downloads",
        _ => return None,
    };
    // Finder shows them in the user's language, but this is what they are called.
    cfg!(target_os = "macos").then(|| super::home().join(folder))
}

/// Finder has a sign for this; others only have the name.
pub fn is_hidden(m: &Metadata) -> bool {
    #[cfg(target_os = "macos")]
    return std::os::macos::fs::MetadataExt::st_flags(m) & libc::UF_HIDDEN != 0;
    #[cfg(not(target_os = "macos"))]
    {
        let _ = m;
        false
    }
}

/// Do both paths lead to one file?
pub fn same_file(a: &Path, b: &Path) -> bool {
    let of = |p: &Path| p.metadata().ok().map(|m| (m.dev(), m.ino()));
    of(a).is_some_and(|a| Some(a) == of(b))
}

/// Is the open file still the one that has this path?
pub fn is_at(file: &File, path: &Path) -> bool {
    let of = |m: Metadata| (m.dev(), m.ino());
    file.metadata().is_ok_and(|f| path.metadata().is_ok_and(|p| of(f) == of(p)))
}

/// Bytes that this user can still store in the folder.
pub fn free_space(folder: &Path) -> Option<u64> {
    let folder = CString::new(folder.as_os_str().as_bytes()).ok()?;
    let mut s = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `folder` ends with 0, and `s` is only read when the call has filled it.
    let s = unsafe { (libc::statvfs(folder.as_ptr(), s.as_mut_ptr()) == 0).then(|| s.assume_init()) }?;
    // The types of these differ between systems.
    #[allow(clippy::unnecessary_cast)]
    Some((s.f_frsize as u64).saturating_mul(s.f_bavail as u64))
}

/// The names in it reach the disk.
pub fn sync_folder(folder: &Path) -> Result<()> {
    File::open(folder)?.sync_all()
}

pub fn set_folder_time(folder: &Path, time: std::time::SystemTime) -> Result<()> {
    File::open(folder)?.set_modified(time)
}

/// Further names of a file.
pub fn names(_: &Path, m: &Metadata) -> u64 {
    m.nlink()
}

/// Make a file with this mode, or open the one that is there.
pub fn create(path: &Path, how: How, mode: u32) -> Result<File> {
    let mut o = File::options();
    o.read(true).mode(mode);
    match how {
        How::New => o.write(true).create_new(true),
        How::Empty => o.write(true).create(true).truncate(true),
        How::Append => o.append(true).create(true),
        How::Keep => o.write(true).create(true).truncate(false),
    };
    o.open(path)
}

/// Open a file. A link is an error.
pub fn open_no_link(options: &mut OpenOptions, path: &Path) -> Result<File> {
    options.custom_flags(libc::O_NOFOLLOW).open(path)
}

/// A new folder that only this user can open.
pub fn make_private_dir(path: &Path) -> Result<()> {
    std::fs::DirBuilder::new().mode(0o700).create(path)
}

/// The same, with the folders that it is in.
pub fn make_private_dirs(path: &Path) -> Result<()> {
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(path)
}

/// Only for this user, if it is more open.
pub fn close_to_others(path: &Path) -> Result<()> {
    let mode = std::fs::metadata(path)?.mode() & 0o7777;
    if mode & 0o077 == 0 { Ok(()) } else { std::fs::set_permissions(path, Permissions::from_mode(mode & 0o700)) }
}

pub fn set_mode(path: &Path, mode: u32) -> Result<()> {
    std::fs::set_permissions(path, Permissions::from_mode(mode))
}

pub fn set_file_mode(file: &File, mode: u32) -> Result<()> {
    file.set_permissions(Permissions::from_mode(mode))
}

/// `link`: of the link itself.
pub fn set_owner(path: &Path, uid: Option<u32>, gid: Option<u32>, link: bool) -> Result<()> {
    if link { std::os::unix::fs::lchown(path, uid, gid) } else { std::os::unix::fs::chown(path, uid, gid) }
}

/// Make the link `at`, which leads to `target`.
pub fn make_link(target: &Path, at: &Path) -> Result<()> {
    std::os::unix::fs::symlink(target, at)
}

/// Give the new file the owner, mode and attributes (tags, access lists) of the
/// old one, whose place it takes. False when that is not possible.
pub fn take_over(file: &File, old: &Path, m: &Metadata) -> bool {
    let Ok(now) = file.metadata() else { return false };
    now.uid() == m.uid()
        && (now.gid() == m.gid() || std::os::unix::fs::fchown(file, None, Some(m.gid())).is_ok())
        && copy_attributes(old, file)
        // Writing takes the set-user-ID bit away in place too.
        && set_file_mode(file, m.mode() & 0o777).is_ok()
}

fn copy_attributes(old: &Path, new: &File) -> bool {
    let Ok(old) = File::open(old) else { return false };
    let mut names = vec![0u8; 64 * 1024];
    let Some(n) = attribute::list(&old, &mut names) else { return Error::last_os_error().raw_os_error() == Some(libc::ENOTSUP) };
    let mut value = vec![0u8; 64 * 1024];
    names[..n].split_inclusive(|b| *b == 0).filter_map(|n| CStr::from_bytes_with_nul(n).ok()).all(|name| {
        // A label comes from the folder, and capabilities end with the old content.
        if name.to_bytes().starts_with(b"security.") {
            return true;
        }
        attribute::get(&old, name, &mut value).is_some_and(|n| attribute::set(new, name, &value[..n]))
    })
}

/// Extended attributes. macOS has two more arguments.
mod attribute {
    use super::*;

    // SAFETY, for all: the system reads and writes at most the length that is passed.

    pub fn list(f: &File, buf: &mut [u8]) -> Option<usize> {
        #[cfg(target_os = "macos")]
        let n = unsafe { libc::flistxattr(f.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len(), 0) };
        #[cfg(not(target_os = "macos"))]
        let n = unsafe { libc::flistxattr(f.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
        n.try_into().ok()
    }

    pub fn get(f: &File, name: &CStr, buf: &mut [u8]) -> Option<usize> {
        #[cfg(target_os = "macos")]
        let n = unsafe { libc::fgetxattr(f.as_raw_fd(), name.as_ptr(), buf.as_mut_ptr().cast(), buf.len(), 0, 0) };
        #[cfg(not(target_os = "macos"))]
        let n = unsafe { libc::fgetxattr(f.as_raw_fd(), name.as_ptr(), buf.as_mut_ptr().cast(), buf.len()) };
        n.try_into().ok()
    }

    pub fn set(f: &File, name: &CStr, value: &[u8]) -> bool {
        #[cfg(target_os = "macos")]
        let r = unsafe { libc::fsetxattr(f.as_raw_fd(), name.as_ptr(), value.as_ptr().cast(), value.len(), 0, 0) };
        #[cfg(not(target_os = "macos"))]
        let r = unsafe { libc::fsetxattr(f.as_raw_fd(), name.as_ptr(), value.as_ptr().cast(), value.len(), 0) };
        r == 0
    }
}

/// The user's tags of a file, as other file managers know them, and not of what
/// a link leads to.
#[cfg(not(target_os = "macos"))]
pub mod tags {
    use super::*;

    const NAME: &CStr = c"user.xdg.tags";

    pub fn read(path: &Path) -> String {
        let Ok(p) = CString::new(path.as_os_str().as_bytes()) else { return String::new() };
        let mut buf = vec![0u8; 1024];
        // SAFETY: it writes at most the length that is passed.
        let n = unsafe { libc::lgetxattr(p.as_ptr(), NAME.as_ptr(), buf.as_mut_ptr().cast(), buf.len()) };
        usize::try_from(n).map(|n| String::from_utf8_lossy(&buf[..n]).into_owned()).unwrap_or_default()
    }

    pub fn write(path: &Path, tags: &str) -> Result<()> {
        let p = CString::new(path.as_os_str().as_bytes())?;
        // SAFETY: pointers and lengths come from live values.
        let r = unsafe { libc::lsetxattr(p.as_ptr(), NAME.as_ptr(), tags.as_ptr().cast(), tags.len(), 0) };
        if r == 0 { Ok(()) } else { Err(Error::last_os_error()) }
    }
}

/// The Finder's tags: a list of names in Apple's binary format, a colour's with
/// the number of the colour in a second line.
#[cfg(target_os = "macos")]
pub mod tags {
    use super::*;

    const NAME: &CStr = c"com.apple.metadata:_kMDItemUserTags";
    const COLOURS: [(&str, u8); 7] = [("grey", 1), ("green", 2), ("purple", 3), ("blue", 4), ("yellow", 5), ("red", 6), ("orange", 7)];

    pub fn read(path: &Path) -> String {
        let Ok(p) = CString::new(path.as_os_str().as_bytes()) else { return String::new() };
        let mut buf = vec![0u8; 16 * 1024];
        // SAFETY: it writes at most the length that is passed.
        let n = unsafe { libc::getxattr(p.as_ptr(), NAME.as_ptr(), buf.as_mut_ptr().cast(), buf.len(), 0, libc::XATTR_NOFOLLOW) };
        let Some(all) = usize::try_from(n).ok().and_then(|n| crate::plist::strings(&buf[..n])) else { return String::new() };
        let name = |t: &String| match t.split_once('\n') {
            Some((_, n)) if COLOURS.iter().any(|c| n == c.1.to_string()) => COLOURS.iter().find(|c| n == c.1.to_string()).map_or(String::new(), |c| c.0.into()),
            Some((name, _)) => name.to_string(),
            None => t.clone(),
        };
        all.iter().map(name).collect::<Vec<_>>().join(",")
    }

    pub fn write(path: &Path, tags: &str) -> Result<()> {
        let p = CString::new(path.as_os_str().as_bytes())?;
        let named = |t: &str| match COLOURS.iter().find(|c| c.0 == t) {
            Some((_, n)) => format!("{}{}\n{n}", t[..1].to_uppercase(), if t == "grey" { "ray" } else { &t[1..] }),
            None => t.to_string(),
        };
        let all: Vec<String> = tags.split(',').filter(|t| !t.is_empty()).map(named).collect();
        let value = crate::plist::from_strings(&all);
        // SAFETY: pointers and lengths come from live values.
        let r = unsafe {
            if all.is_empty() {
                libc::removexattr(p.as_ptr(), NAME.as_ptr(), libc::XATTR_NOFOLLOW)
            } else {
                libc::setxattr(p.as_ptr(), NAME.as_ptr(), value.as_ptr().cast(), value.len(), 0, libc::XATTR_NOFOLLOW)
            }
        };
        match Error::last_os_error() {
            _ if r == 0 => Ok(()),
            e if all.is_empty() && e.raw_os_error() == Some(libc::ENOATTR) => Ok(()),
            e => Err(e),
        }
    }
}

// ---- programs -----------------------------------------------------------------------

/// Bytes for the command line of a program.
pub fn argument(bytes: &[u8]) -> Cow<'_, OsStr> {
    OsStr::from_bytes(bytes).into()
}

/// `command`, as the user writes it for this system.
pub fn shell(command: &str) -> std::process::Command {
    let mut c = std::process::Command::new("sh");
    c.arg("-c").arg(command);
    c
}

/// It gets a group of its own, which [`end_group`] ends.
pub fn own_group(c: &mut std::process::Command) {
    std::os::unix::process::CommandExt::process_group(c, 0);
}

/// End a program that has its [`own_group`], and what it started.
pub fn end_group(leader: u32) {
    if let Ok(pid) = i32::try_from(leader)
        && pid > 1
    {
        // SAFETY: only sends a signal.
        unsafe { libc::kill(-pid, libc::SIGTERM) };
    }
}

/// It shows no window of its own.
pub fn quiet(_: &mut std::process::Command) {}

// ---- connections between programs on this computer ------------------------------------

/// Where a socket with this name is, in a folder of the user's own.
pub fn socket(dir: &Path, name: &str) -> PathBuf {
    dir.join(name)
}

/// Listen there. A socket that nobody uses any more makes room.
pub fn listen(path: &Path) -> Result<Listener> {
    let _ = std::fs::remove_file(path);
    let l = Listener::bind(path)?;
    set_mode(path, 0o600)?;
    Ok(l)
}

pub async fn accept(l: &mut Listener) -> Result<Stream> {
    l.accept().await.map(|(s, _)| s)
}

pub async fn connect(path: &Path) -> Result<Stream> {
    Stream::connect(path).await
}

/// Does somebody listen there?
pub fn is_open(path: &Path) -> bool {
    std::os::unix::net::UnixStream::connect(path).is_ok()
}

pub fn remove_socket(path: &Path) {
    let _ = std::fs::remove_file(path);
}

/// Is a program of this user on the other side?
pub fn same_user(s: &Stream) -> bool {
    s.peer_cred().is_ok_and(|c| c.uid() == uid())
}

// ---- the terminal -------------------------------------------------------------------

/// Is there a screen for a program with windows?
pub fn has_display(var: impl Fn(&str) -> Option<String>) -> bool {
    cfg!(target_os = "macos") || var("DISPLAY").is_some() || var("WAYLAND_DISPLAY").is_some()
}

/// The terminal that the program runs in, whatever its input and output are.
pub struct Tty(File);

impl Tty {
    pub fn open() -> Option<Tty> {
        File::options().read(true).write(true).open("/dev/tty").ok().map(Tty)
    }

    /// None: the input ended.
    pub fn ask(mut self, prompt: &str, echo: bool) -> Result<Option<zeroize::Zeroizing<String>>> {
        let old = settings(self.0.as_raw_fd())?;
        let mut quiet = old;
        if !echo {
            quiet.c_lflag &= !(libc::ECHO | libc::ECHOE | libc::ECHOK | libc::ECHONL);
        }
        let _back = Restore::to(self.0.as_raw_fd(), old, quiet);
        self.0.write_all(prompt.as_bytes())?;
        let mut line = zeroize::Zeroizing::new(Vec::with_capacity(256));
        let mut b = [0u8; 1];
        let ended = loop {
            if self.0.read(&mut b)? == 0 {
                break false;
            }
            if b[0] == b'\n' {
                break true;
            }
            line.push(b[0]);
        };
        if !echo {
            self.0.write_all(b"\n")?;
        }
        Ok((ended || !line.is_empty()).then(|| zeroize::Zeroizing::new(String::from_utf8_lossy(&line).into_owned())))
    }
}

fn settings(fd: i32) -> Result<libc::termios> {
    // SAFETY: it is filled in when the call works.
    unsafe {
        let mut t = std::mem::zeroed();
        if libc::tcgetattr(fd, &mut t) != 0 { Err(Error::last_os_error()) } else { Ok(t) }
    }
}

/// Puts the terminal's settings back, also when reading fails.
struct Restore(i32, libc::termios);

impl Restore {
    fn to(fd: i32, old: libc::termios, new: libc::termios) -> Restore {
        // SAFETY: `new` is a complete value, as `old` is below.
        unsafe { libc::tcsetattr(fd, libc::TCSAFLUSH, &new) };
        Restore(fd, old)
    }
}

impl Drop for Restore {
    fn drop(&mut self) {
        unsafe { libc::tcsetattr(self.0, libc::TCSAFLUSH, &self.1) };
    }
}

/// This program's terminal passes on every key, until this is dropped.
pub struct RawTerminal {
    _back: Restore,
    resized: libc::sigset_t,
}

impl RawTerminal {
    /// Before any thread starts: only the one below may hear of a new size.
    pub fn new() -> Result<RawTerminal> {
        let old = settings(0)?;
        let mut raw = old;
        // SAFETY: both are filled in by the calls.
        let resized = unsafe {
            let mut s: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut s);
            libc::sigaddset(&mut s, libc::SIGWINCH);
            libc::pthread_sigmask(libc::SIG_BLOCK, &s, std::ptr::null_mut());
            libc::cfmakeraw(&mut raw);
            s
        };
        Ok(RawTerminal { _back: Restore::to(0, old, raw), resized })
    }

    /// Columns and rows.
    pub fn size() -> (u16, u16) {
        // SAFETY: it is filled in when the call works.
        unsafe {
            let mut w: libc::winsize = std::mem::zeroed();
            match libc::ioctl(std::io::stdout().as_raw_fd(), libc::TIOCGWINSZ, &mut w) == 0 && w.ws_col > 0 {
                true => (w.ws_col, w.ws_row),
                false => (80, 24),
            }
        }
    }

    /// `each` is called on threads until it returns false.
    pub fn listen(&self, each: impl Fn(TerminalEvent) -> bool + Send + Sync + 'static) {
        let each = std::sync::Arc::new(each);
        let keys = each.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = std::io::stdin().read(&mut buf) {
                if n == 0 || !keys(TerminalEvent::Keys(&buf[..n])) {
                    break;
                }
            }
        });
        let resized = self.resized;
        std::thread::spawn(move || {
            let mut signal = 0;
            // SAFETY: the set is complete.
            while unsafe { libc::sigwait(&resized, &mut signal) } == 0 && each(TerminalEvent::Resized) {}
        });
    }

    /// Where the bytes for the screen go, whatever they are.
    pub fn output() -> Result<impl std::io::Write> {
        Ok(std::io::stdout().lock())
    }
}
