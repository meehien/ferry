//! A folder that can't be shown: why, and the ways out.

use std::rc::Rc;

use shellship_model::exec::spawn_local;
use shellship_model::vfs::{Location, Server};
use shellship_model::{conn, keys, rt, sshconfig};

use crate::app::app;
use crate::draw::Btn;
use crate::list::Tab;
use crate::sheet::btn;
use crate::sheets::ask::sure;
use crate::{Front, front};

/// The picture, the words (a title in the first line) and the buttons for it.
pub fn page(t: &Tab, message: &str) -> (&'static str, String, Vec<Btn>) {
    let loc = t.loc();
    let server = loc.server();
    let (icon, title) = match server {
        Some(s) if conn::status(s) != conn::Status::Online => ("disconnect", format!("Can't Connect to {}", s.label())),
        _ => ("warning", format!("Can't Open “{}”", loc.name())),
    };
    // GNOME has a page with a title for it.
    let text = if front() == Front::Gtk { format!("{title}\n{}", in_brief(message)) } else { message.to_string() };
    let mut b = vec![btn("retry", if server.is_some() { "Reconnect" } else { "Try Again" }).primary()];
    if server.is_some() {
        // A shell still works where SFTP does not, or to look into the problem.
        b.push(btn("terminal", "Open Terminal"));
    }
    if t.browser.can_go_back() {
        b.push(btn("back", "Go Back"));
    }
    if server.is_some() && (message.contains(CHANGED) || message.contains("Host key verification failed")) {
        b.push(btn("forget", "Forget Old Key…").danger());
    }
    (icon, text, b)
}

pub fn press(t: &Rc<Tab>, id: &str) {
    match id {
        "retry" => t.browser.reload_now(),
        "forget" => {
            if let Location::Remote { server, .. } = t.loc() {
                spawn_local(forget(t.clone(), server));
            }
        }
        _ => crate::act::run(id),
    }
}

/// Forget the old key of a server and connect again, after a warning.
async fn forget(t: Rc<Tab>, server: Server) {
    let title = format!("Forget the old key of {}?", server.label());
    let text = "The server now shows a different key. That is expected after it was reinstalled or its keys were replaced. If you don't know why it changed, someone may be intercepting the connection: ask the server's administrator before you continue.";
    if !sure(("Forget Old Key", "warning"), &title, text, btn("forget", "Forget and Reconnect").danger()).await {
        return;
    }
    let Some(r) = rt::run(sshconfig::resolve(conn::target_for(&server))).await else { return };
    let port = server.port.unwrap_or(r.port);
    let files = if r.known_hosts.is_empty() { vec![keys::known_hosts_file()] } else { r.known_hosts };
    match rt::blocking(move || keys::forget_host(&r.hostname, port, &files)).await {
        Ok(()) => t.browser.reload_now(),
        Err(e) => app().toast(&e),
    }
}

const CHANGED: &str = "REMOTE HOST IDENTIFICATION HAS CHANGED";

/// The long text of ssh for a key that changed, in brief. Others as they are.
fn in_brief(message: &str) -> String {
    let m = message.trim();
    if !m.contains(CHANGED) {
        return m.to_string();
    }
    let lines: Vec<&str> = m.lines().map(str::trim).collect();
    let fingerprint = lines.iter().position(|l| l.contains("sent by the remote host is")).and_then(|i| lines.get(i + 1)).map(|f| f.trim_end_matches('.'));
    let old = lines.iter().find_map(|l| l.strip_prefix("Offending ")).and_then(|l| l.split_once(" key in ")).map(|(_, at)| at);
    let mut s = String::from("The server's key is not the one you trusted before. That is expected after the server was reinstalled; otherwise someone may be intercepting the connection.");
    if let Some(f) = fingerprint {
        s.push_str(&format!("\n\nIt now shows {f}"));
    }
    if let Some(at) = old {
        s.push_str(&format!("\nThe old key is saved in {at}"));
    }
    s
}

#[cfg(test)]
mod tests {
    #[test]
    fn host_key_changed_in_brief() {
        let m = "ssh: @@@@\n@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\nThe fingerprint for the ED25519 key sent by the remote host is\nSHA256:abc.\nOffending ED25519 key in /tmp/kh:1\nHost key verification failed.";
        let d = super::in_brief(m);
        assert!(d.contains("It now shows SHA256:abc\n"));
        assert!(d.ends_with("saved in /tmp/kh:1"));
        assert_eq!(super::in_brief("plain"), "plain");
    }
}
