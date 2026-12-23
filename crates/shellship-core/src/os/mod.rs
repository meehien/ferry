//! What differs between the systems that ShellShip runs on. Everything else uses
//! the names in here, which each system has.

use std::path::{Path, PathBuf};

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::*;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

/// How [`create`] opens a file, to read and write it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// An error if it is there.
    New,
    /// What it had goes away.
    Empty,
    /// It is written at its end.
    Append,
    /// The content stays, and any part of it can be written.
    Keep,
}

/// What a terminal says while ShellShip shows a server's.
pub enum TerminalEvent<'a> {
    Keys(&'a [u8]),
    Resized,
}

/// The local time of a Unix time.
#[must_use]
pub fn local_time(secs: i64) -> Option<libc::tm> {
    zone();
    let t = libc::time_t::try_from(secs).ok()?;
    let mut tm = std::mem::MaybeUninit::<libc::tm>::uninit();
    // SAFETY: it reads `t`, and `tm` is only read when it has been filled in.
    unsafe {
        #[cfg(unix)]
        let ok = !libc::localtime_r(&t, tm.as_mut_ptr()).is_null();
        #[cfg(windows)]
        let ok = libc::localtime_s(tm.as_mut_ptr(), &t) == 0;
        ok.then(|| tm.assume_init())
    }
}

/// The Unix time of a local one. The month counts from 0, and a day may be
/// outside of it. Windows has no times before 1970: they are -1.
#[must_use]
pub fn unix_time(year: i32, month: i32, day: i32, [hour, minute, second]: [i32; 3]) -> i64 {
    zone();
    // SAFETY: all zero is a valid tm; mktime reads and corrects it.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        (tm.tm_year, tm.tm_mon, tm.tm_mday) = (year - 1900, month, day);
        (tm.tm_hour, tm.tm_min, tm.tm_sec, tm.tm_isdst) = (hour, minute, second, -1);
        i64::from(mktime(&mut tm))
    }
}

#[cfg(unix)]
use libc::{mktime, strftime};
#[cfg(windows)]
unsafe extern "C" {
    #[link_name = "_mktime64"]
    fn mktime(tm: *mut libc::tm) -> libc::time_t;
    fn strftime(to: *mut libc::c_char, size: usize, format: *const libc::c_char, tm: *const libc::tm) -> usize;
}

/// In the language of the process, which the front end sets.
#[must_use]
pub fn format_time(format: &str, tm: &libc::tm) -> String {
    let Ok(f) = std::ffi::CString::new(format) else { return String::new() };
    let mut buf = [0u8; 128];
    // SAFETY: the buffer's length is passed, and it writes at most that much.
    let n = unsafe { strftime(buf.as_mut_ptr().cast(), buf.len(), f.as_ptr(), tm) };
    String::from_utf8_lossy(&buf[..n]).into_owned()
}

/// The C library reads the time zone once.
fn zone() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    unsafe extern "C" {
        #[cfg_attr(windows, link_name = "_tzset")]
        fn tzset();
    }
    // SAFETY: it has no arguments.
    ONCE.call_once(|| unsafe { tzset() });
}

/// Do its file systems take “A” for “a”?
pub const FOLDS_CASE: bool = cfg!(any(windows, target_os = "macos"));

pub fn home() -> PathBuf {
    std::env::home_dir().filter(|h| !h.as_os_str().is_empty()).unwrap_or_else(root)
}

/// A folder of a variable that has to be an absolute path.
pub fn folder_of(variable: &str) -> Option<PathBuf> {
    std::env::var_os(variable).map(PathBuf::from).filter(|p| p.is_absolute())
}

/// `$XDG_CONFIG_HOME`, or the system's folder for settings.
pub fn config_dir() -> PathBuf {
    folder_of("XDG_CONFIG_HOME").unwrap_or_else(|| usual(".config"))
}

/// `$XDG_CACHE_HOME`, or the system's folder for what can be deleted.
pub fn cache_dir() -> PathBuf {
    folder_of("XDG_CACHE_HOME").unwrap_or_else(|| usual(".cache"))
}

/// `$XDG_DATA_HOME`, or the system's folder for a program's data.
pub fn data_dir() -> PathBuf {
    folder_of("XDG_DATA_HOME").unwrap_or_else(|| usual(".local/share"))
}

/// `$XDG_STATE_HOME`, or the system's folder for data of this computer alone.
pub fn state_dir() -> PathBuf {
    folder_of("XDG_STATE_HOME").unwrap_or_else(|| usual(".local/state"))
}

/// Where each system keeps what is in this folder of the home folder on Linux.
fn usual(linux: &str) -> PathBuf {
    if cfg!(windows) {
        let (variable, folder) = if linux == ".config" { ("APPDATA", "AppData/Roaming") } else { ("LOCALAPPDATA", "AppData/Local") };
        folder_of(variable).unwrap_or_else(|| home().join(folder))
    } else if cfg!(target_os = "macos") {
        home().join(if linux == ".cache" { "Library/Caches" } else { "Library/Application Support" })
    } else {
        home().join(linux)
    }
}

/// The path with its links and dots followed, as the user knows it.
pub fn real_path(path: &Path) -> std::io::Result<PathBuf> {
    let real = path.canonicalize()?;
    // Windows gives it in a form that few programs take.
    let plain = real.to_str().filter(|_| cfg!(windows)).and_then(|t| t.strip_prefix(r"\\?\")).map(|t| match t.strip_prefix(r"UNC\") {
        Some(t) => PathBuf::from(format!(r"\\{t}")),
        None => PathBuf::from(t),
    });
    Ok(plain.unwrap_or(real))
}
