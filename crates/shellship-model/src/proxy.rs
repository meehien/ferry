//! Servers behind a SOCKS5 or HTTP proxy.
//!
//! Both SSH engines know `ProxyCommand`, so ShellShip is that command itself:
//! `shellship --proxy-connect <proxy> <host> <port>` connects through the proxy
//! and passes the bytes both ways. No other program (nc, connect) is needed.

use std::fmt;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

const FLAG: &str = "--proxy-connect";
/// For the connection to the proxy and its answers.
const PATIENCE: Duration = Duration::from_secs(20);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proxy {
    http: bool,
    host: String,
    port: u16,
}

impl fmt::Display for Proxy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = if self.http { "http" } else { "socks5" };
        if self.host.contains(':') { write!(f, "{kind}://[{}]:{}", self.host, self.port) } else { write!(f, "{kind}://{}:{}", self.host, self.port) }
    }
}

impl Proxy {
    /// "socks5://host:1080" or "http://host:3128". The port can be left out,
    /// and so can "socks5://".
    pub fn parse(text: &str) -> Option<Proxy> {
        let text = text.trim().trim_end_matches('/');
        let (kind, rest) = text.split_once("://").unwrap_or(("socks5", text));
        let http = match kind.to_ascii_lowercase().as_str() {
            "socks5" | "socks5h" | "socks" => false,
            "http" => true,
            _ => return None,
        };
        let (host, port) = match rest.strip_prefix('[') {
            Some(r) => {
                let (h, p) = r.split_once(']')?;
                (h, if p.is_empty() { None } else { Some(p.strip_prefix(':')?) })
            }
            None => match rest.split_once(':') {
                Some((h, p)) => (h, Some(p)),
                None => (rest, None),
            },
        };
        let port = match port {
            Some(p) => p.parse().ok().filter(|p| *p != 0)?,
            None if http => 8080,
            None => 1080,
        };
        // It becomes part of a command line.
        let plain = |c: char| c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ':');
        (!host.is_empty() && !host.starts_with('-') && host.chars().all(plain)).then(|| Proxy { http, host: host.into(), port })
    }

    /// The `ProxyCommand` of ssh_config(5): a line for the shell, with ssh's % tokens.
    pub fn command(&self) -> String {
        let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_else(|_| "shellship".into());
        if cfg!(windows) {
            // For `cmd`, which knows no other quotes.
            return format!("\"{}\" {FLAG} {self} \"%h\" %p", exe.replace('%', "%%"));
        }
        format!("{} {FLAG} {self} '%h' %p", shellship_core::ssh::shell_quote(&exe).replace('%', "%%"))
    }

    fn connect(&self, host: &str, port: u16) -> Result<TcpStream, String> {
        use std::net::ToSocketAddrs;
        let there = (self.host.as_str(), self.port).to_socket_addrs().map_err(|e| format!("proxy {self}: {e}"))?;
        let mut last = "no address".to_string();
        for a in there {
            match TcpStream::connect_timeout(&a, PATIENCE) {
                Ok(mut s) => {
                    s.set_read_timeout(Some(PATIENCE)).map_err(|e| e.to_string())?;
                    if self.http { http(&mut s, host, port) } else { socks5(&mut s, host, port) }.map_err(|e| format!("proxy {self}: {e}"))?;
                    s.set_read_timeout(None).map_err(|e| e.to_string())?;
                    let _ = s.set_nodelay(true);
                    return Ok(s);
                }
                Err(e) => last = e.to_string(),
            }
        }
        Err(format!("proxy {self}: {last}"))
    }
}

/// RFC 1928, without a login. The proxy looks the name up.
fn socks5(s: &mut (impl Read + Write), host: &str, port: u16) -> Result<(), String> {
    let io = |e: std::io::Error| e.to_string();
    s.write_all(&[5, 1, 0]).map_err(io)?;
    let mut two = [0; 2];
    s.read_exact(&mut two).map_err(io)?;
    match two {
        [5, 0] => {}
        [5, _] => return Err("it wants a login, which ShellShip can't give".into()),
        _ => return Err("it is not a SOCKS5 proxy".into()),
    }
    let mut ask = vec![5, 1, 0];
    match host.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(a)) => {
            ask.push(1);
            ask.extend(a.octets());
        }
        Ok(std::net::IpAddr::V6(a)) => {
            ask.push(4);
            ask.extend(a.octets());
        }
        Err(_) => {
            ask.extend([3, u8::try_from(host.len()).map_err(|_| "the host name is too long")?]);
            ask.extend(host.as_bytes());
        }
    }
    ask.extend(port.to_be_bytes());
    s.write_all(&ask).map_err(io)?;
    let mut head = [0; 4];
    s.read_exact(&mut head).map_err(io)?;
    if head[1] != 0 {
        let why = ["", "general failure", "not allowed by its rules", "network unreachable", "host unreachable", "connection refused", "it took too long", "command not supported", "address type not supported"];
        return Err(format!("can't reach {host} port {port}: {}", why.get(head[1] as usize).copied().unwrap_or("unknown error")));
    }
    let rest = match head[3] {
        1 => 4,
        4 => 16,
        3 => {
            let mut n = [0];
            s.read_exact(&mut n).map_err(io)?;
            n[0] as usize
        }
        _ => return Err("it is not a SOCKS5 proxy".into()),
    };
    s.read_exact(&mut vec![0; rest + 2]).map_err(io)
}

fn http(s: &mut (impl Read + Write), host: &str, port: u16) -> Result<(), String> {
    let at = if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") };
    s.write_all(format!("CONNECT {at} HTTP/1.1\r\nHost: {at}\r\n\r\n").as_bytes()).map_err(|e| e.to_string())?;
    // A byte at a time: what follows the empty line is the server's.
    let mut answer = Vec::new();
    while !answer.ends_with(b"\r\n\r\n") {
        let mut b = [0];
        if answer.len() > 16 * 1024 || s.read(&mut b).map_err(|e| e.to_string())? == 0 {
            return Err("it is not an HTTP proxy".into());
        }
        answer.push(b[0]);
    }
    let line = String::from_utf8_lossy(answer.split(|b| *b == b'\r').next().unwrap_or_default()).into_owned();
    let mut words = line.splitn(3, ' ');
    match (words.next(), words.next()) {
        (Some(v), Some(code)) if v.starts_with("HTTP/") => match code {
            c if c.starts_with('2') => Ok(()),
            "407" => Err("it wants a login, which ShellShip can't give".into()),
            _ => Err(format!("can't reach {host} port {port}: {}", words.next().filter(|w| !w.is_empty()).unwrap_or(code))),
        },
        _ => Err("it is not an HTTP proxy".into()),
    }
}

/// When started by ssh as its ProxyCommand: do that, and return the exit status.
pub(crate) fn client_main() -> Option<i32> {
    let mut args = std::env::args().skip(1);
    if args.next()? != FLAG {
        return None;
    }
    let mut run = || -> Result<(), String> {
        let (Some(proxy), Some(host), Some(port)) = (args.next(), args.next(), args.next()) else { return Err("arguments: proxy, host, port".into()) };
        let proxy = Proxy::parse(&proxy).ok_or_else(|| format!("“{proxy}” is not a proxy"))?;
        let port = port.parse().map_err(|_| format!("“{port}” is not a port"))?;
        let mut from = proxy.connect(&host, port)?;
        let mut to = from.try_clone().map_err(|e| e.to_string())?;
        std::thread::spawn(move || {
            let _ = pass(&mut std::io::stdin().lock(), &mut to);
            let _ = to.shutdown(std::net::Shutdown::Write);
        });
        // The end of the server's stream is the end.
        pass(&mut from, &mut std::io::stdout().lock()).map_err(|e| e.to_string())
    };
    Some(match run() {
        Ok(()) => 0,
        Err(e) => {
            // It can have the proxy's own words in it, and be shown in a terminal.
            eprintln!("ssh: {}", e.replace(char::is_control, " "));
            1
        }
    })
}

/// Everything from one to the other, each piece at once.
fn pass(from: &mut impl Read, to: &mut impl Write) -> std::io::Result<()> {
    let mut buf = vec![0; 256 * 1024];
    loop {
        let n = match from.read(&mut buf) {
            Ok(0) => return Ok(()),
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        to.write_all(&buf[..n])?;
        to.flush()?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Answers prepared in advance, and what was sent.
    struct Fake(std::io::Cursor<Vec<u8>>, Vec<u8>);
    impl Read for Fake {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            self.0.read(b)
        }
    }
    impl Write for Fake {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.1.extend(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    fn fake(b: &[u8]) -> Fake {
        Fake(std::io::Cursor::new(b.to_vec()), Vec::new())
    }

    #[test]
    fn addresses() {
        let p = |s: &str| Proxy::parse(s).map(|p| p.to_string());
        assert_eq!(p("proxy.example").as_deref(), Some("socks5://proxy.example:1080"));
        assert_eq!(p(" http://p:3128/ ").as_deref(), Some("http://p:3128"));
        assert_eq!(p("http://p").as_deref(), Some("http://p:8080"));
        assert_eq!(p("socks5://[2001:db8::1]:99").as_deref(), Some("socks5://[2001:db8::1]:99"));
        for bad in ["", "ftp://x", "socks5://", "h:0", "h:x", "-h", "a b", "x';touch y;'", "$(x)", "me:pw@h:1"] {
            assert_eq!(p(bad), None, "{bad}");
        }
    }

    #[test]
    fn socks() {
        let mut s = fake(&[5, 0, 5, 0, 0, 1, 1, 2, 3, 4, 0, 9, b'S']);
        socks5(&mut s, "srv", 22).unwrap();
        assert_eq!(s.1, [&[5, 1, 0, 5, 1, 0, 3, 3][..], b"srv", &[0, 22]].concat());
        let mut next = [0];
        s.read_exact(&mut next).unwrap();
        assert_eq!(&next, b"S", "the server's first byte is still there");
        assert!(socks5(&mut fake(&[5, 0, 5, 5, 0, 1]), "srv", 22).unwrap_err().contains("connection refused"));
        assert!(socks5(&mut fake(&[5, 0xff]), "srv", 22).unwrap_err().contains("login"));
        assert!(socks5(&mut fake(b"HTTP"), "srv", 22).is_err());
        assert!(socks5(&mut fake(&[]), "srv", 22).is_err());
    }

    #[test]
    fn http_connect() {
        let mut s = fake(b"HTTP/1.1 200 OK\r\nX: y\r\n\r\nSSH-2.0");
        http(&mut s, "srv", 22).unwrap();
        assert!(s.1.starts_with(b"CONNECT srv:22 HTTP/1.1\r\n"));
        let mut rest = String::new();
        s.read_to_string(&mut rest).unwrap();
        assert_eq!(rest, "SSH-2.0");
        assert!(http(&mut fake(b"HTTP/1.1 407 Auth\r\n\r\n"), "srv", 22).unwrap_err().contains("login"));
        assert!(http(&mut fake(b"HTTP/1.1 502 Bad Gateway\r\n\r\n"), "srv", 22).unwrap_err().contains("Bad Gateway"));
        assert!(http(&mut fake(b"SSH-2.0-x\r\n\r\n"), "srv", 22).is_err());
    }
}
