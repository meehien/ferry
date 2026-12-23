//! ShellShip's engine, independent of any UI.
//!
//! * [`ssh`]: a server's connection, over OpenSSH or the built-in engine
//! * [`native`]: the built-in SSH engine
//! * [`keystore`], [`agent`]: ShellShip's encrypted keys, and an ssh-agent for them
//! * [`sftp`]: an SFTP v3 client speaking over `ssh -s <host> sftp`
//! * [`shell`]: scp and shell commands, for servers without SFTP
//! * [`transfer`]: pipelined, optionally multi-channel file and tree transfers
//! * [`place`]: temporary names for files that are not complete yet
//! * [`tarstream`]: tar-over-ssh for trees of many small files
//! * [`serverinfo`]: ciphers, and the server's key
//! * [`private`]: folders only for the user
//! * [`log`]: what happened, for the user to read
//! * [`renamed`]: what is left from the name before
//! * [`os`]: what differs between Linux, macOS and Windows
//! * [`ops`]: recursive delete and size scans
//! * [`farfile`]: parts of a file on a server
//! * [`find`]: searches in a folder
//! * [`archive`]: pack files into one, and extract it
//! * [`onserver`]: copies from one folder of a server to another
//! * [`sums`]: checksums, and the check of copies

pub mod agent;
pub mod archive;
pub mod attributes;
pub mod channel;
pub mod sftp;
pub mod rules;
pub mod shell;
pub mod codec;
pub mod farfile;
pub mod find;
pub mod keystore;
mod links;
pub mod log;
pub mod native;
pub mod onserver;
pub mod ops;
pub mod os;
pub mod private;
mod parts;
#[cfg(any(test, target_os = "macos"))]
mod plist;
pub mod place;
mod ranges;
pub mod renamed;
pub mod serverinfo;
pub mod ssh;
pub mod sums;
pub mod sync;
pub mod tarstream;
pub mod transfer;
pub mod watch;

/// For names that nobody else can know or has.
pub fn random() -> u64 {
    rand::random()
}

#[cfg(test)]
mod noise;
