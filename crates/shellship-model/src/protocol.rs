//! The file protocol chosen for each server: Automatic, SFTP or SCP.

use shellship_core::ssh::Protocol;

use crate::vfs::Server;

/// (id in the settings, label), in the order shown.
pub const CHOICES: &[(&str, &str)] = &[("", "Automatic"), ("sftp", "SFTP"), ("scp", "SCP")];

/// Shown with the choice.
pub const HINT: &str = "Automatic uses SFTP, and SCP on servers without SFTP";

pub(crate) fn for_server(server: &Server) -> Protocol {
    Protocol::parse(&crate::sites::value(&server.label(), "protocol"))
}

/// To say after connecting: the server has no SFTP, so ShellShip uses SCP.
pub fn notice(server: &Server) -> Option<String> {
    let c = crate::conn::peek(server)?;
    (c.session.protocol() == "SCP" && c.master.target().protocol == Protocol::Auto).then(|| format!("{} has no SFTP: connected with SCP", server.label()))
}
