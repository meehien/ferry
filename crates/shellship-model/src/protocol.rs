//! The file protocol chosen for each server: Automatic, SFTP or SCP.

use shellship_core::ssh::Protocol;

use crate::settings::{self, Change};
use crate::vfs::Server;

/// (id in the settings, label), in the order shown.
pub const CHOICES: &[(&str, &str)] = &[("", "Automatic"), ("sftp", "SFTP"), ("scp", "SCP")];

/// Shown with the choice.
pub const HINT: &str = "Automatic uses SFTP, and SCP on servers without SFTP";

/// The id chosen for a server ("" = automatic).
pub fn chosen(server: &Server) -> String {
    settings::get().protocols.get(&server.label()).cloned().unwrap_or_default()
}

pub fn index_of(id: &str) -> usize {
    CHOICES.iter().position(|(c, _)| *c == id).unwrap_or(0)
}

/// For the server being typed in a form: its choice, once there is one.
pub fn chosen_in_form(server: &str, port: &str) -> Option<String> {
    let mut s = Server::parse(server)?;
    if let Ok(p) = port.trim().parse() {
        s.port = Some(p);
    }
    settings::get().protocols.get(&s.label()).cloned()
}

/// Remember the choice; an open connection of another protocol is closed,
/// and the next request reconnects.
pub fn set(server: &Server, id: &str) {
    if chosen(server) == id {
        return;
    }
    let label = server.label();
    settings::update(Change::Session, |s| {
        if id.is_empty() {
            s.protocols.remove(&label);
        } else {
            s.protocols.insert(label, id.to_string());
        }
    });
    if crate::conn::peek(server).is_some() {
        crate::conn::disconnect(server);
    }
}

pub(crate) fn for_server(server: &Server) -> Protocol {
    Protocol::parse(&chosen(server))
}

/// To say after connecting: the server has no SFTP, so ShellShip uses SCP.
pub fn notice(server: &Server) -> Option<String> {
    let c = crate::conn::peek(server)?;
    (c.session.protocol() == "SCP" && c.master.target().protocol == Protocol::Auto).then(|| format!("{} has no SFTP: connected with SCP", server.label()))
}
