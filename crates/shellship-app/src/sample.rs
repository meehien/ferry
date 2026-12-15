//! Sample listings for the look-and-feel prototype (replaced by real
//! local/SFTP listings later in M1).

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: &'static str,
    pub is_dir: bool,
    pub size: u64,
    pub modified: &'static str,
    pub perms: &'static str,
}

const fn d(name: &'static str, modified: &'static str, perms: &'static str) -> Entry {
    Entry { name, is_dir: true, size: 0, modified, perms }
}
const fn f(name: &'static str, size: u64, modified: &'static str, perms: &'static str) -> Entry {
    Entry { name, is_dir: false, size, modified, perms }
}

pub fn local_project() -> Vec<Entry> {
    vec![
        d(".git", "Today 09:12", "drwxr-xr-x"),
        d("assets", "Yesterday 18:40", "drwxr-xr-x"),
        d("config", "12 Dec 2026 11:03", "drwxr-xr-x"),
        d("docs", "02 Dec 2026 16:27", "drwxr-xr-x"),
        d("public", "Today 08:55", "drwxr-xr-x"),
        d("src", "Today 09:10", "drwxr-xr-x"),
        d("tests", "Yesterday 17:02", "drwxr-xr-x"),
        f(".env", 1_204, "10 Dec 2026 14:21", "-rw-------"),
        f(".gitignore", 412, "28 Nov 2026 10:05", "-rw-r--r--"),
        f("Cargo.lock", 98_304, "Today 09:10", "-rw-r--r--"),
        f("Cargo.toml", 1_877, "Today 09:09", "-rw-r--r--"),
        f("deploy.sh", 3_516, "11 Dec 2026 19:44", "-rwxr-xr-x"),
        f("docker-compose.yml", 2_048, "05 Dec 2026 12:30", "-rw-r--r--"),
        f("LICENSE", 35_149, "01 Oct 2026 09:00", "-rw-r--r--"),
        f("logo.png", 248_211, "20 Nov 2026 15:12", "-rw-r--r--"),
        f("README.md", 7_932, "Yesterday 18:41", "-rw-r--r--"),
        f("release-2026-12-14.tar.gz", 48_771_072, "Yesterday 21:05", "-rw-r--r--"),
        f("schema.sql", 22_410, "09 Dec 2026 13:37", "-rw-r--r--"),
    ]
}

pub fn remote_webroot() -> Vec<Entry> {
    vec![
        d("assets", "Today 09:14", "drwxr-xr-x"),
        d("cache", "Today 09:20", "drwxrwxr-x"),
        d("config", "12 Dec 2026 11:05", "drwxr-x---"),
        d("logs", "Today 09:21", "drwxrwxr-x"),
        d("public", "Today 09:14", "drwxr-xr-x"),
        d("releases", "Yesterday 21:06", "drwxr-xr-x"),
        d("storage", "08 Dec 2026 07:59", "drwxrwxr-x"),
        d("vendor", "11 Dec 2026 19:47", "drwxr-xr-x"),
        f(".env", 1_310, "10 Dec 2026 14:25", "-rw-------"),
        f(".htaccess", 645, "17 Oct 2026 08:31", "-rw-r--r--"),
        f("composer.json", 2_266, "11 Dec 2026 19:46", "-rw-r--r--"),
        f("composer.lock", 301_998, "11 Dec 2026 19:46", "-rw-r--r--"),
        f("deploy.log", 1_843_200, "Yesterday 21:08", "-rw-r--r--"),
        f("favicon.ico", 15_086, "02 Mar 2026 12:00", "-rw-r--r--"),
        f("index.php", 1_731, "11 Dec 2026 19:47", "-rw-r--r--"),
        f("maintenance.html", 4_096, "30 Jun 2026 22:10", "-rw-r--r--"),
        f("robots.txt", 72, "02 Mar 2026 12:00", "-rw-r--r--"),
        f("sitemap.xml", 58_221, "Today 03:00", "-rw-r--r--"),
    ]
}

pub fn remote_staging() -> Vec<Entry> {
    vec![
        d("backups", "Today 04:00", "drwx------"),
        d("app", "Today 08:30", "drwxr-xr-x"),
        f("nginx.conf", 3_904, "03 Dec 2026 10:12", "-rw-r--r--"),
        f("db-dump-2026-12-15.sql.gz", 734_003_200, "Today 04:12", "-rw-r-----"),
    ]
}

pub fn downloads() -> Vec<Entry> {
    vec![
        f("archlinux-2026.12.01-x86_64.iso", 1_342_177_280, "02 Dec 2026 09:30", "-rw-r--r--"),
        f("invoice-1042.pdf", 88_310, "14 Dec 2026 16:02", "-rw-r--r--"),
        f("screenshot.png", 412_905, "Today 07:41", "-rw-r--r--"),
    ]
}

/// Human-readable size, as file managers show it.
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let mut v = bytes as f64;
    let mut u = 0;
    while v >= 1000.0 && u < UNITS.len() - 1 {
        v /= 1000.0;
        u += 1;
    }
    if v < 10.0 { format!("{v:.1} {}", UNITS[u]) } else { format!("{v:.0} {}", UNITS[u]) }
}

#[cfg(test)]
mod tests {
    #[test]
    fn sizes() {
        assert_eq!(super::human_size(72), "72 B");
        assert_eq!(super::human_size(1_731), "1.7 KB");
        assert_eq!(super::human_size(48_771_072), "49 MB");
        assert_eq!(super::human_size(1_342_177_280), "1.3 GB");
    }
}
