//! Server Information: what a server can do, and how its connection is protected.

use shellship_core::serverinfo::Security;

use crate::vfs::Server;

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub section: &'static str,
    pub title: &'static str,
    pub value: String,
}

/// Extensions of SFTP that the user can notice, and what they are for.
const EXTENSIONS: &[(&str, &str)] = &[
    ("posix-rename@openssh.com", "Replace a file while renaming"),
    ("copy-data", "Copy files on the server"),
    ("hardlink@openssh.com", "Hard links"),
    ("fsync@openssh.com", "Write to the disk on request"),
    ("statvfs@openssh.com", "Free space"),
    ("users-groups-by-id@openssh.com", "Names of users and groups"),
];

/// Connects if needed.
pub async fn gather(server: &Server) -> Result<Vec<Row>, String> {
    let c = crate::conn::get(server).await?;
    let (label, engine) = (server.label(), if c.master.native().is_some() { "Built in" } else { "OpenSSH" });
    let (session, home) = (c.session.clone(), c.home.clone());
    let (security, system) = crate::rt::run(async move {
        let system = async {
            let out = c.master.exec("uname -srm").await.ok()?;
            Some(shellship_core::native::auth::printable(String::from_utf8_lossy(&out).trim()).replace('\n', " "))
        };
        tokio::join!(c.master.security(), system)
    })
    .await;
    let own = crate::sites::value(&label, "sftp-server");
    let mut rows = Vec::new();
    let mut add = |section, title, value: String| rows.push(Row { section, title, value });
    add("Server", "Address", label);
    if let Ok(s) = &security {
        add("Server", "SSH server", s.software.clone());
    }
    // Some servers only give files.
    add("Server", "System", system.unwrap_or_else(|| "Unknown: the server runs no commands".into()));
    add("Server", "Login folder", home);
    let sftp = session.protocol() == "SFTP";
    add("Files", "Protocol", session.protocol().into());
    if sftp && !own.is_empty() {
        add("Files", "SFTP server command", own);
    }
    if sftp {
        for (id, title) in EXTENSIONS {
            add("Files", title, if session.has_extension(id) { "Yes" } else { "No" }.into());
        }
    }
    add("Security", "SSH program here", engine.into());
    match security {
        Ok(s) => protection(&s).into_iter().for_each(|(t, v)| add("Security", t, v)),
        Err(e) => add("Security", "Encryption", format!("Unknown: {e:#}")),
    }
    rows.retain(|r| !r.value.is_empty());
    Ok(rows)
}

fn protection(s: &Security) -> Vec<(&'static str, String)> {
    let compression = match s.compression.as_str() {
        "" => "",
        "none" => "Off",
        _ => "On",
    };
    vec![
        ("Server’s key", s.key.clone()),
        ("Fingerprint of the key", s.fingerprint.clone()),
        ("Key exchange", s.kex.clone()),
        ("Cipher", s.cipher.clone()),
        ("Integrity", if s.mac.is_empty() { "Part of the cipher".into() } else { s.mac.clone() }),
        ("Compression", compression.into()),
    ]
}

/// To paste into a message.
pub fn as_text(rows: &[Row]) -> String {
    let mut out = String::new();
    let mut last = "";
    for r in rows {
        if r.section != last {
            out.push_str(&format!("{}{}\n", if last.is_empty() { "" } else { "\n" }, r.section));
            last = r.section;
        }
        out.push_str(&format!("  {}: {}\n", r.title, r.value));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_to_paste() {
        let row = |section, title, value: &str| Row { section, title, value: value.into() };
        let rows = [row("Server", "Address", "box"), row("Server", "System", "Linux"), row("Files", "Protocol", "SFTP")];
        assert_eq!(as_text(&rows), "Server\n  Address: box\n  System: Linux\n\nFiles\n  Protocol: SFTP\n");
        let s = Security { compression: "zlib@openssh.com".into(), ..Security::default() };
        assert!(protection(&s).contains(&("Compression", "On".into())) && protection(&s).contains(&("Integrity", "Part of the cipher".into())));
    }
}
