//! Keyboard shortcuts as text: "Ctrl+Alt+M" in the settings and for Qt,
//! "<Control><Alt>m" for GTK.

use std::fmt;

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Shortcut {
    ctrl: bool,
    alt: bool,
    shift: bool,
    meta: bool,
    /// "M", "F5", "Home" or a character like ",".
    key: String,
}

/// Keys with a name: ours and Qt's, then GTK's.
const NAMED: &[(&str, &str)] = &[
    ("Insert", "Insert"), ("Home", "Home"), ("End", "End"), ("PgUp", "Page_Up"), ("PgDown", "Page_Down"), ("Up", "Up"), ("Down", "Down"), ("Left", "Left"), ("Right", "Right"),
    ("Space", "space"), ("Return", "Return"), ("Backspace", "BackSpace"), ("Del", "Delete"), ("Pause", "Pause"), (",", "comma"), (".", "period"), ("-", "minus"), ("=", "equal"),
    ("/", "slash"), ("\\", "backslash"), (";", "semicolon"), ("'", "apostrophe"), ("[", "bracketleft"), ("]", "bracketright"), ("`", "grave"), ("?", "question"), ("#", "numbersign"), (">", "greater"), ("<", "less"),
];

const OTHER_NAMES: &[(&str, &str)] = &[("Delete", "Del"), ("PageUp", "PgUp"), ("PageDown", "PgDown"), ("Enter", "Return"), ("Ins", "Insert")];

impl Shortcut {
    /// Reads "Ctrl+Alt+M" and "<Control><Alt>m".
    pub fn parse(text: &str) -> Result<Shortcut, String> {
        let s = Self::any(text)?;
        if !(s.ctrl || s.alt || s.meta || function_key(&s.key)) {
            return Err(format!("Add Ctrl or Alt: {} alone is for typing.", s.key));
        }
        Ok(s)
    }

    /// Also a key alone, as "Space".
    pub fn any(text: &str) -> Result<Shortcut, String> {
        let wrong = || "Enter keys like Ctrl+Alt+M or Ctrl+Shift+F9.".to_string();
        let text = text.trim();
        let text = if text.starts_with('<') && text.len() > 1 { text.replace('<', "").replace('>', "+") } else { text.into() };
        let mut s = Shortcut::default();
        let mut rest = text.as_str();
        // A modifier is followed by a +, and the key itself can be one.
        while let Some((word, after)) = rest.split_once('+').filter(|(w, a)| !w.is_empty() && !a.is_empty()) {
            match word.trim().to_ascii_lowercase().as_str() {
                "ctrl" | "control" | "primary" => s.ctrl = true,
                "alt" => s.alt = true,
                "shift" => s.shift = true,
                "meta" | "super" | "win" => s.meta = true,
                _ => return Err(wrong()),
            }
            rest = after;
        }
        let key = rest.trim();
        let other = OTHER_NAMES.iter().find(|(o, _)| o.eq_ignore_ascii_case(key)).map_or(key, |(_, n)| n);
        s.key = if key.len() == 1 && key.as_bytes()[0].is_ascii_alphanumeric() {
            key.to_ascii_uppercase()
        } else if function_key(key) {
            key.to_ascii_uppercase()
        } else {
            NAMED.iter().find(|(n, g)| n.eq_ignore_ascii_case(other) || g.eq_ignore_ascii_case(other)).ok_or_else(wrong)?.0.into()
        };
        Ok(s)
    }

    pub fn for_gtk(&self) -> String {
        let key = NAMED.iter().find(|(n, _)| *n == self.key).map_or_else(|| if self.key.len() == 1 { self.key.to_ascii_lowercase() } else { self.key.clone() }, |(_, g)| g.to_string());
        let mods = [(self.ctrl, "<Control>"), (self.alt, "<Alt>"), (self.shift, "<Shift>"), (self.meta, "<Super>")];
        mods.iter().filter(|(on, _)| *on).map(|(_, t)| *t).collect::<String>() + &key
    }
}

fn function_key(k: &str) -> bool {
    k.strip_prefix(['F', 'f']).and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| (1..=24).contains(&n))
}

impl fmt::Display for Shortcut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (on, name) in [(self.meta, "Meta+"), (self.ctrl, "Ctrl+"), (self.alt, "Alt+"), (self.shift, "Shift+")] {
            if on {
                f.write_str(name)?;
            }
        }
        f.write_str(&self.key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_ways() {
        for (typed, text, gtk) in [
            ("ctrl + alt+m", "Ctrl+Alt+M", "<Control><Alt>m"),
            ("Shift+Ctrl+F9", "Ctrl+Shift+F9", "<Control><Shift>F9"),
            ("F12", "F12", "F12"),
            ("Alt+PageUp", "Alt+PgUp", "<Alt>Page_Up"),
            ("Ctrl+,", "Ctrl+,", "<Control>comma"),
            ("super+1", "Meta+1", "<Super>1"),
            ("Ctrl+>", "Ctrl+>", "<Control>greater"),
            ("Ctrl+<", "Ctrl+<", "<Control>less"),
        ] {
            let s = Shortcut::parse(typed).unwrap();
            assert_eq!((s.to_string(), s.for_gtk()), (text.to_string(), gtk.to_string()));
            assert_eq!(Shortcut::parse(gtk).unwrap(), s);
            assert_eq!(Shortcut::parse(text).unwrap(), s);
        }
        for bad in ["", "M", "Shift+A", "Ctrl+", "Ctrl", "Hyper+A", "Ctrl+AB", "F0", "Ctrl+A+B"] {
            assert!(Shortcut::parse(bad).is_err(), "{bad}");
        }
    }
}
