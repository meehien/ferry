//! The subset of GLib's GKeyFile that ShellShip's settings use, with the same file
//! format, so settings.ini written by earlier versions (through GLib) reads
//! back unchanged: `[group]`, `key=value`, `#` comments, escapes `\s \n \t \r
//! \\`, string lists separated by `;` (escaped `\;`), booleans true/false/1/0.
//! Setters take `&self`, as GLib's do.

use std::cell::RefCell;
use std::path::Path;

/// A group's name and its key-value pairs, in file order.
type Group = (String, Vec<(String, String)>);

#[derive(Default)]
pub struct KeyFile {
    groups: RefCell<Vec<Group>>,
}

/// A missing group or key, or a value of the wrong type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Missing;

impl KeyFile {
    pub fn new() -> KeyFile {
        KeyFile::default()
    }

    pub fn load(path: impl AsRef<Path>) -> std::io::Result<KeyFile> {
        Ok(KeyFile::parse(&std::fs::read_to_string(path)?))
    }

    pub fn parse(text: &str) -> KeyFile {
        let kf = KeyFile::new();
        let mut group: Option<String> = None;
        for line in text.lines() {
            let line = line.trim_start();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.trim_end().strip_suffix(']')) {
                kf.ensure_group(name);
                group = Some(name.to_string());
            } else if let (Some(g), Some((k, v))) = (&group, line.split_once('=')) {
                kf.set_value(g, k.trim_end(), v.trim_start());
            }
        }
        kf
    }

    fn ensure_group(&self, group: &str) {
        let mut g = self.groups.borrow_mut();
        if !g.iter().any(|(n, _)| n == group) {
            g.push((group.to_string(), Vec::new()));
        }
    }

    /// The raw (still escaped) value.
    pub fn value(&self, group: &str, key: &str) -> Result<String, Missing> {
        let g = self.groups.borrow();
        let (_, entries) = g.iter().find(|(n, _)| n == group).ok_or(Missing)?;
        // A later duplicate key wins, as in GLib.
        entries.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v.clone()).ok_or(Missing)
    }

    pub fn set_value(&self, group: &str, key: &str, value: &str) {
        self.ensure_group(group);
        let mut g = self.groups.borrow_mut();
        let (_, entries) = g.iter_mut().find(|(n, _)| n == group).expect("group just ensured");
        match entries.iter_mut().find(|(k, _)| k == key) {
            Some(e) => e.1 = value.to_string(),
            None => entries.push((key.to_string(), value.to_string())),
        }
    }

    pub fn groups(&self) -> Vec<String> {
        self.groups.borrow().iter().map(|(n, _)| n.clone()).collect()
    }

    pub fn has_group(&self, group: &str) -> bool {
        self.groups.borrow().iter().any(|(n, _)| n == group)
    }

    pub fn keys(&self, group: &str) -> Result<Vec<String>, Missing> {
        let g = self.groups.borrow();
        let (_, entries) = g.iter().find(|(n, _)| n == group).ok_or(Missing)?;
        let mut keys: Vec<String> = Vec::new();
        for (k, _) in entries {
            if !keys.contains(k) {
                keys.push(k.clone());
            }
        }
        Ok(keys)
    }

    pub fn string(&self, group: &str, key: &str) -> Result<String, Missing> {
        unescape(&self.value(group, key)?, None).map(|mut v| v.pop().unwrap_or_default())
    }

    pub fn string_list(&self, group: &str, key: &str) -> Result<Vec<String>, Missing> {
        unescape(&self.value(group, key)?, Some(';'))
    }

    pub fn boolean(&self, group: &str, key: &str) -> Result<bool, Missing> {
        match self.value(group, key)?.trim_end() {
            "true" | "1" => Ok(true),
            "false" | "0" => Ok(false),
            _ => Err(Missing),
        }
    }

    pub fn integer(&self, group: &str, key: &str) -> Result<i32, Missing> {
        self.value(group, key)?.trim().parse().map_err(|_| Missing)
    }

    pub fn set_string(&self, group: &str, key: &str, value: &str) {
        self.set_value(group, key, &escape(value, None));
    }

    pub fn set_string_list(&self, group: &str, key: &str, items: &[&str]) {
        let raw: String = items.iter().map(|i| escape(i, Some(';')) + ";").collect();
        self.set_value(group, key, &raw);
    }

    pub fn set_boolean(&self, group: &str, key: &str, value: bool) {
        self.set_value(group, key, if value { "true" } else { "false" });
    }

    pub fn set_integer(&self, group: &str, key: &str, value: i32) {
        self.set_value(group, key, &value.to_string());
    }

    /// The file's text: groups in order, separated by a blank line, as GLib writes them.
    pub fn to_data(&self) -> String {
        let g = self.groups.borrow();
        let mut out = String::new();
        for (i, (name, entries)) in g.iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            out.push_str(&format!("[{name}]\n"));
            for (k, v) in entries {
                out.push_str(&format!("{k}={v}\n"));
            }
        }
        out
    }

    pub fn save_to_file(&self, path: impl AsRef<Path>) -> std::io::Result<()> {
        // Write a sibling, then rename: a crash never leaves half a file.
        let path = path.as_ref();
        let tmp = path.with_extension(format!("tmp{}", std::process::id()));
        std::fs::write(&tmp, self.to_data())?;
        std::fs::rename(&tmp, path)
    }
}

fn escape(s: &str, separator: Option<char>) -> String {
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            ' ' if i == 0 => out.push_str("\\s"),
            c if Some(c) == separator => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out
}

/// Unescape a raw value; with a separator, split it into list items (a final
/// separator ends the list instead of starting an empty item).
fn unescape(raw: &str, separator: Option<char>) -> Result<Vec<String>, Missing> {
    let mut items = Vec::new();
    let mut cur = String::new();
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('s') => cur.push(' '),
                Some('n') => cur.push('\n'),
                Some('t') => cur.push('\t'),
                Some('r') => cur.push('\r'),
                Some('\\') => cur.push('\\'),
                Some(c) if Some(c) == separator => cur.push(c),
                // GLib refuses other escapes in strings but keeps them in lists.
                Some(c) if separator.is_some() => {
                    cur.push('\\');
                    cur.push(c);
                }
                _ => return Err(Missing),
            },
            c if Some(c) == separator => items.push(std::mem::take(&mut cur)),
            c => cur.push(c),
        }
    }
    if separator.is_none() || !cur.is_empty() {
        items.push(cur);
    }
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "[appearance]\ntheme=shellship-dark\nzebra=true\nlist-text=95\n\n[places]\nfavorites=local|/etc;sftp|staging-box||/srv/www;\nfavorite-names=\n# comment\nempty=\n\n[colors:shellship-dark]\naccent=#0058d0\n";

    #[test]
    fn reads_glib_files() {
        let kf = KeyFile::parse(FILE);
        assert_eq!(kf.groups(), ["appearance", "places", "colors:shellship-dark"]);
        assert_eq!(kf.string("appearance", "theme").unwrap(), "shellship-dark");
        assert!(kf.boolean("appearance", "zebra").unwrap());
        assert_eq!(kf.integer("appearance", "list-text").unwrap(), 95);
        assert_eq!(kf.string_list("places", "favorites").unwrap(), ["local|/etc", "sftp|staging-box||/srv/www"]);
        assert!(kf.string_list("places", "favorite-names").unwrap().is_empty());
        assert_eq!(kf.keys("colors:shellship-dark").unwrap(), ["accent"]);
        assert_eq!(kf.string("places", "missing"), Err(Missing));
        assert_eq!(kf.boolean("appearance", "theme"), Err(Missing));
    }

    #[test]
    fn round_trips() {
        let kf = KeyFile::new();
        kf.set_string("a", "s", " lead\ttab\nline\\back;semi");
        kf.set_string_list("a", "l", &["x;y", " z", "", "w\\"]);
        kf.set_boolean("b", "on", true);
        kf.set_integer("b", "n", -3);
        let back = KeyFile::parse(&kf.to_data());
        assert_eq!(back.string("a", "s").unwrap(), " lead\ttab\nline\\back;semi");
        assert_eq!(back.string_list("a", "l").unwrap(), ["x;y", " z", "", "w\\"]);
        assert!(back.boolean("b", "on").unwrap());
        assert_eq!(back.integer("b", "n").unwrap(), -3);
        assert_eq!(kf.to_data(), "[a]\ns=\\slead\\ttab\\nline\\\\back;semi\nl=x\\;y;\\sz;;w\\\\;\n\n[b]\non=true\nn=-3\n");
    }

    #[test]
    fn glib_list_escapes() {
        // Written by the old set_list (GLib format): \; inside an item, \s at its start.
        let kf = KeyFile::parse("[g]\nk=a\\;b;\\sc;d\n");
        assert_eq!(kf.string_list("g", "k").unwrap(), ["a;b", " c", "d"]);
    }
}
