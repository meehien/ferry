//! Display formats: sizes, dates, natural name order.

use std::cmp::Ordering;

use gtk::glib;

/// Decimal units, as file managers on GNOME and KDE show them.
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

/// "Today 09:14", "Yesterday 21:06" or "12 Dec 2026 11:05".
pub fn time(secs: Option<i64>) -> String {
    let Some(t) = secs.and_then(|s| glib::DateTime::from_unix_local(s).ok()) else { return String::new() };
    let Ok(now) = glib::DateTime::now_local() else { return String::new() };
    let day = |d: &glib::DateTime| (d.year(), d.day_of_year());
    let hm = t.format("%H:%M").map(|s| s.to_string()).unwrap_or_default();
    if day(&t) == day(&now) {
        return format!("Today {hm}");
    }
    if let Ok(y) = now.add_days(-1)
        && day(&t) == day(&y) {
            return format!("Yesterday {hm}");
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
    }

    #[test]
    fn natural_order() {
        let mut v = vec!["file10", "File2", "file1", "a", "B", "file02"];
        v.sort_by(|a, b| natural(a, b));
        assert_eq!(v, ["a", "B", "file1", "File2", "file02", "file10"]);
    }
}
