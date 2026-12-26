//! The lists in Settings as Qt's version has them: tables with the buttons for
//! the chosen line below, and the toolbar's items to drag from list to list.

use std::cell::RefCell;
use std::collections::BTreeMap;

use shellship_model::commands::{self, List};
use shellship_model::settings::{self, ColumnLayout, ToolbarLayout, Zone};
use shellship_model::toolbar::{self, Item as Tool, Payload};

use super::settings::{change_columns, change_tools};
use crate::menu::Item;
use crate::sheet::{At, Btn, Line, Row, RowKind, btn};

/// The chosen line of each list.
#[derive(Default)]
pub struct Lists(RefCell<BTreeMap<String, usize>>);

fn moves(up: bool, down: bool) -> [Btn; 2] {
    [btn("up", "Move Up").pictured("go-up").when(up), btn("down", "Move Down").pictured("go-down").when(down)]
}

fn columns_of(c: &ColumnLayout, remote: bool) -> Vec<String> {
    c.full_order().into_iter().filter(|id| id != "name" && ColumnLayout::of(remote).any(|(x, _)| x == id)).collect()
}

impl Lists {
    fn chosen(&self, list: &str, count: usize) -> Option<usize> {
        self.0.borrow().get(list).filter(|_| count > 0).map(|n| (*n).min(count - 1))
    }

    fn table(&self, id: &str, title: &str, heads: &[&str], mut lines: Vec<Line>, buttons: impl FnOnce(Option<usize>, usize) -> Vec<Btn>) -> Row {
        let (at, count) = (self.chosen(id, lines.len()), lines.len());
        if let Some(n) = at {
            lines[n].selected = true;
        }
        let heads = heads.iter().map(|h| (String::new(), (*h).into())).collect();
        Row { lines, ..Row::new(RowKind::List, id, title).choices(heads).buttons(buttons(at, count)) }
    }

    pub fn columns(&self) -> Vec<Row> {
        let c = settings::peek(|s| s.view.columns.clone());
        [("local", "In Local Folders"), ("server", "On Servers")]
            .map(|(place, title)| {
                let remote = place == "server";
                let line = |id: String| {
                    let label = ColumnLayout::ALL.iter().find(|(k, _)| *k == id).map_or(id.as_str(), |(_, t)| t);
                    Line { cells: vec![label.into()], check: Some(c.shows(&id, remote)), ..Line::blank() }
                };
                self.table(&format!("column-list:{place}"), title, &[], columns_of(&c, remote).into_iter().map(line).collect(), |_, _| moves(true, true).to_vec())
            })
            .into()
    }

    pub fn commands(&self, list: List) -> Row {
        let (id, title, heads): (_, _, &[&str]) = match list {
            List::Commands => ("command-list:commands", "Your Commands", &["Name", "Command", "Shortcut"]),
            List::Editors => ("command-list:editors", "Editors for File Types", &["File Types", "Command"]),
        };
        let line = |e: commands::Entry| {
            let mut cells = vec![e.title, e.line.clone(), crate::menu::keys(&e.shortcut)];
            cells.truncate(heads.len());
            Line { cells, tip: e.line, ..Line::blank() }
        };
        self.table(id, title, heads, commands::all(list).into_iter().map(line).collect(), |at, count| {
            let there = at.is_some();
            let mut b = vec![btn("add", "Add…").pictured("list-add"), btn("edit", "Edit…").pictured("document-edit").when(there), btn("remove", "Delete").pictured("edit-delete").when(there)];
            b.extend(moves(at.is_some_and(|n| n > 0), at.is_some_and(|n| n + 1 < count)));
            b
        })
    }

    /// One of the list `id`, or of its line behind another ":", was used. False: `id` is not of these.
    pub fn press(&self, id: &str, button: &str, at: At) -> bool {
        let parts: Vec<&str> = id.splitn(3, ':').collect();
        let [kind, what, ..] = parts[..] else { return false };
        let line = parts.get(2).and_then(|n| n.parse::<usize>().ok());
        let list = format!("{kind}:{what}");
        if let Some(n) = line {
            self.0.borrow_mut().insert(list.clone(), n);
        }
        match kind {
            "column-list" => self.column(&list, what == "server", button),
            "command-list" => self.command(&list, List::parse(what), button),
            "tool-list" => tool(what, line, button, at),
            _ => return false,
        }
        true
    }

    fn column(&self, list: &str, remote: bool, button: &str) {
        let c = settings::peek(|s| s.view.columns.clone());
        let all = columns_of(&c, remote);
        let Some(id) = self.chosen(list, all.len()).map(|n| &all[n]) else { return };
        let shown = c.shows(id, remote);
        match button {
            "check" => change_columns(|c| c.set_shown(id, remote, !shown)),
            // Moves are among the shown ones.
            "up" | "down" if shown => {
                change_columns(|c| c.move_shown(id, remote, if button == "up" { -1 } else { 1 }));
                let now = settings::peek(|s| columns_of(&s.view.columns, remote));
                self.0.borrow_mut().insert(list.into(), now.iter().position(|x| x == id).unwrap_or(0));
            }
            _ => {}
        }
    }

    fn command(&self, list: &str, of: List, button: &str) {
        let all = commands::all(of);
        let at = self.chosen(list, all.len());
        let id = at.map(|n| all[n].id.as_str());
        match (button, id) {
            ("add", _) => super::command::open(of, None),
            ("edit" | "open", Some(id)) => super::command::open(of, Some(id)),
            ("remove", Some(id)) => commands::remove(of, id),
            ("up" | "down", Some(id)) => {
                let step = if button == "up" { -1 } else { 1 };
                commands::shift(of, id, step);
                self.0.borrow_mut().insert(list.into(), at.unwrap_or(0).saturating_add_signed(step));
            }
            _ => {}
        }
    }
}

// ---- the toolbar ---------------------------------------------------------------------------------------

/// The items on the toolbar, then all there are.
pub fn tools() -> Vec<Row> {
    let l = settings::peek(|s| s.toolbar.clone());
    let all = toolbar::items();
    let chips = |zone: &str, title: &str, lines| Row { lines, ..Row::new(RowKind::Chips, &format!("tool-list:{zone}"), title).among("tools") };
    let chip = |p: &Tool| Line { cells: vec![p.label.clone()], icon: p.icon.into(), tip: p.tip.clone(), ..Line::blank() };
    let mut out: Vec<Row> = [(Zone::Start, "Left"), (Zone::Center, "Center"), (Zone::End, "Right")]
        .into_iter()
        .map(|(zone, title)| {
            let there = l.zone(zone).iter().filter_map(|id| all.iter().find(|p| p.id == *id));
            let line = |p: &Tool| {
                let mut c = chip(p);
                if p.has_text() && !l.shows_label(&p.id, p.main) {
                    c.cells[0].push_str(" (no text)");
                }
                c
            };
            chips(zone.id(), title, there.map(line).collect()).on(true)
        })
        .collect();
    let used = |p: &Tool| l.contains(&p.id) && !toolbar::repeatable(&p.id);
    let new = all.iter().map(|p| Line { mark: if used(p) { crate::draw::Mark::Dim } else { crate::draw::Mark::Usual }, ..chip(p) }).collect();
    let reset = btn("reset", "Restore Defaults").pictured("edit-undo");
    out.push(chips("new", "Available Items", new).help("Drag items to the toolbar and back. Right-click one there to show or hide its text").buttons(vec![reset]));
    out
}

/// Which one of a zone the shown item `n` is: one that is not known is not shown.
fn place(l: &ToolbarLayout, zone: Zone, n: usize) -> usize {
    let all = toolbar::items();
    l.zone(zone).iter().enumerate().filter(|(_, id)| all.iter().any(|p| p.id == **id)).nth(n).map_or(usize::MAX, |(i, _)| i)
}

fn tool(from: &str, line: Option<usize>, button: &str, at: At) {
    match (button, Zone::parse(from), line) {
        ("reset", ..) => change_tools(|l| *l = l.with_usual_items()),
        ("more", Some(zone), Some(n)) => crate::menu::open(tool_menu(zone, n), at, 0.0, 0.0),
        ("open", None, Some(n)) => {
            if let Some(p) = toolbar::items().into_iter().nth(n) {
                change_tools(|l| toolbar::apply_drop(l, Payload::New(p.id), Some((Zone::End, usize::MAX))));
            }
        }
        _ => {}
    }
}

fn tool_menu(zone: Zone, n: usize) -> Vec<Item> {
    let l = settings::peek(|s| s.toolbar.clone());
    let at = place(&l, zone, n);
    let Some(p) = l.zone(zone).get(at).and_then(|id| toolbar::items().into_iter().find(|p| p.id == *id)) else { return Vec::new() };
    let mut m = Vec::new();
    if p.has_text() {
        let shown = l.shows_label(&p.id, p.main);
        let id = p.id.clone();
        let own = move || {
            change_tools(|l| {
                l.labels.insert(id.clone(), !shown);
            });
        };
        m.push(Item::new(if shown { "Hide Text" } else { "Show Text" }, own));
        let usual = move || {
            change_tools(|l| {
                l.labels.remove(&p.id);
            });
        };
        m.push(Item::new("Text as Set for the Whole Toolbar", usual));
        m.push(Item::line());
    }
    m.push(Item::new("Remove from Toolbar", move || change_tools(|l| toolbar::apply_drop(l, Payload::Placed(zone, at), None))).pictured("list-remove"));
    m
}

/// An item was dropped before another one. False: `row` is not of these.
pub fn moved(row: &str, to: &str) -> bool {
    let of = |id: &str| {
        let (list, n) = id.strip_prefix("tool-list:")?.split_once(':')?;
        Some((Zone::parse(list), n.parse::<usize>().ok()?))
    };
    let (Some((from, n)), Some((to, before))) = (of(row), of(to)) else { return false };
    change_tools(|l| {
        let what = match from {
            Some(zone) => Payload::Placed(zone, place(l, zone, n)),
            None => match toolbar::items().into_iter().nth(n) {
                Some(p) => Payload::New(p.id),
                None => return,
            },
        };
        let to = to.map(|zone| (zone, place(l, zone, before)));
        toolbar::apply_drop(l, what, to);
    });
    true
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
        let n = toolbar::items().iter().position(|p| p.id == "copy").unwrap();
        assert!(moved(&format!("tool-list:new:{n}"), "tool-list:start:0"));
        assert_eq!(left(), [vec!["copy".to_owned()], before.clone()].concat());
        assert!(moved("tool-list:start:0", "tool-list:new:0"));
        assert_eq!(left(), before);
        assert!(!moved("page:files", "tool-list:start:0"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
