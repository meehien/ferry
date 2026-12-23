//! SFTP v3 over an OpenSSH channel.

mod client;
pub mod proto;

pub(crate) use client::why_ended;
pub use client::{Handle, Pending, Session, SessionEnded, expect_attrs, expect_data, expect_handle, expect_ok, says_lost, status_error};
pub use proto::{Attrs, DirEntry, Limits, StatusCode, StatusError};
