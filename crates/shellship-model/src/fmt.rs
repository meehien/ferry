//! Display formats: sizes, dates, natural name order.

use std::cmp::Ordering;

use std::cell::Cell;

thread_local! {
    // Settings > General > Files, copied here by `apply` so formatting stays cheap.
    static RELATIVE_DATES: Cell<bool> = const { Cell::new(true) };
    static BINARY_SIZES: Cell<bool> = const { Cell::new(false) };
}

/// Take the date and size formats from the settings.
pub fn apply(s: &crate::settings::Settings) {
    RELATIVE_DATES.with(|c| c.set(s.relative_dates));
    BINARY_SIZES.with(|c| c.set(s.binary_sizes));
}

/// Decimal units (KB = 1000), as file managers on GNOME and KDE show them,
/// or binary ones (KiB = 1024) when chosen in Settings.
pub fn human_size(bytes: u64) -> String {
    size_in(bytes, BINARY_SIZES.with(Cell::get))
}

fn size_in(bytes: u64, binary: bool) -> String {
    let (base, units): (f64, [&str; 5]) =
        if binary { (1024.0, ["B", "KiB", "MiB", "GiB", "TiB"]) } else { (1000.0, ["B", "KB", "MB", "GB", "TB"]) };
    if (bytes as f64) < base {
        return format!("{bytes} B");
    }
    let mut v = bytes as f64;
    let mut u = 0;
    while v >= base && u < units.len() - 1 {
        v /= base;
        u += 1;
    }
    if v < 10.0 { format!("{v:.1} {}", units[u]) } else { format!("{v:.0} {}", units[u]) }
}

/// "Today 09:14", "Yesterday 21:06" or "12 Dec 2026 11:05" (always the full
/// date when relative dates are off in Settings).
pub fn time(secs: Option<i64>) -> String {
    let Some(t) = secs.and_then(local) else { return String::new() };
    let Some(now) = local(now_secs()) else { return String::new() };
    if RELATIVE_DATES.with(Cell::get) {
        let day = |d: &libc::tm| (d.tm_year, d.tm_yday);
        let hm = strftime("%H:%M", &t);
        if day(&t) == day(&now) {
            return format!("Today {hm}");
        }
        // The calendar day before today (not "24 hours ago", which DST can shift).
        let leap = |y: i32| (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
        let yesterday = if now.tm_yday > 0 {
            (now.tm_year, now.tm_yday - 1)
        } else {
            (now.tm_year - 1, if leap(now.tm_year - 1 + 1900) { 365 } else { 364 })
        };
        if day(&t) == yesterday {
            return format!("Yesterday {hm}");
        }
    }
    strftime("%d %b %Y %H:%M", &t)
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// The local broken-down time of a Unix time.
fn local(secs: i64) -> Option<libc::tm> {
    static TZ: std::sync::Once = std::sync::Once::new();
    unsafe extern "C" {
        fn tzset();
    }
    // SAFETY: tzset reads TZ once; localtime_r writes only into `tm`.
    TZ.call_once(|| unsafe { tzset() });
    let t = secs as libc::time_t;
    let mut tm = std::mem::MaybeUninit::<libc::tm>::uninit();
    let ok = unsafe { !libc::localtime_r(&t, tm.as_mut_ptr()).is_null() };
    ok.then(|| unsafe { tm.assume_init() })
}

/// strftime in the process's locale (the front end sets it from the desktop).
fn strftime(format: &str, tm: &libc::tm) -> String {
    let Ok(f) = std::ffi::CString::new(format) else { return String::new() };
    let mut buf = [0u8; 128];
    // SAFETY: the buffer's length is passed; strftime writes at most that much.
    let n = unsafe { libc::strftime(buf.as_mut_ptr().cast(), buf.len(), f.as_ptr(), tm) };
    String::from_utf8_lossy(&buf[..n]).into_owned()
}

/// Case-insensitive order with numbers compared by value: file2 < file10.
pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let mut n = String::new();
                while let Some(c) = x.peek().filter(|c| c.is_ascii_digit()) {
                    n.push(*c);
                    x.next();
                }
                let mut m = String::new();
                while let Some(d) = y.peek().filter(|d| d.is_ascii_digit()) {
                    m.push(*d);
                    y.next();
                }
                let (n2, m2) = (n.trim_start_matches('0'), m.trim_start_matches('0'));
                let o = n2.len().cmp(&m2.len()).then_with(|| n2.cmp(m2));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some(c), Some(d)) => {
                let o = c.to_lowercase().cmp(d.to_lowercase());
                if o != Ordering::Equal {
                    return o;
                }
                x.next();
                y.next();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(human_size(0), "0 B");
        assert_eq!(human_size(999), "999 B");
        assert_eq!(human_size(1000), "1.0 KB");
        assert_eq!(human_size(48_800_000), "49 MB");
        assert_eq!(size_in(1023, true), "1023 B");
        assert_eq!(size_in(1024, true), "1.0 KiB");
        assert_eq!(size_in(48_800_000, true), "47 MiB");
    }

    #[test]
    fn natural_order() {
        let mut v = vec!["file10", "File2", "file1", "a", "B", "file02"];
        v.sort_by(|a, b| natural(a, b));
        assert_eq!(v, ["a", "B", "file1", "File2", "file02", "file10"]);
    }

    #[test]
    fn dates() {
        let now = now_secs();
        assert!(time(Some(now)).starts_with("Today "));
        assert!(time(Some(now - 86_400)).starts_with("Yesterday "));
        // C locale in tests: "%d %b %Y %H:%M".
        let old = time(Some(1_000_000_000));
        assert!(old.contains(" Sep 2001 "), "{old}");
        assert_eq!(time(None), "");
    }
}
