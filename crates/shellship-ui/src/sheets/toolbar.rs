//! What is on the toolbar and where: a page of the settings, and a window of its own in GTK.

use std::rc::Rc;

use shellship_model::options;
use shellship_model::settings::{self, Change, ToolbarLayout, Zone};
use shellship_model::toolbar::{self, Kind, Payload};

use super::settings::begin;
use crate::app::{SHEETS, app};
use crate::draw::{Tool, ToolKind};
use crate::menu::Item;
use crate::sheet::{At, Row, RowKind, Sheet, View, btn, sign};
use crate::{desktop, for_gtk, qt};

const ZONES: [(Zone, &str); 3] = [(Zone::Start, "Items at the Left"), (Zone::Center, "Items in the Middle"), (Zone::End, "Items at the Right")];

/// The toolbar in the settings: a list for each of its parts, or items to drag as the desktops of Linux have them.
pub fn rows() -> Vec<Row> {
    if !desktop() {
        return chips();
    }
    let l = settings::peek(|s| s.toolbar.clone());
    let all = toolbar::items();
    let mut out = Vec::new();
    for (zone, title) in ZONES {
        out.push(Row { id: format!("begin:tools:{}", zone.id()), ..begin(title, "tools") });
        let ids = l.zone(zone);
        for (i, p) in ids.iter().enumerate().filter_map(|(i, id)| Some((i, all.iter().find(|p| p.id == *id)?))) {
            let b = vec![sign("more", "more", "More"), sign("hide", "close", "Remove from Toolbar")];
            let mut r = Row::new(RowKind::Item, &format!("tool:{}:{i}", zone.id()), &p.label).buttons(b).among("tools");
            r.icon = p.icon.into();
            out.push(r);
        }
        out.push(Row::new(RowKind::Buttons, &format!("tools:{}", zone.id()), "").among("tools").buttons(vec![btn("add", "Add Item…")]));
    }
    out.push(Row::new(RowKind::Buttons, "tools", "").buttons(vec![btn("reset", "Restore Default Items")]));
    out
}

/// The items of the toolbar are read from the settings too, so `f` runs before those change.
fn change_tools(f: impl FnOnce(&mut ToolbarLayout)) {
    let mut tools = settings::peek(|s| s.toolbar.clone());
    f(&mut tools);
    settings::update(Change::Toolbar, |s| s.toolbar = tools);
}

/// To put something on the toolbar that is not there.
fn new_tools(zone: Zone) -> Vec<Item> {
    let l = settings::peek(|s| s.toolbar.clone());
    let there = toolbar::items().into_iter().filter(|p| toolbar::repeatable(&p.id) || !l.contains(&p.id));
    there
        .map(|p| {
            let id = p.id.clone();
            Item::new(p.label, move || change_tools(|l| toolbar::apply_drop(l, Payload::New(id.clone()), Some((zone, usize::MAX)))))
        })
        .collect()
}

fn tool_menu(zone: Zone, at: usize) -> Vec<Item> {
    let l = settings::peek(|s| s.toolbar.clone());
    let Some(id) = l.zone(zone).get(at).cloned() else { return Vec::new() };
    let text = toolbar::items().into_iter().find(|p| p.id == id && p.has_text());
    let label = |label: &str, to: Option<bool>| {
        let id = id.clone();
        Item::new(label, move || {
            change_tools(|l| match to {
                Some(on) => drop(l.labels.insert(id.clone(), on)),
                None => drop(l.labels.remove(&id)),
            });
        })
    };
    let usual = "Text as Set for the Whole Toolbar";
    let mut m = Vec::new();
    // Qt's items are dragged to another place.
    if qt() {
        if let Some(p) = text {
            let shown = l.shows_label(&id, p.main);
            m.extend([label(if shown { "Hide Text" } else { "Show Text" }, Some(!shown)), label(usual, None), Item::line()]);
        }
        m.push(Item::new("Remove from Toolbar", move || change_tools(|l| toolbar::apply_drop(l, Payload::Placed(zone, at), None))).pictured("list-remove"));
        return m;
    }
    for (label, to) in [("Move Up", at.checked_sub(1)), ("Move Down", Some(at + 1).filter(|n| *n < l.zone(zone).len()))] {
        m.push(Item::new(label, move || change_tools(|l| if let Some(to) = to { l.zone_mut(zone).swap(at, to) })).when(to.is_some()));
    }
    m.push(Item::line());
    if text.is_some() {
        let now = l.labels.get(&id).copied();
        m.extend([(usual, None), ("Show Text", Some(true)), ("Hide Text", Some(false))].map(|(title, to)| label(title, to).radio(now == to)));
        m.push(Item::line());
    }
    for (to, label) in [(Zone::Start, "Move to the Left"), (Zone::Center, "Move to the Middle"), (Zone::End, "Move to the Right")] {
        if to != zone {
            m.push(Item::new(label, move || change_tools(|l| toolbar::apply_drop(l, Payload::Placed(zone, at), Some((to, usize::MAX))))));
        }
    }
    m
}

/// The three parts of the toolbar, and below them all that can be on it.
fn chips() -> Vec<Row> {
    let l = settings::peek(|s| s.toolbar.clone());
    let all = toolbar::items();
    let chip = |id: String, p: &toolbar::Item, tip: &str| {
        let (kind, icon) = match p.kind {
            // GTK draws the buttons of each as they are on the toolbar.
            Kind::BackForward => (ToolKind::Button, for_gtk("back forward", p.icon)),
            Kind::Views => (ToolKind::Button, for_gtk("view-list view-icons view-columns", p.icon)),
            Kind::Action | Kind::Toggle | Kind::Favorites | Kind::Connections => (ToolKind::Button, p.icon),
            Kind::Search => (ToolKind::Search, p.icon),
            Kind::Space => (ToolKind::Space, ""),
            Kind::Flexible => (ToolKind::Flexible, ""),
            Kind::Separator => (ToolKind::Separator, ""),
        };
        Tool { id, label: p.label.clone(), icon: icon.into(), tip: tip.into(), kind, enabled: true, ..Tool::blank() }
    };
    let mut out = Vec::new();
    for (zone, title) in [(Zone::Start, "Left"), (Zone::Center, "Center"), (Zone::End, "Right")] {
        let mut r = Row::new(RowKind::Chips, &format!("tools:{}", zone.id()), title).hint("Drop items here").among("tools");
        for (n, p) in l.zone(zone).iter().enumerate().filter_map(|(n, id)| Some((n, all.iter().find(|p| p.id == *id)?))) {
            // GTK has only the picture here, and Qt also the name.
            let mut t = chip(format!("tool:{}:{n}", zone.id()), p, for_gtk(&p.label, &p.tip));
            if qt() && p.has_text() && !l.shows_label(&p.id, p.main) {
                t.label.push_str(" (no text)");
            }
            r.tools.push(t);
        }
        out.push(r);
    }
    let help = for_gtk("Drag items to the toolbar and back", "Drag items to the toolbar and back. Right-click one there to show or hide its text");
    let mut r = Row::new(RowKind::Chips, "tools:", "Available Items").help(help).among("tools");
    let used = |p: &toolbar::Item| !toolbar::repeatable(&p.id) && l.contains(&p.id);
    r.tools = all.iter().map(|p| Tool { on: used(p), ..chip(format!("new::{}", p.id), p, &p.tip) }).collect();
    let reset = vec![btn("reset", "Restore Defaults").pictured("edit-undo")];
    // Qt has the button beside the title.
    if qt() {
        out.push(r.buttons(reset));
    } else {
        out.push(r);
        out.push(Row::new(RowKind::Buttons, "tools", "").among("tools").buttons(reset));
    }
    out
}

/// A button of the row "tools:<part>", "tool:<part>:<n>" or "new::<item>", taken apart.
pub fn press(id: &[&str], button: &str, at: At) {
    let menu = |m: Vec<Item>| crate::menu::open(m, at, 0.0, 0.0);
    let zone = id.get(1).and_then(|z| Zone::parse(z)).unwrap_or(Zone::Start);
    match (id, button) {
        (["tools", ..], "reset") => change_tools(|l| *l = l.with_usual_items()),
        (["tools", ..], _) => menu(new_tools(zone)),
        (["new", _, id], _) => change_tools(|l| {
            // Qt: one that is there goes to the end.
            if qt() || toolbar::repeatable(id) || !l.contains(id) {
                toolbar::apply_drop(l, Payload::New((*id).into()), Some((Zone::End, usize::MAX)));
            }
        }),
        (["tool", _, n], what) => {
            let n = n.parse().unwrap_or(usize::MAX);
            match what {
                "more" => menu(tool_menu(zone, n)),
                _ => change_tools(|l| toolbar::apply_drop(l, Payload::Placed(zone, n), None)),
            }
        }
        _ => {}
    }
}

/// An item was dropped on another one, on a part of the toolbar, or outside of it.
pub fn moved(from: &[&str], to: &[&str], behind: bool) {
    let what = match from {
        ["tool", z, n] => Zone::parse(z).and_then(|z| Some(Payload::Placed(z, n.parse().ok()?))),
        ["new", _, id] => Some(Payload::New((*id).into())),
        _ => None,
    };
    let at = match to.get(2).and_then(|n| n.parse::<usize>().ok()) {
        Some(n) => n + usize::from(behind),
        None if behind => 0,
        None => usize::MAX,
    };
    let into = to.get(1).and_then(|z| Zone::parse(z)).map(|z| (z, at));
    if let Some(what) = what {
        change_tools(|l| toolbar::apply_drop(l, what, into));
    }
}

// ---- the window -----------------------------------------------------------------------------------------

struct Customize;

pub fn open() {
    if app().sheets.raise("toolbar") {
        return;
    }
    super::show(Rc::new(Customize), "");
}

const STYLE: &str = "toolbar-style";

impl Sheet for Customize {
    fn size(&self) -> &'static str {
        "toolbar"
    }
    fn view(&self) -> View {
        let mut rows = chips();
        if let Some(o) = options::row_of(STYLE) {
            rows.insert(rows.len() - 1, Row { title: "Show".into(), ..Row::option(&o) }.among("tools"));
        }
        View { title: "Customize Toolbar".into(), rows, halves: true, ..View::default() }
    }
    fn set(self: Rc<Self>, id: &str, value: &str) {
        if options::row_of(id).is_some_and(|r| r.value != value) && let Err(e) = options::set(id, value) {
            app().toast(&e);
        }
        app().change(SHEETS);
    }
    fn press(self: Rc<Self>, id: &str, button: &str, at: At) {
        press(&id.splitn(3, ':').collect::<Vec<_>>(), button, at);
        app().change(SHEETS);
    }
    fn moved(self: Rc<Self>, row: &str, to: &str, behind: bool) {
        moved(&row.splitn(3, ':').collect::<Vec<_>>(), &to.splitn(3, ':').collect::<Vec<_>>(), behind);
        app().change(SHEETS);
    }
    fn button(self: Rc<Self>, _id: &str, _at: At) {
        app().sheets.close_this(&self);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_item_of_the_toolbar_goes_where_it_is_dropped() {
        let dir = shellship_core::private::new_temp_dir("shellship-toolbar").unwrap();
        // SAFETY: no other test of this crate reads the environment or the settings.
        unsafe { std::env::set_var("SHELLSHIP_SETTINGS", dir.join("settings.ini")) };
        let left = || settings::peek(|s| s.toolbar.start.clone());
        let before = left();
        moved(&["new", "", "copy"], &["tool", "start", "0"], false);
        assert_eq!(left(), [vec!["copy".to_owned()], before.clone()].concat());
        moved(&["tool", "start", "0"], &["tools", "start"], false);
        assert_eq!(left(), [before.clone(), vec!["copy".to_owned()]].concat());
        moved(&["tool", "start", &before.len().to_string()], &["new", "", "paste"], false);
        assert_eq!(left(), before);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
