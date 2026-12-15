//! Display formats: sizes, dates, natural name order.

use std::cmp::Ordering;

use gtk::glib;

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
    let Some(t) = secs.and_then(|s| glib::DateTime::from_unix_local(s).ok()) else { return String::new() };
    let Ok(now) = glib::DateTime::now_local() else { return String::new() };
    if RELATIVE_DATES.with(Cell::get) {
        let day = |d: &glib::DateTime| (d.year(), d.day_of_year());
        let hm = t.format("%H:%M").map(|s| s.to_string()).unwrap_or_default();
        if day(&t) == day(&now) {
            return format!("Today {hm}");
        }
        if let Ok(y) = now.add_days(-1)
            && day(&t) == day(&y) {
                return format!("Yesterday {hm}");
            }
    }
    t.format("%d %b %Y %H:%M").map(|s| s.to_string()).unwrap_or_default()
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
}
