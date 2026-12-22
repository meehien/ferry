//! SFTP protocol version 3 (draft-ietf-secsh-filexfer-02), as spoken by
//! OpenSSH, plus the `limits@openssh.com` extension.

use anyhow::{Result, bail};
use bytes::{Buf, BufMut, Bytes, BytesMut};

pub const SSH_FXP_INIT: u8 = 1;
pub const SSH_FXP_VERSION: u8 = 2;
pub const SSH_FXP_OPEN: u8 = 3;
pub const SSH_FXP_CLOSE: u8 = 4;
pub const SSH_FXP_READ: u8 = 5;
pub const SSH_FXP_WRITE: u8 = 6;
pub const SSH_FXP_LSTAT: u8 = 7;
pub const SSH_FXP_FSTAT: u8 = 8;
pub const SSH_FXP_SETSTAT: u8 = 9;
pub const SSH_FXP_OPENDIR: u8 = 11;
pub const SSH_FXP_READDIR: u8 = 12;
pub const SSH_FXP_REMOVE: u8 = 13;
pub const SSH_FXP_MKDIR: u8 = 14;
pub const SSH_FXP_RMDIR: u8 = 15;
pub const SSH_FXP_REALPATH: u8 = 16;
pub const SSH_FXP_STAT: u8 = 17;
pub const SSH_FXP_RENAME: u8 = 18;
pub const SSH_FXP_READLINK: u8 = 19;
pub const SSH_FXP_SYMLINK: u8 = 20;
pub const SSH_FXP_STATUS: u8 = 101;
pub const SSH_FXP_HANDLE: u8 = 102;
pub const SSH_FXP_DATA: u8 = 103;
pub const SSH_FXP_NAME: u8 = 104;
pub const SSH_FXP_ATTRS: u8 = 105;
pub const SSH_FXP_EXTENDED: u8 = 200;
pub const SSH_FXP_EXTENDED_REPLY: u8 = 201;

pub const SSH_FXF_READ: u32 = 0x01;
pub const SSH_FXF_WRITE: u32 = 0x02;
pub const SSH_FXF_APPEND: u32 = 0x04;
pub const SSH_FXF_CREAT: u32 = 0x08;
pub const SSH_FXF_TRUNC: u32 = 0x10;
pub const SSH_FXF_EXCL: u32 = 0x20;

const ATTR_SIZE: u32 = 0x01;
const ATTR_UIDGID: u32 = 0x02;
const ATTR_PERMISSIONS: u32 = 0x04;
const ATTR_ACMODTIME: u32 = 0x08;
const ATTR_EXTENDED: u32 = 0x8000_0000;

/// SSH_FX_* status codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusCode {
    Ok,
    Eof,
    NoSuchFile,
    PermissionDenied,
    Failure,
    BadMessage,
    NoConnection,
    ConnectionLost,
    OpUnsupported,
    Other(u32),
}

impl From<u32> for StatusCode {
    fn from(v: u32) -> Self {
        match v {
            0 => Self::Ok,
            1 => Self::Eof,
            2 => Self::NoSuchFile,
            3 => Self::PermissionDenied,
            4 => Self::Failure,
            5 => Self::BadMessage,
            6 => Self::NoConnection,
            7 => Self::ConnectionLost,
            8 => Self::OpUnsupported,
            n => Self::Other(n),
        }
    }
}

/// An error status from the server.
#[derive(Debug)]
pub struct StatusError {
    pub code: StatusCode,
    pub message: String,
}

impl std::fmt::Display for StatusError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.message.is_empty() {
            write!(f, "SFTP error: {:?}", self.code)
        } else {
            f.write_str(&self.message)
        }
    }
}

impl std::error::Error for StatusError {}

/// File attributes (only the fields that were sent are `Some`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Attrs {
    pub size: Option<u64>,
    pub uid: Option<u32>,
    pub gid: Option<u32>,
    pub permissions: Option<u32>,
    pub atime: Option<u32>,
    pub mtime: Option<u32>,
}

impl Attrs {
    pub fn is_dir(&self) -> bool {
        self.permissions.is_some_and(|p| p & 0o170000 == 0o040000)
    }
    pub fn is_symlink(&self) -> bool {
        self.permissions.is_some_and(|p| p & 0o170000 == 0o120000)
    }
    pub fn is_file(&self) -> bool {
        self.permissions.is_some_and(|p| p & 0o170000 == 0o100000)
    }

    pub fn encode(&self, b: &mut BytesMut) {
        let mut flags = 0;
        if self.size.is_some() {
            flags |= ATTR_SIZE;
        }
        if self.uid.is_some() && self.gid.is_some() {
            flags |= ATTR_UIDGID;
        }
        if self.permissions.is_some() {
            flags |= ATTR_PERMISSIONS;
        }
        if self.atime.is_some() && self.mtime.is_some() {
            flags |= ATTR_ACMODTIME;
        }
        b.put_u32(flags);
        if let Some(s) = self.size {
            b.put_u64(s);
        }
        if let (Some(u), Some(g)) = (self.uid, self.gid) {
            b.put_u32(u);
            b.put_u32(g);
        }
        if let Some(p) = self.permissions {
            b.put_u32(p);
        }
        if let (Some(a), Some(m)) = (self.atime, self.mtime) {
            b.put_u32(a);
            b.put_u32(m);
        }
    }

    pub fn decode(b: &mut Bytes) -> Result<Self> {
        let flags = get_u32(b)?;
        let mut a = Attrs::default();
        if flags & ATTR_SIZE != 0 {
            a.size = Some(get_u64(b)?);
        }
        if flags & ATTR_UIDGID != 0 {
            a.uid = Some(get_u32(b)?);
            a.gid = Some(get_u32(b)?);
        }
        if flags & ATTR_PERMISSIONS != 0 {
            a.permissions = Some(get_u32(b)?);
        }
        if flags & ATTR_ACMODTIME != 0 {
            a.atime = Some(get_u32(b)?);
            a.mtime = Some(get_u32(b)?);
        }
        if flags & ATTR_EXTENDED != 0 {
            let n = get_u32(b)?;
            for _ in 0..n {
                get_string(b)?;
                get_string(b)?;
            }
        }
        Ok(a)
    }
}

/// One entry of a directory listing.
#[derive(Clone, Debug)]
pub struct DirEntry {
    pub name: String,
    /// The name as the server sent it (for servers that do not use UTF-8).
    pub raw_name: Bytes,
    pub long_name: String,
    pub attrs: Attrs,
}

/// A decoded server response.
#[derive(Debug)]
pub enum Response {
    Status { code: StatusCode, message: String },
    Handle(Bytes),
    Data(Bytes),
    Name(Vec<DirEntry>),
    Attrs(Attrs),
    ExtendedReply(Bytes),
}

impl Response {
    pub fn decode(typ: u8, mut body: Bytes) -> Result<Self> {
        Ok(match typ {
            SSH_FXP_STATUS => {
                let code = StatusCode::from(get_u32(&mut body)?);
                let message = if body.remaining() >= 4 { get_utf8(&mut body)? } else { String::new() };
                Self::Status { code, message }
            }
            SSH_FXP_HANDLE => Self::Handle(get_string(&mut body)?),
            SSH_FXP_DATA => Self::Data(get_string(&mut body)?),
            SSH_FXP_NAME => {
                let n = get_u32(&mut body)? as usize;
                let mut entries = Vec::with_capacity(n.min(4096));
                for _ in 0..n {
                    let raw_name = get_string(&mut body)?;
                    let name = String::from_utf8_lossy(&raw_name).into_owned();
                    // Lossy: on legacy servers the long name holds non-UTF-8 bytes.
                    let long_name = String::from_utf8_lossy(&get_string(&mut body)?).into_owned();
                    let attrs = Attrs::decode(&mut body)?;
                    entries.push(DirEntry { name, raw_name, long_name, attrs });
                }
                Self::Name(entries)
            }
            SSH_FXP_ATTRS => Self::Attrs(Attrs::decode(&mut body)?),
            SSH_FXP_EXTENDED_REPLY => Self::ExtendedReply(body),
            t => bail!("unexpected SFTP packet type {t}"),
        })
    }
}

/// Values from `limits@openssh.com` (0 means "no limit given").
#[derive(Clone, Copy, Debug, Default)]
pub struct Limits {
    pub max_packet: u64,
    pub max_read: u64,
    pub max_write: u64,
    pub max_handles: u64,
}

impl Limits {
    pub fn decode(mut b: Bytes) -> Result<Self> {
        Ok(Self {
            max_packet: get_u64(&mut b)?,
            max_read: get_u64(&mut b)?,
            max_write: get_u64(&mut b)?,
            max_handles: get_u64(&mut b)?,
        })
    }
}

pub fn put_string(b: &mut BytesMut, s: &[u8]) {
    b.put_u32(s.len() as u32);
    b.put_slice(s);
}

pub fn get_u32(b: &mut Bytes) -> Result<u32> {
    if b.remaining() < 4 {
        bail!("truncated SFTP packet");
    }
    Ok(b.get_u32())
}

pub fn get_u64(b: &mut Bytes) -> Result<u64> {
    if b.remaining() < 8 {
        bail!("truncated SFTP packet");
    }
    Ok(b.get_u64())
}

pub fn get_string(b: &mut Bytes) -> Result<Bytes> {
    let n = get_u32(b)? as usize;
    if b.remaining() < n {
        bail!("truncated SFTP packet");
    }
    Ok(b.split_to(n))
}

pub fn get_utf8(b: &mut Bytes) -> Result<String> {
    // File names are bytes on the wire; show invalid UTF-8 losslessly-ish.
    Ok(String::from_utf8_lossy(&get_string(b)?).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn damaged_replies() {
        let text = |b: &mut BytesMut, s: &[u8]| {
            b.put_u32(s.len() as u32);
            b.put_slice(s);
        };
        let attrs = Attrs { size: Some(5), uid: Some(1), gid: Some(2), permissions: Some(0o100644), atime: Some(3), mtime: Some(4) };
        let (mut status, mut names, mut one) = (BytesMut::new(), BytesMut::new(), BytesMut::new());
        status.put_u32(4);
        text(&mut status, b"Failure");
        names.put_u32(2);
        for n in ["a", "two words"] {
            text(&mut names, n.as_bytes());
            text(&mut names, b"-rw-r--r-- 1 u g 5 a");
            attrs.encode(&mut names);
        }
        attrs.encode(&mut one);
        for (typ, body) in [(SSH_FXP_STATUS, status), (SSH_FXP_NAME, names), (SSH_FXP_ATTRS, one)] {
            assert!(Response::decode(typ, body.clone().freeze()).is_ok());
            crate::noise::damaged(&[body.to_vec()], 50_000, |d| {
                // An error or an answer, never a panic or a huge allocation.
                let _ = Response::decode(typ, Bytes::copy_from_slice(d));
            });
        }
    }

    #[test]
    fn attrs_roundtrip() {
        let a = Attrs { size: Some(1 << 40), uid: Some(1000), gid: Some(100), permissions: Some(0o100644), atime: Some(1), mtime: Some(2) };
        let mut b = BytesMut::new();
        a.encode(&mut b);
        let mut bytes = b.freeze();
        assert_eq!(Attrs::decode(&mut bytes).unwrap(), a);
        assert!(bytes.is_empty());
        assert!(a.is_file() && !a.is_dir());
    }

    #[test]
    fn truncated_is_error() {
        let mut b = Bytes::from_static(&[0, 0, 0, 9, 1, 2]);
        assert!(get_string(&mut b).is_err());
    }

    #[test]
    fn name_response() {
        let mut b = BytesMut::new();
        b.put_u32(1);
        put_string(&mut b, b"file.txt");
        put_string(&mut b, b"-rw-r--r-- 1 u g 5 Jan 1 file.txt");
        Attrs { size: Some(5), permissions: Some(0o100644), ..Default::default() }.encode(&mut b);
        let Response::Name(e) = Response::decode(SSH_FXP_NAME, b.freeze()).unwrap() else { panic!() };
        assert_eq!(e[0].name, "file.txt");
        assert_eq!(e[0].attrs.size, Some(5));
    }
}
