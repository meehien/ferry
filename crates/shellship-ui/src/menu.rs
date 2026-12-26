//! Menus: the bar's, those of the right button and the lists of choices. What is in them is known here; how they open
//! and look is the business of each version.

use std::rc::Rc;

use shellship_model::actions::{self, Entry};

use crate::app::app;
use crate::draw::Colour;

/// The entries of a menu, made each time it opens.
pub type Source = Rc<dyn Fn() -> Vec<Item>>;

#[derive(Clone)]
pub enum What {
    Do(Rc<dyn Fn()>),
    Sub(Source),
    Line,
    /// Room between two groups.
    Gap,
    Heading,
}

/// How a menu shows the groups of its entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub enum GroupStyle {
    /// Their names are on a ground of their own.
    Shaded,
    Tree,
    Blocks,
}

impl GroupStyle {
    /// The one in the settings.
    pub(crate) fn now() -> GroupStyle {
        match shellship_model::sites::group_style() {
            "tree" => GroupStyle::Tree,
            "blocks" => GroupStyle::Blocks,
            _ => GroupStyle::Shaded,
        }
    }
}

/// The place of an entry in its group, and how the group is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[repr(C)]
pub struct Group {
    pub style: GroupStyle,
    pub first: bool,
    pub last: bool,
}

/// The entries with each heading and what follows it as a group.
pub(crate) fn in_groups(items: Vec<Item>, style: GroupStyle) -> Vec<Item> {
    let mut all: Vec<Item> = Vec::new();
    let mut named = false;
    let ends: Vec<bool> = (0..items.len()).map(|n| items.get(n + 1).is_none_or(Item::is_heading)).collect();
    for (n, (mut i, last)) in items.into_iter().zip(ends).enumerate() {
        let first = n == 0 || i.is_heading();
        named |= i.is_heading();
        if first && n > 0 {
            all.push(Item::with("", What::Gap));
        }
        // Those without a group are only a block of their own.
        i.group = (named || style == GroupStyle::Blocks).then_some(Group { style, first, last });
        all.push(i);
    }
    all
}

#[derive(Clone)]
#[non_exhaustive]
pub struct Item {
    /// The name of its action, or of what it opens: for a version that has a picture before each.
    pub id: &'static str,
    pub label: String,
    /// Where it leads, for a version that shows the favorites as a list ([`MenuRequest::places`]).
    pub detail: String,
    pub keys: String,
    pub enabled: bool,
    /// It is chosen or not; None: it is not for choosing.
    pub on: Option<bool>,
    pub radio: bool,
    pub dot: Option<Colour>,
    /// A picture in front of it, and its colour if that is not the usual one.
    pub picture: Option<(String, Option<Colour>)>,
    pub what: What,
    pub edits: Option<Edits>,
    pub pin: Option<Pin>,
    pub group: Option<Group>,
}

/// An entry that can be pinned: whether it is, and the way to change that.
#[derive(Clone)]
#[non_exhaustive]
pub struct Pin(pub bool, pub Rc<dyn Fn()>);

/// The buttons of an entry that can be edited and removed.
#[derive(Clone)]
#[non_exhaustive]
pub struct Edits {
    pub edit: Rc<dyn Fn()>,
    pub remove: Rc<dyn Fn()>,
}

impl Item {
    pub(crate) fn new(label: impl Into<String>, f: impl Fn() + 'static) -> Item {
        Item::with(label, What::Do(Rc::new(f)))
    }
    fn with(label: impl Into<String>, what: What) -> Item {
        Item { id: "", label: label.into(), detail: String::new(), keys: String::new(), enabled: true, on: None, radio: false, dot: None, picture: None, what, edits: None, pin: None, group: None }
    }
    pub(crate) fn sub(label: impl Into<String>, f: impl Fn() -> Vec<Item> + 'static) -> Item {
        Item::with(label, What::Sub(Rc::new(f)))
    }
    pub(crate) fn line() -> Item {
        Item::with("", What::Line)
    }
    pub(crate) fn heading(label: impl Into<String>) -> Item {
        Item { enabled: false, ..Item::with(label, What::Heading) }
    }
    pub(crate) fn id(mut self, id: &'static str) -> Item {
        self.id = id;
        self
    }
    pub(crate) fn on(mut self, on: bool) -> Item {
        self.on = Some(on);
        self
    }
    pub(crate) fn radio(mut self, on: bool) -> Item {
        (self.on, self.radio) = (Some(on), true);
        self
    }
    pub(crate) fn when(mut self, enabled: bool) -> Item {
        self.enabled = enabled;
        self
    }
    pub(crate) fn dot(mut self, colour: Colour) -> Item {
        self.dot = Some(colour);
        self
    }
    pub(crate) fn picture(mut self, icon: &str, colour: Option<Colour>) -> Item {
        self.picture = Some((icon.into(), colour));
        self
    }
    /// Qt's menus have pictures, by the names that all desktops know.
    pub(crate) fn pictured(self, icon: &str) -> Item {
        if crate::qt() { self.picture(icon, None) } else { self }
    }
    pub(crate) fn detail(mut self, detail: String) -> Item {
        self.detail = detail;
        self
    }
    pub(crate) fn edits(mut self, edit: impl Fn() + 'static, remove: impl Fn() + 'static) -> Item {
        self.edits = Some(Edits { edit: Rc::new(edit), remove: Rc::new(remove) });
        self
    }
    pub(crate) fn pin(mut self, on: bool, change: impl Fn() + 'static) -> Item {
        self.pin = Some(Pin(on, Rc::new(change)));
        self
    }
    pub(crate) fn keys(mut self, keys: &str) -> Item {
        self.keys = self::keys(keys);
        self
    }
    #[must_use]
    pub fn is_heading(&self) -> bool {
        matches!(self.what, What::Heading)
    }
    /// It can be chosen.
    #[must_use]
    pub fn usable(&self) -> bool {
        self.enabled && matches!(self.what, What::Do(_) | What::Sub(_))
    }
}

/// Keys as this system writes them.
#[must_use]
pub fn keys(k: &str) -> String {
    if cfg!(target_os = "macos") { k.replace("Ctrl+", "⌘").replace("Alt+", "⌥").replace("Shift+", "⇧").replace("Meta+", "⌃") } else { k.to_string() }
}

/// The first shortcut of an action, as this system writes it.
#[must_use]
pub fn keys_of(action: &str) -> String {
    actions::keys(action).first().map(|k| keys(k)).unwrap_or_default()
}

/// No window is open inside the window: only then do the menus of the menu bar do something.
#[must_use]
pub fn is_free() -> bool {
    app().sheets.is_empty()
}

/// A menu that has to be shown.
#[derive(Clone)]
#[non_exhaustive]
pub struct MenuRequest {
    pub items: Source,
    /// The entries can change while it is open: ask again after one of the buttons in an entry.
    pub live: bool,
    /// The favorites, a line, and the entry that adds one.
    pub places: bool,
    /// In the window. Below something that begins `above` this place.
    pub at: (f32, f32),
    pub above: f32,
    /// Of the thing that it belongs to. More than 0: it is a list of choices, just as wide.
    pub width: f32,
}

/// At a place: of the pointer, or below something that begins `above` it.
pub(crate) fn open(items: Vec<Item>, at: (f32, f32), above: f32, width: f32) {
    if items.is_empty() {
        return app().screen().close_menus();
    }
    app().screen().menu(MenuRequest { items: Rc::new(move || items.clone()), live: false, places: false, at, above, width });
}

/// One whose entries can change while it is open.
pub(crate) fn open_live(source: impl Fn() -> Vec<Item> + 'static, at: (f32, f32), above: f32) {
    app().screen().menu(MenuRequest { items: Rc::new(source), live: true, places: false, at, above, width: 0.0 });
}

/// The favorites.
pub(crate) fn open_places(source: impl Fn() -> Vec<Item> + 'static, at: (f32, f32), above: f32) {
    app().screen().menu(MenuRequest { items: Rc::new(source), live: true, places: true, at, above, width: 0.0 });
}

/// The menus of the menu bar.
#[must_use]
pub fn bar() -> Vec<(&'static str, Source)> {
    subs(actions::menu_bar())
}

/// The same without some actions. macOS has a few in the menu of the program.
#[must_use]
pub fn bar_without(leave: &[&str]) -> Vec<(&'static str, Source)> {
    let inside = |e: Entry| if let Entry::Sub(title, inside) = e { Entry::Sub(title, actions::only(inside, &|id| !leave.contains(&id))) } else { e };
    subs(actions::menu_bar().into_iter().map(inside).collect())
}

fn subs(all: Vec<Entry>) -> Vec<(&'static str, Source)> {
    let sub = |e: Entry| if let Entry::Sub(title, inside) = e { Some((title, Rc::new(move || crate::act::entries(inside.clone())) as Source)) } else { None };
    all.into_iter().filter_map(sub).collect()
}

/// What a button does, with the shortcut of its action.
#[must_use]
pub fn tip(text: &str, action: &str) -> String {
    keys(&actions::tip(text, action))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups() {
        let items = || vec![Item::new("a", || {}), Item::heading("Work"), Item::new("b", || {}), Item::new("c", || {}), Item::heading("Home"), Item::new("d", || {})];
        let text = |style| {
            let one = |i: Item| match i.what {
                What::Gap => "-".to_string(),
                _ => format!("{}{}", i.label, i.group.map_or("", |g| match (g.first, g.last) { (true, true) => "()", (true, _) => "(", (_, true) => ")", _ => "|" })),
            };
            in_groups(items(), style).into_iter().map(one).collect::<Vec<_>>().join(" ")
        };
        assert_eq!(text(GroupStyle::Tree), "a - Work( b| c) - Home( d)");
        assert_eq!(text(GroupStyle::Blocks), "a() - Work( b| c) - Home( d)");
        assert!(in_groups(Vec::new(), GroupStyle::Tree).is_empty());
    }
}
