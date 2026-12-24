//! What a tab can have of its own: a name, a colour, and a pin that keeps it
//! from being closed. It is stored in front of the location in the session
//! and in workspaces.

use std::cell::RefCell;
use std::rc::Rc;

use crate::options::{Row, Shape};
use crate::settings;
use crate::tool::{self, News, Tell, Tool};
use crate::vfs::Location;

/// Id, label and colour.
pub const COLOURS: [(&str, &str, &str); 6] =
    [("red", "Red", "#e5534b"), ("orange", "Orange", "#e0823d"), ("yellow", "Yellow", "#d4a72c"), ("green", "Green", "#57ab5a"), ("blue", "Blue", "#539bf5"), ("purple", "Purple", "#b083f0")];

/// Ways to show the colour, for Settings.
pub const STYLES: &[(&str, &str)] = &[("bar", "Bar at the edge"), ("bar-tint", "Bar and tint"), ("frame", "Frame"), ("frame-tint", "Frame and tint")];

/// What the chosen way draws. The first is the usual one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Style {
    /// A bar at the start of the tab; otherwise a frame.
    pub bar: bool,
    /// A little of the colour in the whole tab.
    pub tint: bool,
}

pub fn style() -> Style {
    settings::peek(|s| Style { bar: !s.tab_colours.starts_with("frame"), tint: s.tab_colours.ends_with("-tint") })
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Look {
    pub pinned: bool,
    /// An id from [`COLOURS`], or empty.
    pub colour: String,
    /// Empty: the name of the computer or server.
    pub name: String,
}

impl Look {
    pub fn rgb(&self) -> Option<&'static str> {
        COLOURS.iter().find(|c| c.0 == self.colour).map(|c| c.2)
    }

    /// The text for a tab at `loc`.
    pub fn title(&self, loc: &Location) -> String {
        if self.name.is_empty() { crate::browser::device_name(loc) } else { self.name.clone() }
    }

    /// The sign of a tab with a pin, in its colour, `size` pixels high and wide: RGBA, premultiplied.
    pub fn badge(&self, size: usize) -> Option<Vec<u8>> {
        if !self.pinned {
            return None;
        }
        let rgb = u32::from_str_radix(self.rgb().unwrap_or("#8a8a8a").trim_start_matches('#'), 16).unwrap_or(0);
        // In a square of 16 x 16.
        let inside = |x: f32, y: f32| {
            let part = |l: f32, r: f32, t: f32, b: f32| (l..r).contains(&x) && (t..b).contains(&y);
            part(4.0, 12.0, 1.5, 3.5) || part(5.5, 10.5, 3.5, 8.0) || part(3.0, 13.0, 8.0, 10.0) || part(7.4, 8.6, 10.0, 15.0)
        };
        const PARTS: usize = 4;
        let at = |i: usize, part: usize| (i as f32 + (part as f32 + 0.5) / PARTS as f32) * 16.0 / size as f32;
        let mut all = Vec::with_capacity(size * size * 4);
        for y in 0..size {
            for x in 0..size {
                let n = (0..PARTS * PARTS).filter(|p| inside(at(x, p % PARTS), at(y, p / PARTS))).count();
                let alpha = (n * 255 / (PARTS * PARTS)) as u32;
                all.extend([rgb >> 16 & 255, rgb >> 8 & 255, rgb & 255].map(|c| (c * alpha / 255) as u8));
                all.push(alpha as u8);
            }
        }
        Some(all)
    }

    /// With the location, as [`split`] reads it. Without a look it is the location alone.
    pub fn join(&self, location: &str) -> String {
        if *self == Look::default() {
            return location.into();
        }
        // The name is the last field, and ends at the first tab.
        let name: String = self.name.chars().filter(|c| !c.is_control()).collect();
        format!("tab|{}|{}|{name}\t{location}", u8::from(self.pinned), self.colour)
    }
}

/// The look and the location of a stored tab.
pub fn split(text: &str) -> (Look, &str) {
    let read = || {
        let (look, location) = text.strip_prefix("tab|")?.split_once('\t')?;
        let mut f = look.splitn(3, '|');
        let (pinned, colour, name) = (f.next()? == "1", f.next()?, f.next()?);
        let colour = COLOURS.iter().find(|c| c.0 == colour).map_or("", |c| c.0);
        Some((Look { pinned, colour: colour.into(), name: name.into() }, location))
    };
    read().unwrap_or((Look::default(), text))
}

/// The location of a stored tab.
pub fn location(text: &str) -> Option<Location> {
    Location::decode(split(text).1)
}

/// Tab Options: a form for the look of one tab.
pub struct TabOptions {
    look: RefCell<Look>,
    /// What it is called without a name of its own.
    usual: String,
    apply: Box<dyn Fn(Look)>,
}

impl TabOptions {
    pub fn open(loc: &Location, look: Look, apply: impl Fn(Look) + 'static) -> Rc<dyn Tool> {
        Rc::new(TabOptions { look: RefCell::new(look), usual: crate::browser::device_name(loc), apply: Box::new(apply) })
    }
}

impl Tool for TabOptions {
    fn title(&self) -> String {
        "Tab Options".into()
    }

    fn rows(&self) -> Vec<Row> {
        let look = self.look.borrow();
        let colours = std::iter::once((String::new(), "None".to_string())).chain(COLOURS.iter().map(|c| (c.0.to_string(), c.1.to_string()))).collect();
        vec![
            tool::text("name", "Name", "", &self.usual, &look.name),
            tool::row("colour", "Color", "", Shape::Choice(colours), look.colour.clone()),
            tool::switch("pinned", "Pinned", "", look.pinned),
        ]
    }

    fn set(&self, id: &str, value: &str) {
        let mut look = self.look.borrow_mut();
        match id {
            "name" => look.name = value.trim().into(),
            "colour" => look.colour = value.into(),
            _ => look.pinned = value == "true",
        }
    }

    fn button(&self) -> (String, bool) {
        ("Apply".into(), true)
    }

    fn press(self: Rc<Self>, tell: Tell) {
        (self.apply)(self.look.borrow().clone());
        tell(News::Close);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_and_back() {
        let l = "sftp|web||/srv/a|b";
        assert_eq!(split(l), (Look::default(), l));
        assert_eq!(Look::default().join(l), l);
        let look = Look { pinned: true, colour: "red".into(), name: "a|b\tc".into() };
        let (back, loc) = (split(&look.join(l)).0, look.join(l));
        assert_eq!((back.pinned, back.colour.as_str(), back.name.as_str()), (true, "red", "a|bc"));
        assert_eq!(location(&loc), Location::decode(l));
        let plain = Look { colour: "red".into(), ..Look::default() };
        let pin = look.badge(16).unwrap();
        assert_eq!((pin.len(), &pin[..4], &pin[(5 * 16 + 8) * 4..][..4]), (1024, &[0u8; 4][..], &[0xe5, 0x53, 0x4b, 255][..]));
        assert!(plain.badge(16).is_none(), "the colour is in the tab itself");
        assert_eq!(split("tab|1|pink|\tlocal|/x"), (Look { pinned: true, ..Look::default() }, "local|/x"));
    }
}
