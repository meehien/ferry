//! Display formats: sizes, dates, natural name order.

use std::cmp::Ordering;

use std::cell::Cell;

thread_local! {
    // Settings > Files, copied here by `apply` so formatting stays cheap.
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

const UNITS: [[&str; 5]; 2] = [["B", "KB", "MB", "GB", "TB"], ["B", "KiB", "MiB", "GiB", "TiB"]];

fn size_in(bytes: u64, binary: bool) -> String {
    let (base, units) = (if binary { 1024.0 } else { 1000.0 }, UNITS[usize::from(binary)]);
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

/// "2026-12-22 17:31:05".
pub(crate) fn stamp(secs: i64) -> String {
    local(secs).map(|t| strftime("%Y-%m-%d %H:%M:%S", &t)).unwrap_or_default()
}

/// In the form of strftime.
pub(crate) fn date_as(format: &str, secs: i64) -> String {
    local(secs).map(|t| strftime(format, &t)).unwrap_or_default()
}

pub(crate) fn binary_sizes() -> bool {
    BINARY_SIZES.with(Cell::get)
}

/// `n` times the unit of this power: "100 MB".
pub(crate) fn round_size(n: u64, power: u32, binary: bool) -> String {
    format!("{n} {}", UNITS[usize::from(binary)][power as usize])
}

/// The start of a day like 2026-01-31.
pub(crate) fn day(text: &str) -> Option<i64> {
    let mut parts = text.split('-').map(|n| n.parse::<i32>().ok());
    let (Some(Some(y)), Some(Some(m)), Some(Some(d)), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else { return None };
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || !(1900..10_000).contains(&y) {
        return None;
    }
    // SAFETY: all zero is a valid tm; mktime reads and corrects it.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    (tm.tm_year, tm.tm_mon, tm.tm_mday, tm.tm_isdst) = (y - 1900, m - 1, d, -1);
    let t = unsafe { libc::mktime(&mut tm) as i64 };
    // The 31st of February would be a day in March.
    (tm.tm_mday == d).then_some(t)
}

/// The periods for groups by date, newest first: from when, and the name.
pub(crate) fn periods(now: i64) -> Vec<(i64, String)> {
    let Some(today) = local(now) else { return vec![(i64::MIN, "Any Date".into())] };
    let start = |year: i32, month: i32, day: i32| {
        // SAFETY: all zero is a valid tm; mktime reads and corrects it.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        (tm.tm_year, tm.tm_mon, tm.tm_mday, tm.tm_isdst) = (year, month, day, -1);
        unsafe { libc::mktime(&mut tm) as i64 }
    };
    let day = |back: i32| start(today.tm_year, today.tm_mon, today.tm_mday - back);
    let mut all = vec![(day(-1), "After Today".to_string()), (day(0), "Today".into()), (day(1), "Yesterday".into()), (day(7), "Previous 7 Days".into()), (day(30), "Previous 30 Days".into())];
    let months = (0..=today.tm_mon).rev().map(|m| {
        let from = start(today.tm_year, m, 1);
        (from, local(from).map(|t| strftime("%B", &t)).unwrap_or_default())
    });
    let years = (70..=today.tm_year).rev().map(|y| (start(y, 0, 1), (y + 1900).to_string()));
    for p in months.chain(years).chain([(i64::MIN, "Before 1970".into())]) {
        if all.last().is_some_and(|l| p.0 < l.0) {
            all.push(p);
        }
    }
    all
}

pub(crate) fn now_secs() -> i64 {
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
    fn periods_of_time() {
        // 22 December 2026, about noon: 30 days before it is in November.
        let names = |now: i64| periods(now).into_iter().map(|p| p.1).collect::<Vec<_>>();
        let december = names(1_797_940_800);
        assert_eq!(december[..5], ["After Today", "Today", "Yesterday", "Previous 7 Days", "Previous 30 Days"]);
        assert_eq!((december.len(), december[december.len() - 1].as_str()), (5 + 11 + 56 + 1, "Before 1970"));
        assert_eq!(december[16], "2025");
        // 10 January 2027: the 30 days begin in December.
        let january = names(1_799_582_400);
        assert_eq!(january[5], "2026");
        assert!(periods(1_797_940_800).windows(2).all(|w| w[1].0 < w[0].0));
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
