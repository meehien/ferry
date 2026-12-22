//! Connections from other programs: WinSCP (WinSCP.ini), PuTTY (its session
//! files on Linux, or a .reg export) and FileZilla (sitemanager.xml).
//!
//! The user picks the file. These files can hold passwords; they are skipped
//! by name and never kept or shown.

use std::collections::BTreeMap;
use std::path::Path;

type Values = BTreeMap<String, String>;

/// Largest file that is read.
const MAX: u64 = 32 << 20;

#[derive(Default)]
struct Found {
    sites: Vec<Values>,
    /// Connections that are not SSH.
    others: usize,
    /// Keys in PuTTY's format, which ssh can't use.
    ppk: usize,
}

/// Add the connections in a file, or in a folder of PuTTY's sessions. Returns
/// what to tell the user.
pub fn import(file: &Path) -> Result<String, String> {
    let found = if file.is_dir() { putty_folder(file)? } else { read(file)? };
    if found.sites.is_empty() {
        return Err(match found.others {
            0 => format!("No connections found in {}", file.display()),
            _ => format!("{} has only FTP or other connections without SSH", file.display()),
        });
    }
    let (added, there) = crate::sites::add_all(found.sites);
    let count = |n: usize| if n == 1 { "1 connection".to_string() } else { format!("{n} connections") };
    let mut text = format!("Added {}", count(added));
    if there > 0 {
        text.push_str(&format!(", {there} existed already"));
    }
    if found.others > 0 {
        text.push_str(&format!(", {} without SSH left out", found.others));
    }
    if found.ppk > 0 {
        text.push_str(". PuTTY keys (.ppk) have to be converted with puttygen first, and chosen in the connection");
    }
    Ok(text)
}

fn text_of(file: &Path) -> Result<String, String> {
    let wrong = |e: std::io::Error| format!("Can't read {}: {e}", file.display());
    if std::fs::metadata(file).map_err(wrong)?.len() > MAX {
        return Err(format!("{} is too large", file.display()));
    }
    let bytes = std::fs::read(file).map_err(wrong)?;
    // Exports of the registry are UTF-16.
    if let [0xff, 0xfe, rest @ ..] = bytes.as_slice() {
        let units: Vec<u16> = rest.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return Ok(String::from_utf16_lossy(&units));
    }
    Ok(String::from_utf8_lossy(&bytes).trim_start_matches('\u{feff}').to_string())
}

fn read(file: &Path) -> Result<Found, String> {
    let text = text_of(file)?;
    let start = text.trim_start();
    Ok(if start.starts_with('<') {
        filezilla(&text)
    } else if start.starts_with("Windows Registry Editor") || start.starts_with("REGEDIT4") {
        registry(&text)
    } else if text.lines().any(|l| l.trim_start().starts_with("[Sessions\\")) {
        winscp(&text)
    } else {
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut found = Found::default();
        found.putty(&unescape(&name), &pairs(&text));
        found
    })
}

/// ~/.putty/sessions: a file for each.
fn putty_folder(dir: &Path) -> Result<Found, String> {
    let mut found = Found::default();
    let list = std::fs::read_dir(dir).map_err(|e| format!("Can't read {}: {e}", dir.display()))?;
    let mut files: Vec<_> = list.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
    files.sort();
    for f in files {
        let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if let Ok(text) = text_of(&f) {
            found.putty(&unescape(&name), &pairs(&text));
        }
    }
    Ok(found)
}

fn pairs(text: &str) -> Values {
    text.lines().filter_map(|l| l.trim_end().split_once('=')).map(|(k, v)| (k.trim().to_string(), v.to_string())).collect()
}

/// %XX, as WinSCP and PuTTY write names.
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| b.get(i + 1..i + 3)).flatten().and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    // WinSCP marks UTF-8 with a BOM.
    String::from_utf8_lossy(&out).trim_start_matches('\u{feff}').to_string()
}

impl Found {
    fn add(&mut self, values: &[(&str, &str)]) {
        let one: Values = values.iter().filter(|(_, v)| !v.trim().is_empty()).map(|(k, v)| (k.to_string(), v.trim().to_string())).collect();
        if one.contains_key("host") {
            self.sites.push(one);
        }
    }

    /// A key that ssh can use, or "".
    fn key(&mut self, path: &str) -> String {
        if path.to_ascii_lowercase().ends_with(".ppk") {
            self.ppk += 1;
            return String::new();
        }
        // Paths of another computer are of no use.
        if Path::new(path).is_file() { path.into() } else { String::new() }
    }

    fn putty(&mut self, name: &str, s: &Values) {
        let get = |k: &str| s.get(k).map_or("", String::as_str);
        if name == "Default Settings" || get("HostName").is_empty() {
            return;
        }
        if !matches!(get("Protocol"), "ssh" | "") {
            self.others += 1;
            return;
        }
        let key = self.key(get("PublicKeyFile"));
        let proxy = proxy(get("ProxyMethod"), get("ProxyHost"), get("ProxyPort"));
        let alive = keepalive(get("PingIntervalSecs"));
        // "user@host" is possible there.
        self.add(&[("name", name), ("host", get("HostName")), ("port", get("PortNumber")), ("user", get("UserName")), ("key-file", &key), ("proxy", &proxy),
                   ("keepalive", alive), ("compression", if get("Compression") == "1" { "yes" } else { "" }), ("address-family", family(get("AddressFamily")))]);
    }
}

/// PuTTY and WinSCP number their proxies alike; other kinds have no equal here.
fn proxy(method: &str, host: &str, port: &str) -> String {
    let kind = match method {
        "2" => "socks5",
        "3" => "http",
        _ => return String::new(),
    };
    let host = if host.contains(':') { format!("[{host}]") } else { host.to_string() };
    format!("{kind}://{host}:{}", if port.is_empty() { "80" } else { port })
}

fn family(v: &str) -> &'static str {
    match v {
        "1" => "inet",
        "2" => "inet6",
        _ => "",
    }
}

/// The nearest choice.
fn keepalive(seconds: &str) -> &'static str {
    match seconds.parse::<u32>().unwrap_or(0) {
        0 => "",
        1..=22 => "15",
        23..=45 => "30",
        46..=180 => "60",
        _ => "300",
    }
}

fn winscp(text: &str) -> Found {
    let mut found = Found::default();
    let mut sections: Vec<(String, Values)> = Vec::new();
    let mut reading = false;
    for l in text.lines() {
        let l = l.trim_end();
        if let Some(name) = l.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            let session = name.strip_prefix("Sessions\\");
            reading = session.is_some();
            sections.extend(session.map(|s| (unescape(s), Values::new())));
        } else if reading
            && let (Some((k, v)), Some(last)) = (l.split_once('='), sections.last_mut())
            && !k.contains("Password")
        {
            last.1.insert(k.into(), unescape(v));
        }
    }
    for (path, s) in sections {
        let get = |k: &str| s.get(k).map_or("", String::as_str);
        if path == "Default Settings" || get("IsWorkspace") == "1" || get("HostName").is_empty() {
            continue;
        }
        // 0 = SCP, 1 = SFTP with SCP in reserve (not written: the default), 2 = SFTP; then FTP, WebDAV, S3.
        let protocol = match get("FSProtocol") {
            "" | "1" => "",
            "0" => "scp",
            "2" => "sftp",
            _ => {
                found.others += 1;
                continue;
            }
        };
        let (group, name) = path.rsplit_once('/').unwrap_or(("", &path));
        let key = found.key(get("PublicKeyFile"));
        let proxy = proxy(get("ProxyMethod"), get("ProxyHost"), get("ProxyPort"));
        let jump = match (get("Tunnel"), get("TunnelHostName")) {
            ("1", host) if !host.is_empty() => {
                let user = if get("TunnelUserName").is_empty() { String::new() } else { format!("{}@", get("TunnelUserName")) };
                let port = if get("TunnelPortNumber").is_empty() { String::new() } else { format!(":{}", get("TunnelPortNumber")) };
                format!("{user}{host}{port}")
            }
            _ => String::new(),
        };
        let alive = if matches!(get("PingType"), "" | "0") { "" } else { keepalive(get("PingIntervalSecs")) };
        let server = if get("SftpServer").contains("sftp-server") { get("SftpServer") } else { "" };
        found.add(&[("name", name), ("group", group), ("host", get("HostName")), ("port", get("PortNumber")), ("user", get("UserName")), ("protocol", protocol),
                    ("remote-folder", get("RemoteDirectory")), ("note", get("Note").lines().next().unwrap_or("")), ("key-file", &key), ("proxy", &proxy), ("jump", &jump),
                    ("keepalive", alive), ("compression", if get("Compression") == "1" { "yes" } else { "" }), ("address-family", family(get("AddressFamily"))), ("sftp-server", server)]);
    }
    found
}

fn registry(text: &str) -> Found {
    let mut found = Found::default();
    let mut now: Option<(String, Values)> = None;
    let mut done = Vec::new();
    for l in text.lines() {
        let l = l.trim_end();
        if let Some(key) = l.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            done.extend(now.take());
            now = key.split_once("\\PuTTY\\Sessions\\").map(|(_, name)| (unescape(name), Values::new()));
        } else if let Some((_, s)) = &mut now
            && let Some((k, v)) = l.split_once('=')
        {
            let v = match v.strip_prefix("dword:") {
                Some(hex) => u32::from_str_radix(hex, 16).unwrap_or(0).to_string(),
                None => v.trim_matches('"').replace("\\\\", "\\").replace("\\\"", "\""),
            };
            s.insert(k.trim_matches('"').into(), v);
        }
    }
    done.extend(now);
    for (name, s) in done {
        found.putty(&name, &s);
    }
    found
}

// ---- FileZilla ---------------------------------------------------------------------------------

/// The five entities of XML, and numbers.
fn xml_text(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(end) = rest.find(';').filter(|e| *e <= 10) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let name = &rest[1..end];
        let number = name.strip_prefix("#x").map(|h| u32::from_str_radix(h, 16)).or_else(|| name.strip_prefix('#').map(str::parse));
        let c = match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => number.and_then(Result::ok).and_then(char::from_u32),
        };
        match c {
            Some(c) => out.push(c),
            None => out.push_str(&rest[..=end]),
        }
        rest = &rest[end + 1..];
    }
    out + rest
}

/// "1 0 3 var 3 www": the kind of server, a prefix, then each part with its length.
fn filezilla_folder(s: &str) -> Option<String> {
    let mut rest = s.splitn(3, ' ').nth(2)?;
    let mut out = String::new();
    while !rest.is_empty() {
        let (n, after) = rest.split_once(' ')?;
        // Characters, not bytes.
        let part: String = after.chars().take(n.parse().ok()?).collect();
        rest = after[part.len()..].trim_start_matches(' ');
        out.push('/');
        out.push_str(&part);
    }
    Some(out)
}

fn filezilla(text: &str) -> Found {
    let mut found = Found::default();
    // The groups, and the server being read.
    let mut groups: Vec<String> = Vec::new();
    let mut server: Option<Values> = None;
    let mut rest = text;
    while let Some(i) = rest.find('<') {
        rest = &rest[i + 1..];
        let Some(end) = rest.find('>') else { break };
        let (tag, after) = (&rest[..end], &rest[end + 1..]);
        rest = after;
        let content = || xml_text(after[..after.find('<').unwrap_or(after.len())].trim());
        let name = tag.split_whitespace().next().unwrap_or_default();
        match name {
            "Folder" => groups.push(content()),
            "/Folder" => {
                groups.pop();
            }
            "Server" => server = Some(Values::new()),
            "/Server" => {
                let Some(s) = server.take() else { continue };
                let get = |k: &str| s.get(k).map_or("", String::as_str);
                // 1 = SFTP.
                if get("Protocol") != "1" {
                    found.others += 1;
                    continue;
                }
                let key = found.key(get("Keyfile"));
                let folder = filezilla_folder(get("RemoteDir")).unwrap_or_default();
                let local = Some(get("LocalDir")).filter(|d| Path::new(d).is_dir()).unwrap_or_default();
                found.add(&[("name", get("Name")), ("group", &groups.join("/")), ("host", get("Host")), ("port", get("Port")), ("user", get("User")), ("protocol", "sftp"),
                            ("key-file", &key), ("remote-folder", &folder), ("local-folder", local), ("note", get("Comments").lines().next().unwrap_or(""))]);
            }
            "Name" | "Host" | "Port" | "Protocol" | "User" | "Keyfile" | "RemoteDir" | "LocalDir" | "Comments" => {
                if let Some(s) = &mut server {
                    // The first: bookmarks of the server have a name too.
                    s.entry(name.into()).or_insert_with(content);
                }
            }
            _ => {}
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(f: &Found) -> Vec<String> {
        f.sites.iter().map(|s| s.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(" ")).collect()
    }

    #[test]
    fn from_winscp() {
        let f = winscp("[Configuration]\nHostName=no\n[Sessions\\Default%20Settings]\nHostName=x\n\
            [Sessions\\Work/Web%20box]\nHostName=web.example\nPortNumber=2222\nUserName=me\nPassword=A35C\nPublicKeyFile=C:\\k.ppk\nRemoteDirectory=/var/www%20x\nProxyMethod=2\nProxyHost=p\nProxyPort=1080\n\
            [Sessions\\old]\nHostName=old\nFSProtocol=0\nTunnel=1\nTunnelHostName=gate\nTunnelUserName=u\nTunnelPassword=secret\n\
            [Sessions\\%EF%BB%BFftp]\nHostName=f\nFSProtocol=5\n[Other]\nHostName=y\n");
        assert_eq!(show(&f), [
            "group=Work host=web.example name=Web box port=2222 proxy=socks5://p:1080 remote-folder=/var/www x user=me",
            "host=old jump=u@gate name=old protocol=scp",
        ]);
        assert_eq!((f.others, f.ppk), (1, 1));
    }

    #[test]
    fn from_putty() {
        let f = registry("Windows Registry Editor Version 5.00\r\n\r\n[HKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions]\r\n\r\n\
            [HKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions\\my%20box]\r\n\"HostName\"=\"me@box\"\r\n\"PortNumber\"=dword:00000016\r\n\"Protocol\"=\"ssh\"\r\n\"Compression\"=dword:00000001\r\n\
            [HKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions\\com]\r\n\"HostName\"=\"c\"\r\n\"Protocol\"=\"serial\"\r\n");
        assert_eq!(show(&f), ["compression=yes host=me@box name=my box port=22"]);
        assert_eq!(f.others, 1);
        let mut f = Found::default();
        f.putty("Default Settings", &pairs("HostName=x\n"));
        f.putty("a", &pairs("HostName=x\nProtocol=ssh\nPingIntervalSecs=30\nAddressFamily=2\n"));
        assert_eq!(show(&f), ["address-family=inet6 host=x keepalive=30 name=a"]);
    }

    #[test]
    fn from_filezilla() {
        let f = filezilla("<?xml version=\"1.0\"?>\n<FileZilla3><Servers><Folder expanded=\"1\">A &amp; B\n<Server><Host>web</Host><Port>22</Port><Protocol>1</Protocol>\
            <User>me</User><Pass encoding=\"base64\">c2VjcmV0</Pass><Name>Web &#233;</Name><RemoteDir>1 0 3 var 6 w\u{e9}b a/</RemoteDir>\
            <Bookmark><Name>other</Name></Bookmark></Server></Folder><Server><Host>f</Host><Protocol>0</Protocol></Server></Servers></FileZilla3>");
        assert_eq!(show(&f), ["group=A & B host=web name=Web é port=22 protocol=sftp remote-folder=/var/wéb a/ user=me"]);
        assert_eq!(f.others, 1);
        // Cut off or not XML: nothing, no panic.
        for t in ["<", "<Server><Host>a", "<Server></Server>", "</Server></Folder>", "<Folder>&#xffffffff;&bad;&", "<Server><Protocol>1</Protocol><Host>a</Host><RemoteDir>1 0 99999999999999999999 x</RemoteDir></Server>"] {
            filezilla(t);
        }
        assert_eq!(filezilla_folder("1 0 1000 é"), Some("/é".into()));
    }

    #[test]
    fn added_once() {
        crate::sites::tests::alone("Host web\n", |dir| {
            let file = dir.join("WinSCP.ini");
            std::fs::write(&file, "[Sessions\\one]\nHostName=box\nPassword=A35C41\nNote=x%0Ay\nPublicKeyFile=k.ppk\n[Sessions\\two]\nHostName=web\n[Sessions\\bad]\nHostName=-oX\n[Sessions\\three]\nHostName=c\nRemoteDirectory=odd\n").unwrap();
            assert!(import(&file).unwrap().starts_with("Added 2 connections, 1 existed already. PuTTY keys"));
            assert_eq!(import(&file).unwrap().split('.').next(), Some("Added 0 connections, 3 existed already"));
            assert_eq!((crate::sites::value("box", "name"), crate::sites::value("box", "note"), crate::sites::value("c", "remote-folder")), ("one".into(), "x".into(), String::new()));
            assert!(!std::fs::read_to_string(dir.join("settings.ini")).unwrap().contains("A35C41"));
            std::fs::write(&file, "hello").unwrap();
            assert!(import(&file).is_err() && import(&dir.join("none")).is_err());
        });
    }
}
