//! Windows.

use std::borrow::Cow;
use std::ffi::{OsStr, OsString, c_void};
use std::fs::{File, Metadata, OpenOptions};
use std::io::{Error, ErrorKind, Result};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::{MetadataExt as _, OpenOptionsExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::Authorization::*;
use windows_sys::Win32::Security::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Console::*;
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
use windows_sys::Win32::System::Pipes::WaitNamedPipeW;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::System::WindowsProgramming::{DRIVE_FIXED, DRIVE_REMOVABLE, GetComputerNameW, GetUserNameW};
use windows_sys::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, SHGetKnownFolderPath};
use windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW;

use super::{How, TerminalEvent};

pub(super) fn root() -> PathBuf {
    std::env::var_os("SystemDrive").map_or("C:\\".into(), |d| PathBuf::from(d).join("\\"))
}

/// A text for the system. Long paths get the prefix that they need.
fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

fn wide_path(path: &Path) -> Result<Vec<u16>> {
    let full = std::path::absolute(path)?;
    let text = full.as_os_str();
    if text.len() < 240 || text.to_string_lossy().starts_with(r"\\?\") {
        return Ok(wide(text));
    }
    let long = match text.to_string_lossy().strip_prefix(r"\\") {
        Some(_) => [r"\\?\UNC\".encode_utf16().collect::<Vec<_>>(), text.encode_wide().skip(2).collect()].concat(),
        None => [r"\\?\".encode_utf16().collect::<Vec<_>>(), text.encode_wide().collect()].concat(),
    };
    Ok(long.into_iter().chain([0]).collect())
}

fn check(ok: i32) -> Result<()> {
    if ok == 0 { Err(Error::last_os_error()) } else { Ok(()) }
}

pub fn system_program(name: &str) -> PathBuf {
    let windows = std::env::var_os("SystemRoot").map_or_else(|| root().join("Windows"), PathBuf::from);
    windows.join("System32").join(name)
}

// ---- the user and the computer ------------------------------------------------------

/// Windows has no such numbers.
pub fn uid() -> u32 {
    0
}

fn name(get: impl Fn(*mut u16, *mut u32) -> i32) -> Option<String> {
    let mut buf = [0u16; 512];
    let mut n = buf.len() as u32;
    (get(buf.as_mut_ptr(), &mut n) != 0).then(|| String::from_utf16_lossy(&buf[..buf.iter().position(|c| *c == 0).unwrap_or(0)]))
}

pub fn user_name() -> String {
    // SAFETY: they write at most the length that is passed, here and below.
    name(|b, n| unsafe { GetUserNameW(b, n) }).unwrap_or_else(|| "user".into())
}

pub fn computer_name() -> String {
    name(|b, n| unsafe { GetComputerNameW(b, n) }).unwrap_or_else(|| "localhost".into())
}

/// The folder of OpenSSH's settings for all users.
pub fn ssh_for_all() -> PathBuf {
    super::folder_of("ProgramData").unwrap_or_else(|| root().join("ProgramData")).join("ssh")
}

fn has_window(name: &str) -> bool {
    let name = wide(name.as_ref());
    // SAFETY: only reads the name.
    unsafe { !FindWindowW(name.as_ptr(), name.as_ptr()).is_null() }
}

const OPENSSH_AGENT: &str = r"\\.\pipe\openssh-ssh-agent";
/// In place of a pipe's name: PuTTY's agent, which has none.
const PAGEANT: &str = "Pageant";

/// The user's ssh-agent: the one of the environment, OpenSSH's or PuTTY's.
pub fn usual_agent() -> Option<PathBuf> {
    let set = std::env::var_os("SSH_AUTH_SOCK").filter(|s| !s.is_empty()).map(PathBuf::from);
    set.or_else(|| Some(PathBuf::from(OPENSSH_AGENT)).filter(|p| is_open(p))).or_else(|| has_window(PAGEANT).then(|| PAGEANT.into()))
}

// ---- who can open what ------------------------------------------------------------------

/// The number of the user that runs this program.
fn user() -> PSID {
    static USER: OnceLock<Vec<u64>> = OnceLock::new();
    let info = USER.get_or_init(|| {
        let mut buf = vec![0u64; 32];
        // SAFETY: the buffer is large enough for any user, and aligned.
        unsafe {
            let mut token = null_mut();
            let mut n = 0;
            let ok = OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) != 0
                && GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), 256, &mut n) != 0;
            assert!(ok, "Windows does not say who the user is");
            CloseHandle(token);
        }
        buf
    });
    // SAFETY: it was filled in above and stays.
    unsafe { (*info.as_ptr().cast::<TOKEN_USER>()).User.Sid }
}

/// The user's number as text.
fn user_text() -> &'static str {
    static TEXT: OnceLock<String> = OnceLock::new();
    TEXT.get_or_init(|| {
        let mut p = null_mut();
        // SAFETY: the system allocates the text, which ends with 0.
        unsafe {
            assert!(ConvertSidToStringSidW(user(), &mut p) != 0, "Windows does not say who the user is");
            let n = (0..).take_while(|i| *p.add(*i) != 0).count();
            let text = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
            LocalFree(p.cast());
            text
        }
    })
}

/// What a file or pipe of the user's own has: only the user, the system and its
/// administrators can open it, and nothing comes from the folder.
struct Private(SECURITY_ATTRIBUTES);
// SAFETY: it is only read once it is made.
unsafe impl Send for Private {}
unsafe impl Sync for Private {}

fn private() -> &'static Private {
    static PRIVATE: OnceLock<Private> = OnceLock::new();
    PRIVATE.get_or_init(|| {
        let text = format!("D:P(A;OICI;FA;;;{})(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)", user_text());
        let mut d = null_mut();
        // SAFETY: the system allocates the result, which stays.
        let ok = unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(wide(text.as_ref()).as_ptr(), SDDL_REVISION_1, &mut d, null_mut()) };
        assert!(ok != 0, "{}", Error::last_os_error());
        Private(SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: d, bInheritHandle: 0 })
    })
}

/// Owner and access list of a file.
struct Access {
    descriptor: PSECURITY_DESCRIPTOR,
    owner: PSID,
    list: *mut ACL,
}

impl Drop for Access {
    fn drop(&mut self) {
        // SAFETY: the system allocated it.
        unsafe { LocalFree(self.descriptor) };
    }
}

impl Access {
    fn of(path: &Path) -> Option<Access> {
        let path = wide_path(path).ok()?;
        let mut a = Access { descriptor: null_mut(), owner: null_mut(), list: null_mut() };
        // SAFETY: the two others point into the descriptor.
        let r = unsafe {
            GetNamedSecurityInfoW(path.as_ptr(), SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION, &mut a.owner, null_mut(), &mut a.list, null_mut(), &mut a.descriptor)
        };
        (r == 0).then_some(a)
    }

    /// A file system without access lists, as on most USB sticks.
    fn is_open_to_all(&self) -> bool {
        // SAFETY: the number is valid while the descriptor is.
        self.owner.is_null() || unsafe { IsWellKnownSid(self.owner, WinWorldSid) } != 0
    }

    /// The user, or who can do everything anyway.
    fn trusted(sid: PSID) -> bool {
        // SAFETY: as above.
        unsafe {
            EqualSid(sid, user()) != 0 || [WinLocalSystemSid, WinBuiltinAdministratorsSid, WinCreatorOwnerRightsSid].iter().any(|k| IsWellKnownSid(sid, *k) != 0)
        }
    }

    /// Does anybody else have one of these rights?
    fn others_have(&self, rights: u32) -> bool {
        if self.is_open_to_all() {
            return false;
        }
        if self.list.is_null() {
            return true;
        }
        // SAFETY: the list has as many entries as it says, and each begins with its header.
        unsafe {
            (0..u32::from((*self.list).AceCount)).any(|i| {
                let mut p: *mut c_void = null_mut();
                if GetAce(self.list, i, &mut p) == 0 {
                    return true;
                }
                let header = &*p.cast::<ACE_HEADER>();
                if header.AceType != 0 || u32::from(header.AceFlags) & INHERIT_ONLY_ACE != 0 {
                    return false;
                }
                let ace = p.cast::<ACCESS_ALLOWED_ACE>();
                (*ace).Mask & rights != 0 && !Access::trusted((&raw mut (*ace).SidStart).cast())
            })
        }
    }
}

/// Does it belong to this user? What an administrator's programs make belongs
/// to all administrators.
pub fn is_mine(path: &Path, _: &Metadata) -> bool {
    // SAFETY: the number is valid while `a` is.
    Access::of(path).is_some_and(|a| a.is_open_to_all() || unsafe { EqualSid(a.owner, user()) != 0 || IsWellKnownSid(a.owner, WinBuiltinAdministratorsSid) != 0 })
}

/// Can others change it, so that ssh does not trust it?
pub fn others_write(path: &Path) -> bool {
    let rights = FILE_WRITE_DATA | FILE_APPEND_DATA | DELETE | WRITE_DAC | WRITE_OWNER | GENERIC_WRITE | GENERIC_ALL;
    Access::of(path).is_some_and(|a| a.others_have(rights) || !(a.is_open_to_all() || Access::trusted(a.owner)))
}

/// Is a private key of this user open for others?
pub fn others_read(path: &Path) -> bool {
    Access::of(path).is_some_and(|a| a.others_have(FILE_READ_DATA | GENERIC_READ | GENERIC_ALL))
}

/// Only for this user, if it is more open.
pub fn close_to_others(path: &Path) -> Result<()> {
    if !others_read(path) && !others_write(path) {
        return Ok(());
    }
    let (mut there, mut standard, mut list) = (0, 0, null_mut());
    // SAFETY: the list points into the descriptor, which stays.
    unsafe {
        check(GetSecurityDescriptorDacl(private().0.lpSecurityDescriptor, &mut there, &mut list, &mut standard))?;
        set_list(path, list, true)
    }
}

/// # Safety
/// `list` is valid.
unsafe fn set_list(path: &Path, list: *const ACL, protected: bool) -> Result<()> {
    let inherit = if protected { PROTECTED_DACL_SECURITY_INFORMATION } else { UNPROTECTED_DACL_SECURITY_INFORMATION };
    match unsafe { SetNamedSecurityInfoW(wide_path(path)?.as_ptr(), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION | inherit, null_mut(), null_mut(), list, null()) } {
        0 => Ok(()),
        e => Err(Error::from_raw_os_error(e as i32)),
    }
}

// ---- files --------------------------------------------------------------------------

/// What Linux knows of a file, as far as Windows has it.
pub trait MetadataExt {
    /// A new file on a server gets these permissions.
    fn mode(&self) -> u32;
    fn uid(&self) -> u32;
    fn gid(&self) -> u32;
    fn blocks(&self) -> u64;
    fn mtime(&self) -> i64;
    fn mtime_nsec(&self) -> i64;
}

impl MetadataExt for Metadata {
    fn mode(&self) -> u32 {
        let write = if self.permissions().readonly() { 0 } else { 0o200 };
        match () {
            _ if self.is_symlink() => 0o120777,
            _ if self.is_dir() => 0o040755,
            _ => 0o100444 | write,
        }
    }
    fn uid(&self) -> u32 {
        0
    }
    fn gid(&self) -> u32 {
        0
    }
    fn blocks(&self) -> u64 {
        self.len().div_ceil(512)
    }
    fn mtime(&self) -> i64 {
        (self.last_write_time() as i64).div_euclid(10_000_000) - 11_644_473_600
    }
    fn mtime_nsec(&self) -> i64 {
        (self.last_write_time() as i64).rem_euclid(10_000_000) * 100
    }
}

/// Reads and writes at a place in the file, for several at the same time.
pub trait FileExt {
    fn read_exact_at(&self, buf: &mut [u8], at: u64) -> Result<()>;
    fn write_all_at(&self, buf: &[u8], at: u64) -> Result<()>;
}

impl FileExt for File {
    fn read_exact_at(&self, mut buf: &mut [u8], mut at: u64) -> Result<()> {
        while !buf.is_empty() {
            match std::os::windows::fs::FileExt::seek_read(self, buf, at) {
                Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
                Ok(n) => (buf, at) = (&mut buf[n..], at + n as u64),
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    fn write_all_at(&self, mut buf: &[u8], mut at: u64) -> Result<()> {
        while !buf.is_empty() {
            match std::os::windows::fs::FileExt::seek_write(self, buf, at) {
                Ok(0) => return Err(ErrorKind::WriteZero.into()),
                Ok(n) => (buf, at) = (&buf[n..], at + n as u64),
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}

/// Programs from the Store are links that no other program can follow.
pub fn is_program(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|m| !m.is_dir())
}

fn info(file: &File) -> Option<BY_HANDLE_FILE_INFORMATION> {
    // SAFETY: it is filled in when the call works.
    unsafe {
        let mut i: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
        (GetFileInformationByHandle(file.as_raw_handle(), &mut i) != 0).then_some(i)
    }
}

/// The sign for hidden files.
pub fn is_hidden(m: &Metadata) -> bool {
    m.file_attributes() & FILE_ATTRIBUTE_HIDDEN != 0
}

/// Further names of a file.
pub fn names(path: &Path, _: &Metadata) -> u64 {
    File::open(path).ok().and_then(|f| info(&f)).map_or(1, |i| i.nNumberOfLinks.into())
}

fn number(file: &File) -> Option<(u32, u32, u32)> {
    info(file).map(|i| (i.dwVolumeSerialNumber, i.nFileIndexHigh, i.nFileIndexLow))
}

/// Do both paths lead to one file?
pub fn same_file(a: &Path, b: &Path) -> bool {
    let of = |p: &Path| OpenOptions::new().access_mode(0).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(p).ok();
    // Both are open while the numbers are compared, so that none is used again.
    match (of(a), of(b)) {
        (Some(a), Some(b)) => number(&a).is_some_and(|a| Some(a) == number(&b)),
        _ => false,
    }
}

/// Is the open file still the one that has this path?
pub fn is_at(file: &File, path: &Path) -> bool {
    let now = OpenOptions::new().access_mode(0).open(path).ok();
    number(file).is_some_and(|f| Some(f) == now.and_then(|n| number(&n)))
}

/// Bytes that this user can still store in the folder.
pub fn free_space(folder: &Path) -> Option<u64> {
    let folder = wide_path(folder).ok()?;
    let mut free = 0;
    // SAFETY: the path ends with 0, and the other places may be left out.
    (unsafe { GetDiskFreeSpaceExW(folder.as_ptr(), &mut free, null_mut(), null_mut()) } != 0).then_some(free)
}

/// The user's tags of a file, in a stream of their own beside its content.
pub mod tags {
    use super::*;

    const NAME: &str = ":shellship.tags";
    /// From when ShellShip was called ShellShip.
    const OLD: &str = ":shellship.tags";

    fn place(path: &Path, name: &str) -> PathBuf {
        let mut p = path.as_os_str().to_owned();
        p.push(name);
        p.into()
    }

    fn remove(path: &Path, name: &str) -> Result<()> {
        std::fs::remove_file(place(path, name)).or_else(|e| if e.kind() == ErrorKind::NotFound { Ok(()) } else { Err(e) })
    }

    /// Is this stream, as Windows names it, one of tags?
    pub(super) fn is_stream(name: &str) -> bool {
        [NAME, OLD].iter().any(|n| name.strip_suffix(":$DATA") == Some(n))
    }

    pub fn read(path: &Path) -> String {
        std::fs::read_to_string(place(path, NAME)).or_else(|_| std::fs::read_to_string(place(path, OLD))).unwrap_or_default()
    }

    pub fn write(path: &Path, tags: &str) -> Result<()> {
        // The file does not look like a changed one.
        let time = path.metadata()?.modified()?;
        match tags.is_empty() {
            true => remove(path, NAME),
            false => std::fs::write(place(path, NAME), tags),
        }?;
        remove(path, OLD)?;
        let _ = set_folder_time(path, time);
        Ok(())
    }
}

/// NTFS writes names in their order by itself.
pub fn sync_folder(_: &Path) -> Result<()> {
    Ok(())
}

pub fn set_folder_time(folder: &Path, time: std::time::SystemTime) -> Result<()> {
    OpenOptions::new().access_mode(FILE_WRITE_ATTRIBUTES).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(folder)?.set_modified(time)
}

/// The folder DESKTOP, DOCUMENTS or DOWNLOAD. The user can move them.
pub fn user_folder(name: &str) -> Option<PathBuf> {
    let id = match name {
        "DESKTOP" => &FOLDERID_Desktop,
        "DOCUMENTS" => &FOLDERID_Documents,
        "DOWNLOAD" => &FOLDERID_Downloads,
        _ => return None,
    };
    let mut path = null_mut();
    // SAFETY: the text ends with 0, and is freed after it has been copied.
    unsafe {
        let ok = SHGetKnownFolderPath(id, 0, null_mut(), &mut path) == 0;
        let found = ok.then(|| {
            let n = (0..).take_while(|i| *path.add(*i) != 0).count();
            PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(path, n)))
        });
        CoTaskMemFree(path.cast());
        found
    }
}

/// The letters of the drives, with their names.
pub fn drives() -> Vec<(PathBuf, String)> {
    // SAFETY: it has no arguments.
    let all = unsafe { GetLogicalDrives() };
    (0..26).filter(|i| all & (1 << i) != 0).map(|i| {
        let root = format!("{}:\\", char::from(b'A' + i));
        let mut name = [0u16; 261];
        // SAFETY: it writes at most the length that is passed. A drive without a disk has no name.
        let ok = unsafe {
            GetDriveTypeW(wide(root.as_ref()).as_ptr()) == DRIVE_FIXED
                && GetVolumeInformationW(wide(root.as_ref()).as_ptr(), name.as_mut_ptr(), 261, null_mut(), null_mut(), null_mut(), null_mut(), 0) != 0
        };
        let end = name.iter().position(|c| *c == 0).filter(|_| ok).unwrap_or(0);
        (root.into(), String::from_utf16_lossy(&name[..end]))
    }).collect()
}

/// Is it on a stick or a card?
pub fn is_removable(path: &Path) -> bool {
    let root: PathBuf = path.components().take(2).collect();
    // SAFETY: the text ends with 0.
    unsafe { GetDriveTypeW(wide(root.as_ref()).as_ptr()) == DRIVE_REMOVABLE }
}

/// Make a file, or open the one that is there. A new one with a mode only for
/// the user is private; the others are as open as their folder.
pub fn create(path: &Path, how: How, mode: u32) -> Result<File> {
    let (access, what) = match how {
        How::New => (GENERIC_READ | GENERIC_WRITE | WRITE_DAC, CREATE_NEW),
        How::Empty | How::Keep => (GENERIC_READ | GENERIC_WRITE, OPEN_ALWAYS),
        How::Append => (FILE_GENERIC_READ | FILE_GENERIC_WRITE & !FILE_WRITE_DATA, OPEN_ALWAYS),
    };
    let security: *const SECURITY_ATTRIBUTES = if mode & 0o077 == 0 { &private().0 } else { null() };
    // SAFETY: the new handle belongs to the file alone.
    let file = unsafe {
        let h = CreateFileW(wide_path(path)?.as_ptr(), access, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, security, what, FILE_ATTRIBUTE_NORMAL, null_mut());
        if h == INVALID_HANDLE_VALUE {
            return Err(Error::last_os_error());
        }
        File::from_raw_handle(h)
    };
    if how == How::Empty {
        file.set_len(0)?;
    }
    Ok(file)
}

/// Open a file. A link is an error.
pub fn open_no_link(options: &mut OpenOptions, path: &Path) -> Result<File> {
    let f = options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(path)?;
    if f.metadata()?.is_symlink() { Err(ErrorKind::InvalidInput.into()) } else { Ok(f) }
}

/// A new folder that only this user can open.
pub fn make_private_dir(path: &Path) -> Result<()> {
    // SAFETY: both arguments are valid during the call.
    check(unsafe { CreateDirectoryW(wide_path(path)?.as_ptr(), &private().0) })
}

/// The same, with the folders that it is in.
pub fn make_private_dirs(path: &Path) -> Result<()> {
    if path.is_dir() {
        return Ok(());
    }
    if let Some(p) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        make_private_dirs(p)?;
    }
    make_private_dir(path)
}

pub fn set_mode(_: &Path, _: u32) -> Result<()> {
    Err(Error::new(ErrorKind::Unsupported, "files on Windows have no such permissions"))
}

/// What a server says of its permissions means nothing here.
pub fn set_file_mode(_: &File, _: u32) -> Result<()> {
    Ok(())
}

pub fn set_owner(_: &Path, _: Option<u32>, _: Option<u32>, _: bool) -> Result<()> {
    Err(Error::new(ErrorKind::Unsupported, "files on Windows have no such owner"))
}

/// Make the link `at`, which leads to `target`.
pub fn make_link(target: &Path, at: &Path) -> Result<()> {
    let target = PathBuf::from(target.to_string_lossy().replace('/', "\\"));
    let folder = at.parent().is_some_and(|p| p.join(&target).is_dir());
    let made = if folder { std::os::windows::fs::symlink_dir(&target, at) } else { std::os::windows::fs::symlink_file(&target, at) };
    made.map_err(|e| match e.raw_os_error() {
        Some(e) if e == ERROR_PRIVILEGE_NOT_HELD as i32 => Error::new(ErrorKind::PermissionDenied, "Windows lets a program make links only in its Developer Mode"),
        _ => e,
    })
}

/// Give the new file the access list and attributes of the old one, whose
/// place it takes. False when that is not possible, or when more would get lost.
pub fn take_over(file: &File, old: &Path, m: &Metadata) -> bool {
    let Some(path) = path_of(file) else { return false };
    let kept = m.file_attributes() & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM | FILE_ATTRIBUTE_NOT_CONTENT_INDEXED);
    let encrypted = m.file_attributes() & (FILE_ATTRIBUTE_ENCRYPTED | FILE_ATTRIBUTE_COMPRESSED) != 0;
    if encrypted || m.permissions().readonly() || has_streams(old) {
        return false;
    }
    let tags = tags::read(old);
    if !tags.is_empty() && tags::write(&path, &tags).is_err() {
        return false;
    }
    if kept != 0 {
        // SAFETY: only reads the path.
        let set = wide_path(&path).is_ok_and(|p| unsafe { SetFileAttributesW(p.as_ptr(), kept) } != 0);
        if !set {
            return false;
        }
    }
    let Some(access) = Access::of(old) else { return false };
    if access.is_open_to_all() {
        return true;
    }
    let (mut control, mut revision) = (0, 0);
    // SAFETY: the list points into the descriptor, which `access` keeps.
    unsafe {
        GetSecurityDescriptorControl(access.descriptor, &mut control, &mut revision) != 0 && set_list(&path, access.list, control & SE_DACL_PROTECTED != 0).is_ok()
    }
}

fn path_of(file: &File) -> Option<PathBuf> {
    let mut buf = vec![0u16; 32 * 1024];
    // SAFETY: it writes at most the length that is passed.
    let n = unsafe { GetFinalPathNameByHandleW(file.as_raw_handle(), buf.as_mut_ptr(), buf.len() as u32, FILE_NAME_NORMALIZED) } as usize;
    (n > 0 && n < buf.len()).then(|| OsString::from_wide(&buf[..n]).into())
}

/// Has it more than its content? The mark of a download does not count, as the
/// content is new.
fn has_streams(path: &Path) -> bool {
    let Ok(path) = wide_path(path) else { return true };
    // SAFETY: the data is filled in when a call works.
    unsafe {
        let mut d: WIN32_FIND_STREAM_DATA = std::mem::zeroed();
        let h = FindFirstStreamW(path.as_ptr(), FindStreamInfoStandard, (&raw mut d).cast(), 0);
        if h == INVALID_HANDLE_VALUE {
            // Not every file system has them.
            return false;
        }
        let more = loop {
            let name = String::from_utf16_lossy(&d.cStreamName);
            let name = name.trim_end_matches('\0');
            if name != "::$DATA" && !name.eq_ignore_ascii_case(":Zone.Identifier:$DATA") && !tags::is_stream(name) {
                break true;
            }
            d.cStreamName.fill(0);
            if FindNextStreamW(h, (&raw mut d).cast()) == 0 {
                break false;
            }
        };
        FindClose(h);
        more
    }
}

// ---- programs -----------------------------------------------------------------------

/// Bytes for the command line of a program.
pub fn argument(bytes: &[u8]) -> Cow<'_, OsStr> {
    match String::from_utf8_lossy(bytes) {
        Cow::Borrowed(s) => Cow::Borrowed(s.as_ref()),
        Cow::Owned(s) => Cow::Owned(s.into()),
    }
}

/// `command`, as the user writes it for this system.
pub fn shell(command: &str) -> std::process::Command {
    let mut c = std::process::Command::new(system_program("cmd.exe"));
    // It takes the first and the last quote away and leaves all others.
    c.raw_arg("/d /s /c \"").raw_arg(command).raw_arg("\"");
    quiet(&mut c);
    c
}

/// See [`end_group`].
pub fn own_group(c: &mut std::process::Command) {
    quiet(c);
}

/// End a program and what it started.
pub fn end_group(leader: u32) {
    if leader == 0 {
        return;
    }
    let mut all = Vec::new();
    // SAFETY: the entry has its size, and is filled in when a call works.
    unsafe {
        let s = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if s != INVALID_HANDLE_VALUE {
            let mut e: PROCESSENTRY32W = std::mem::zeroed();
            e.dwSize = size_of::<PROCESSENTRY32W>() as u32;
            let mut more = Process32FirstW(s, &mut e);
            while more != 0 {
                all.push((e.th32ProcessID, e.th32ParentProcessID));
                more = Process32NextW(s, &mut e);
            }
            CloseHandle(s);
        }
    }
    let mut ends = vec![leader];
    let mut i = 0;
    while let Some(parent) = ends.get(i).copied() {
        let children: Vec<u32> = all.iter().filter(|(p, of)| *of == parent && !ends.contains(p)).map(|(p, _)| *p).collect();
        ends.extend(children);
        i += 1;
    }
    for p in ends {
        // SAFETY: the handle is used here alone.
        unsafe {
            let h = OpenProcess(PROCESS_TERMINATE, 0, p);
            if !h.is_null() {
                TerminateProcess(h, 1);
                CloseHandle(h);
            }
        }
    }
}

/// It shows no window of its own.
pub fn quiet(c: &mut std::process::Command) {
    c.creation_flags(CREATE_NO_WINDOW);
}

// ---- connections between programs on this computer ------------------------------------

/// The pipe with this name. No other user's program can have it: see [`listen`].
pub fn socket(_: &Path, name: &str) -> PathBuf {
    format!(r"\\.\pipe\shellship-{}-{name}", user_text()).into()
}

pub struct Listener {
    path: PathBuf,
    /// Waits for the next client.
    next: Option<NamedPipeServer>,
}

fn pipe(path: &Path, first: bool) -> Result<NamedPipeServer> {
    let private: *const SECURITY_ATTRIBUTES = &private().0;
    // SAFETY: the attributes are valid and stay.
    unsafe { ServerOptions::new().first_pipe_instance(first).create_with_security_attributes_raw(path, private.cast_mut().cast()) }
}

/// Listen there, or an error if somebody does.
pub fn listen(path: &Path) -> Result<Listener> {
    Ok(Listener { path: path.into(), next: Some(pipe(path, true)?) })
}

pub async fn accept(l: &mut Listener) -> Result<Stream> {
    loop {
        if l.next.is_none() {
            l.next = Some(pipe(&l.path, false)?);
        }
        // It stays where it is if this future is dropped.
        let r = match &l.next {
            Some(p) => p.connect().await,
            None => continue,
        };
        // The next one waits before this one is served, so that there is always one.
        let next = pipe(&l.path, false);
        let this = std::mem::replace(&mut l.next, next.ok());
        if let (Ok(()), Some(p)) = (r, this) {
            return Ok(Stream::Server(p));
        }
    }
}

/// One side of a pipe, or PuTTY's agent.
pub enum Stream {
    Server(NamedPipeServer),
    Client(NamedPipeClient),
    Pageant(pageant::PageantStream),
}

macro_rules! each {
    ($s:expr, $p:ident => $e:expr) => {
        match $s.get_mut() {
            Stream::Server($p) => $e,
            Stream::Client($p) => $e,
            Stream::Pageant($p) => $e,
        }
    };
}

impl AsyncRead for Stream {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<Result<()>> {
        match each!(self, p => Pin::new(p).poll_read(cx, buf)) {
            // The other side is done.
            Poll::Ready(Err(e)) if e.kind() == ErrorKind::BrokenPipe => Poll::Ready(Ok(())),
            r => r,
        }
    }
}

impl AsyncWrite for Stream {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<Result<usize>> {
        each!(self, p => Pin::new(p).poll_write(cx, buf))
    }
    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<()>> {
        each!(self, p => Pin::new(p).poll_flush(cx))
    }
    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<()>> {
        each!(self, p => Pin::new(p).poll_shutdown(cx))
    }
}

pub async fn connect(path: &Path) -> Result<Stream> {
    if path.as_os_str() == PAGEANT {
        return pageant::PageantStream::new().await.map(Stream::Pageant).map_err(Error::other);
    }
    loop {
        match ClientOptions::new().open(path) {
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
                let p = wide(path.as_os_str());
                // Until its program waits for the next one.
                // SAFETY: only reads the name.
                tokio::task::spawn_blocking(move || check(unsafe { WaitNamedPipeW(p.as_ptr(), 10_000) })).await??;
            }
            r => return r.map(Stream::Client),
        }
    }
}

/// Does somebody listen there?
pub fn is_open(path: &Path) -> bool {
    // SAFETY: only reads the name.
    unsafe { WaitNamedPipeW(wide(path.as_os_str()).as_ptr(), 1) != 0 || GetLastError() == ERROR_SEM_TIMEOUT }
}

/// A pipe ends with its program.
pub fn remove_socket(_: &Path) {}

/// Is a program of this user on the other side? No other can open the pipe.
pub fn same_user(_: &Stream) -> bool {
    true
}

// ---- the terminal -------------------------------------------------------------------

/// Is there a screen for a program with windows?
pub fn has_display(_: impl Fn(&str) -> Option<String>) -> bool {
    true
}

fn console(name: &str) -> Result<File> {
    File::options().read(true).write(true).open(name)
}

fn mode_of(f: &File) -> Result<u32> {
    let mut m = 0;
    // SAFETY: it is filled in when the call works.
    check(unsafe { GetConsoleMode(f.as_raw_handle(), &mut m) }).map(|()| m)
}

/// Puts the console's settings back, also when reading fails.
struct Restore(File, u32);

impl Restore {
    fn to(f: File, mode: impl Fn(u32) -> u32) -> Result<Restore> {
        let old = mode_of(&f)?;
        // SAFETY: only sets the mode, here and below.
        check(unsafe { SetConsoleMode(f.as_raw_handle(), mode(old)) })?;
        Ok(Restore(f, old))
    }
}

impl Drop for Restore {
    fn drop(&mut self) {
        unsafe { SetConsoleMode(self.0.as_raw_handle(), self.1) };
    }
}

/// The console that the program runs in, whatever its input and output are.
pub struct Tty(File, File);

impl Tty {
    pub fn open() -> Option<Tty> {
        Some(Tty(console("CONIN$").ok()?, console("CONOUT$").ok()?))
    }

    /// None: the input ended.
    pub fn ask(self, prompt: &str, echo: bool) -> Result<Option<zeroize::Zeroizing<String>>> {
        let Tty(input, output) = self;
        let write = |text: &str| {
            let text: Vec<u16> = text.encode_utf16().collect();
            // SAFETY: it reads the length that is passed.
            check(unsafe { WriteConsoleW(output.as_raw_handle(), text.as_ptr(), text.len() as u32, null_mut(), null()) })
        };
        let lines = ENABLE_LINE_INPUT | ENABLE_PROCESSED_INPUT;
        let input = Restore::to(input, |_| if echo { lines | ENABLE_ECHO_INPUT } else { lines })?;
        write(prompt)?;
        let mut line = zeroize::Zeroizing::new(Vec::<u16>::with_capacity(256));
        let mut buf = zeroize::Zeroizing::new([0u16; 256]);
        while !line.contains(&10) {
            let mut n = 0;
            // SAFETY: it writes at most the length that is passed.
            check(unsafe { ReadConsoleW(input.0.as_raw_handle(), buf.as_mut_ptr().cast(), buf.len() as u32, &mut n, null()) })?;
            if n == 0 {
                break;
            }
            line.extend(&buf[..n as usize]);
        }
        if !echo {
            write("\r\n")?;
        }
        let text = zeroize::Zeroizing::new(String::from_utf16_lossy(&line));
        // Ctrl+Z at the start of a line is the end.
        Ok((!text.is_empty() && !text.starts_with('\u{1a}')).then(|| zeroize::Zeroizing::new(text.trim_end_matches(['\r', '\n']).to_string())))
    }
}

/// This program's console passes on every key, until this is dropped.
pub struct RawTerminal {
    _input: Restore,
    _output: Restore,
    code_page: u32,
}

impl RawTerminal {
    pub fn new() -> Result<RawTerminal> {
        let input = Restore::to(console("CONIN$")?, |_| ENABLE_VIRTUAL_TERMINAL_INPUT | ENABLE_WINDOW_INPUT)?;
        let output = Restore::to(console("CONOUT$")?, |m| m | ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING | DISABLE_NEWLINE_AUTO_RETURN)?;
        // SAFETY: only settings of the console.
        let code_page = unsafe {
            let old = GetConsoleOutputCP();
            SetConsoleOutputCP(65001);
            old
        };
        Ok(RawTerminal { _input: input, _output: output, code_page })
    }

    /// Columns and rows.
    pub fn size() -> (u16, u16) {
        let info = console("CONOUT$").and_then(|f| {
            // SAFETY: it is filled in when the call works.
            unsafe {
                let mut i: CONSOLE_SCREEN_BUFFER_INFO = std::mem::zeroed();
                check(GetConsoleScreenBufferInfo(f.as_raw_handle(), &mut i)).map(|()| i.srWindow)
            }
        });
        info.map_or((80, 24), |w| ((w.Right - w.Left + 1).max(1) as u16, (w.Bottom - w.Top + 1).max(1) as u16))
    }

    /// `each` is called on a thread until it returns false.
    pub fn listen(&self, each: impl Fn(TerminalEvent) -> bool + Send + Sync + 'static) {
        std::thread::spawn(move || {
            let Ok(input) = console("CONIN$") else { return };
            // SAFETY: a record without content is valid.
            let mut records: [INPUT_RECORD; 256] = unsafe { std::mem::zeroed() };
            // Half of a character that needs two.
            let mut half = Vec::new();
            loop {
                let mut n = 0;
                // SAFETY: it writes at most the length that is passed.
                if unsafe { ReadConsoleInputW(input.as_raw_handle(), records.as_mut_ptr(), records.len() as u32, &mut n) } == 0 {
                    return;
                }
                let mut units = std::mem::take(&mut half);
                let mut resized = false;
                for r in &records[..n as usize] {
                    // SAFETY: the type says which one it is.
                    match u32::from(r.EventType) {
                        KEY_EVENT => {
                            let k = unsafe { r.Event.KeyEvent };
                            let c = unsafe { k.uChar.UnicodeChar };
                            // A character from Alt and digits comes when Alt is let go.
                            if c != 0 && (k.bKeyDown != 0 || k.wVirtualKeyCode == 0x12) {
                                units.extend(std::iter::repeat_n(c, k.wRepeatCount.max(1).into()));
                            }
                        }
                        WINDOW_BUFFER_SIZE_EVENT => resized = true,
                        _ => {}
                    }
                }
                if units.last().is_some_and(|c| (0xd800..0xdc00).contains(c)) {
                    half.extend(units.pop());
                }
                if resized && !each(TerminalEvent::Resized) || !units.is_empty() && !each(TerminalEvent::Keys(String::from_utf16_lossy(&units).as_bytes())) {
                    return;
                }
            }
        });
    }

    /// Where the bytes for the screen go, whatever they are.
    pub fn output() -> Result<impl std::io::Write> {
        console("CONOUT$")
    }
}

impl Drop for RawTerminal {
    fn drop(&mut self) {
        // SAFETY: only a setting of the console.
        unsafe { SetConsoleOutputCP(self.code_page) };
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};

    use super::super::{local_time, unix_time};
    use super::*;

    fn folder() -> PathBuf {
        crate::private::new_temp_dir("shellship-os").unwrap()
    }

    #[test]
    fn files() {
        let dir = folder();
        let (a, b, c) = (dir.join("a"), dir.join("b"), dir.join("c"));
        assert!(!others_read(&dir) && !others_write(&dir) && is_mine(&dir, &dir.metadata().unwrap()));
        create(&a, How::New, 0o600).unwrap().write_all(b"one").unwrap();
        assert!(create(&a, How::New, 0o600).is_err());
        assert!(!others_read(&a) && !others_write(&a) && is_mine(&a, &a.metadata().unwrap()));
        create(&a, How::Append, 0o600).unwrap().write_all(b"two").unwrap();
        assert_eq!(std::fs::read(&a).unwrap(), b"onetwo");
        std::fs::hard_link(&a, &b).unwrap();
        std::fs::write(&c, "").unwrap();
        assert!(same_file(&a, &b) && !same_file(&a, &c) && same_file(&dir, &dir.join(".")));
        assert_eq!((names(&a, &a.metadata().unwrap()), names(&c, &c.metadata().unwrap())), (2, 1));
        let open = File::open(&a).unwrap();
        assert!(is_at(&open, &b) && !is_at(&open, &c) && !is_at(&open, &dir.join("gone")));
        drop(open);
        assert!(create(&a, How::Empty, 0o600).unwrap().metadata().unwrap().len() == 0);
        assert!(free_space(&dir).unwrap() > 0 && free_space(&dir.join("gone")).is_none());
        assert!(drives().iter().any(|d| dir.starts_with(&d.0)), "{:?}", drives());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn what_a_new_file_takes_over() {
        let dir = folder();
        let (old, new) = (dir.join("old"), dir.join("new"));
        std::fs::write(&old, "").unwrap();
        let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        File::options().write(true).open(&old).unwrap().set_modified(time).unwrap();
        tags::write(&old, "red,later").unwrap();
        assert_eq!((tags::read(&old).as_str(), old.metadata().unwrap().modified().unwrap()), ("red,later", time));
        close_to_others(&old).unwrap();
        // SAFETY: only reads the path.
        assert!(unsafe { SetFileAttributesW(wide_path(&old).unwrap().as_ptr(), FILE_ATTRIBUTE_HIDDEN) } != 0);
        let file = create(&new, How::New, 0o666).unwrap();
        assert!(take_over(&file, &old, &old.metadata().unwrap()));
        assert_eq!(tags::read(&new), "red,later");
        assert!(new.metadata().unwrap().file_attributes() & FILE_ATTRIBUTE_HIDDEN != 0 && !others_read(&new));
        std::fs::write(dir.join("old:more"), "x").unwrap();
        assert!(!take_over(&file, &old, &old.metadata().unwrap()), "it would get lost");
        tags::write(&new, "").unwrap();
        assert!(tags::read(&new).is_empty() && tags::write(&new, "").is_ok());
        // Tags from the time of the old name.
        std::fs::write(dir.join("new:shellship.tags"), "blue").unwrap();
        assert!(tags::read(&new) == "blue" && !has_streams(&new));
        tags::write(&new, "").unwrap();
        assert!(tags::read(&new).is_empty());
        drop(file);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn sockets() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let at = socket(Path::new("x"), &format!("shellship-test-{:016x}", crate::random()));
        assert!(!is_open(&at) && connect(&at).await.is_err());
        let mut l = listen(&at).unwrap();
        assert!(is_open(&at) && listen(&at).is_err());
        let server = tokio::spawn(async move {
            // The question above may have been a visitor as well.
            loop {
                let mut s = accept(&mut l).await.unwrap();
                let mut b = [0; 4];
                if same_user(&s) && s.read_exact(&mut b).await.is_ok() {
                    s.write_all(&b).await.unwrap();
                    s.flush().await.unwrap();
                    let _ = s.read(&mut b).await;
                    return;
                }
            }
        });
        let mut c = connect(&at).await.unwrap();
        assert!(same_user(&c));
        c.write_all(b"ping").await.unwrap();
        let mut b = [0; 4];
        c.read_exact(&mut b).await.unwrap();
        assert_eq!(&b, b"ping");
        drop(c);
        server.await.unwrap();
    }

    #[test]
    fn programs() {
        let mut c = shell("echo a^&b \"c d\" && exit 3");
        quiet(&mut c);
        let out = c.output().unwrap();
        assert_eq!((String::from_utf8_lossy(&out.stdout).trim(), out.status.code()), ("a&b \"c d\"", Some(3)));
        // Its child ends with it: only then the output does.
        let mut c = shell("cmd /c ping -n 60 127.0.0.1");
        own_group(&mut c);
        let mut child = c.stdout(std::process::Stdio::piped()).spawn().unwrap();
        let mut out = child.stdout.take().unwrap();
        let mut b = [0; 1];
        out.read_exact(&mut b).unwrap();
        end_group(child.id());
        std::io::copy(&mut out, &mut std::io::sink()).unwrap();
        assert!(!child.wait().unwrap().success());
    }

    #[test]
    fn who_and_when() {
        assert!(!user_name().is_empty() && !computer_name().is_empty() && super::super::home().is_dir());
        let t = local_time(1_797_940_800).unwrap();
        assert_eq!((t.tm_year, t.tm_mon), (126, 11));
        assert_eq!(unix_time(2026, 11, t.tm_mday, [t.tm_hour, t.tm_min, t.tm_sec]), 1_797_940_800);
    }
}
