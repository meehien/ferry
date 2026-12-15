//! ShellShip's engine, independent of any UI.
//!
//! * [`ssh`]: OpenSSH processes sharing one ControlMaster connection per host
//! * [`sftp`]: an SFTP v3 client speaking over `ssh -s <host> sftp`
//! * [`transfer`]: pipelined, optionally multi-channel file and tree transfers
//! * [`tarstream`]: tar-over-ssh for trees of many small files
//! * [`ops`]: recursive delete and size scans

pub mod sftp;
pub mod codec;
pub mod ops;
pub mod ssh;
pub mod tarstream;
pub mod transfer;
