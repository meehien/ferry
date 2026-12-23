//! What a copy leaves out, and what its files and folders get at the target.

use std::borrow::Cow;
use std::path::Path;

use crate::sftp::Attrs;

/// Which files replace one that is there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Replace {
    #[default]
    All,
    /// The ones with a later time.
    Older,
    /// The ones with another size or time.
    Different,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rules {
    pub masks: Masks,
    /// Copy names that start with a dot.
    pub hidden: bool,
    /// Copy folders without any files in them (after the other rules).
    pub empty_folders: bool,
    pub replace: Replace,
    /// Permissions of uploaded files and folders; None: as they are here.
    pub file_mode: Option<u32>,
    pub folder_mode: Option<u32>,
    /// Folders keep their modification times.
    pub folder_times: bool,
    /// Downloads get names that Windows can store too.
    pub safe_names: bool,
    /// Compare each copy with its source, by their checksums.
    pub verify: bool,
}

impl Default for Rules {
    fn default() -> Rules {
        Rules { masks: Masks::default(), hidden: true, empty_folders: true, replace: Replace::All, file_mode: None, folder_mode: None, folder_times: false, safe_names: false, verify: false }
    }
}

impl Rules {
    /// Is a file or folder left out? `path` is relative to the folder that is copied.
    pub fn leaves_out(&self, path: &Path, folder: bool) -> bool {
        let text = path.to_string_lossy();
        self.leaves_out_text(&if cfg!(windows) { text.replace('\\', "/").into() } else { text }, folder)
    }

    /// The same for a path with `/`.
    pub(crate) fn leaves_out_text(&self, path: &str, folder: bool) -> bool {
        let name = path.rsplit('/').next().unwrap_or(path);
        !self.hidden && name.starts_with('.') || self.masks.matches(path, folder)
    }

    /// For the folder `inside` of the one that the masks were written for.
    #[must_use]
    pub fn within(&self, inside: &str) -> Rules {
        let mut r = self.clone();
        if !r.masks.is_empty() {
            r.masks.inside = inside.into();
        }
        r
    }

    /// What a file from a server is called on this computer. On Windows such a
    /// name could be a path, or a part of another file.
    pub(crate) fn local<'a>(&self, name: &'a str) -> Cow<'a, str> {
        if self.safe_names || cfg!(windows) { safe_name(name).into() } else { name.into() }
    }

    /// Does every file and folder go, as it is? Then the transfer needs no list of them.
    pub fn plain(&self) -> bool {
        *self == Rules::default()
    }

    /// Does a file replace the one that is there?
    pub fn replaces(&self, new: (u64, Option<u32>), old: (u64, Option<u32>)) -> bool {
        match (self.replace, new.1, old.1) {
            (Replace::All, ..) => true,
            (Replace::Older, Some(n), Some(o)) => n > o,
            (Replace::Different, Some(n), Some(o)) => new.0 != old.0 || n != o,
            // A time that is not known tells nothing.
            _ => true,
        }
    }

    pub(crate) fn replaces_attrs(&self, new: &Attrs, old: &Attrs) -> bool {
        self.replaces((new.size.unwrap_or(0), new.mtime), (old.size.unwrap_or(0), old.mtime))
    }
}

/// Can Windows store it as it is?
#[must_use]
pub fn can_be_here(name: &str) -> bool {
    // A `%` is only special to `safe_name`.
    let name = name.replace('%', "_");
    safe_name(&name) == name
}

/// A name that Windows and its file systems can store: `a:b` is `a%3Ab`. Two
/// names never become the same one.
pub fn safe_name(name: &str) -> String {
    let stem = name.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let numbered = |p| stem.strip_prefix(p).is_some_and(|n| matches!(n, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"));
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || numbered("COM") || numbered("LPT");
    let mut out = String::with_capacity(name.len());
    for (i, c) in name.char_indices() {
        let rest = &name.as_bytes()[i + c.len_utf8()..];
        let bad = match c {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' | '\\' => true,
            '.' | ' ' => rest.is_empty(),
            '%' => rest.len() > 1 && rest[..2].iter().all(u8::is_ascii_hexdigit),
            _ => (c as u32) < 32 || i == 0 && device,
        };
        if bad { out.push_str(&format!("%{:02X}", c as u32)) } else { out.push(c) }
    }
    out
}

/// Names to leave out, as in `*.log; .git/; /build; docs/**/*.tmp`:
/// `*` and `?` stay within a name, `**` crosses folders, `[a-z]` is one of
/// these. With a `/` at the end only folders match, and with one elsewhere the
/// path from the copied folder on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Masks {
    all: Vec<Mask>,
    /// The folder that is copied is this one of the folder that the paths count from.
    inside: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Mask {
    pattern: Vec<char>,
    path: bool,
    folders: bool,
}

impl Masks {
    pub fn parse(text: &str) -> Masks {
        let mask = |m: &str| {
            let bare = m.trim_end_matches('/');
            let pattern = bare.trim_start_matches('/');
            (!pattern.is_empty()).then(|| Mask { pattern: pattern.chars().collect(), path: bare.contains('/'), folders: bare.len() < m.len() })
        };
        Masks { all: text.split([';', '\n']).map(str::trim).filter_map(mask).collect(), inside: String::new() }
    }

    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    pub fn matches(&self, path: &str, folder: bool) -> bool {
        let between = if self.inside.is_empty() { "" } else { "/" };
        let whole: Vec<char> = self.inside.chars().chain(between.chars()).chain(path.chars()).collect();
        let name = whole.rsplit(|c| *c == '/').next().unwrap_or(&[]);
        self.all.iter().any(|m| (folder || !m.folders) && wild(&m.pattern, if m.path { &whole } else { name }))
    }
}

/// The text to [`Masks::parse`].
impl std::fmt::Display for Masks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (i, m) in self.all.iter().enumerate() {
            let pattern: String = m.pattern.iter().collect();
            let (between, start) = (if i > 0 { "; " } else { "" }, if m.path && !pattern.contains('/') { "/" } else { "" });
            write!(f, "{between}{start}{pattern}{}", if m.folders { "/" } else { "" })?;
        }
        Ok(())
    }
}

/// Every pair of positions is looked at once, so no pattern takes long.
pub(crate) fn wild(pattern: &[char], text: &[char]) -> bool {
    // reached[t]: the pattern so far matches the first t characters.
    let mut reached = vec![false; text.len() + 1];
    reached[0] = true;
    let mut p = 0;
    while p < pattern.len() {
        let mut next = vec![false; text.len() + 1];
        match pattern[p] {
            '*' => {
                let across = pattern.get(p + 1) == Some(&'*');
                p += 1 + across as usize;
                // "**/" is also no folder at all.
                let none = across && pattern.get(p) == Some(&'/');
                let mut on = false;
                for t in 0..=text.len() {
                    on = reached[t] || on && t > 0 && (across || text[t - 1] != '/');
                    next[t] = on;
                }
                if none {
                    for t in (0..=text.len()).rev() {
                        next[t] = reached[t] || t > 0 && text[t - 1] == '/' && next[t - 1];
                    }
                    p += 1;
                }
            }
            c => {
                let (end, one): (usize, Box<dyn Fn(char) -> bool>) = match (c, class(&pattern[p..])) {
                    ('?', _) => (p + 1, Box::new(|t| t != '/')),
                    ('[', Some((len, not, set))) => (p + len, Box::new(move |t| t != '/' && set.iter().any(|(a, b)| (*a..=*b).contains(&t)) != not)),
                    _ => (p + 1, Box::new(move |t| t == c)),
                };
                for t in 1..=text.len() {
                    next[t] = reached[t - 1] && one(text[t - 1]);
                }
                p = end;
            }
        }
        reached = next;
    }
    reached[text.len()]
}

/// "[a-z_]" or "[!0-9]": its length, whether it is negated, and its ranges.
pub(crate) fn class(p: &[char]) -> Option<(usize, bool, Vec<(char, char)>)> {
    if p.first() != Some(&'[') {
        return None;
    }
    let not = matches!(p.get(1), Some('!' | '^'));
    let start = 1 + not as usize;
    let end = (start + 1..p.len()).find(|i| p[*i] == ']')?;
    let (mut set, mut i) = (Vec::new(), start);
    while i < end {
        let range = i + 2 < end && p[i + 1] == '-';
        set.push((p[i], if range { p[i + 2] } else { p[i] }));
        i += if range { 3 } else { 1 };
    }
    Some((end + 1, not, set))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks() {
        let m = Masks::parse("*.log; .git/ ;/build; docs/**/*.tmp;[a-c]?.x\n**/cache/*;;a[;é*");
        for (path, folder) in [
            ("a.log", false), ("x/y/b.log", false), (".git", true), ("x/.git", true), ("build", true), ("build", false),
            ("docs/a.tmp", false), ("docs/x/y/a.tmp", false), ("b1.x", false), ("cache/z", false), ("x/y/cache/z", false), ("a[", false), ("é.txt", false),
        ] {
            assert!(m.matches(path, folder), "{path}");
        }
        for (path, folder) in [
            ("a.logs", false), (".git", false), ("x/build", true), ("docs", true), ("other/docs/a.tmp", false), ("docsa.tmp", false),
            ("d1.x", false), ("b12.x", false), ("mycache/z", false), ("cache", true), ("cache/z/y", false),
        ] {
            assert!(!m.matches(path, folder), "{path}");
        }
        assert_eq!(Masks::parse(&m.to_string()), m);
        let r = Rules { masks: m, ..Rules::default() }.within("docs/x");
        assert!(r.leaves_out(Path::new("a.tmp"), false) && r.leaves_out(Path::new("a.log"), false) && !r.leaves_out(Path::new("build"), true));
        assert_eq!(Masks::parse("/build/;a/b;*.o").to_string(), "/build/; a/b; *.o");
        assert!(Masks::parse(" ; / ").is_empty());
        assert!(Masks::parse("[!0-9]").matches("a", false) && !Masks::parse("[!0-9]").matches("5", false));
        // No pattern makes it slow.
        let text = "a".repeat(200);
        assert!(!Masks::parse(&format!("{}b", "*a".repeat(60))).matches(&text, false));
    }

    #[test]
    fn names_for_windows() {
        for (name, safe) in [
            ("a:b?.txt", "a%3Ab%3F.txt"), ("a%3Ab", "a%253Ab"), ("100%", "100%"), ("50% off", "50% off"), ("end.", "end%2E"), ("end ", "end%20"), ("a\\b", "a%5Cb"),
            ("con", "%63on"), ("Aux.txt", "%41ux.txt"), ("com1", "%63om1"), ("com", "com"), ("console", "console"), ("é\u{1}", "é%01"), (".env", ".env"),
        ] {
            assert_eq!(safe_name(name), safe);
        }
        let r = Rules { safe_names: true, ..Rules::default() };
        assert_eq!(r.local("b?"), "b%3F");
        assert_eq!(Rules::default().local("a:"), if cfg!(windows) { "a%3A" } else { "a:" });
    }

    #[test]
    fn rules() {
        let r = Rules { hidden: false, masks: Masks::parse("*.o"), ..Rules::default() };
        assert!(!r.plain() && Rules::default().plain());
        assert!(r.leaves_out(Path::new("x/.env"), false) && r.leaves_out(Path::new("a.o"), false) && !r.leaves_out(Path::new("a.c"), false));
        let older = Rules { replace: Replace::Older, ..Rules::default() };
        assert!(older.replaces((1, Some(5)), (9, Some(4))) && !older.replaces((1, Some(5)), (9, Some(5))));
        assert!(older.replaces((1, None), (9, Some(4))));
        let other = Rules { replace: Replace::Different, ..Rules::default() };
        assert!(!other.replaces((1, Some(5)), (1, Some(5))) && other.replaces((2, Some(5)), (1, Some(5))) && other.replaces((1, Some(4)), (1, Some(5))));
    }
}
