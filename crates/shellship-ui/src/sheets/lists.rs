//! The lists in Settings as Qt's version has them: tables with the buttons for
//! the chosen line below.

use std::cell::RefCell;
use std::collections::BTreeMap;

use shellship_model::commands::{self, List};
use shellship_model::settings::{self, ColumnLayout};

use super::settings::change_columns;
use crate::sheet::{Btn, Line, Row, RowKind, btn};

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
    pub fn press(&self, id: &str, button: &str) -> bool {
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
