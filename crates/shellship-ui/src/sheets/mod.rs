//! The windows inside the window.

pub mod ask;
pub mod checksums;
pub mod command;
pub mod connection;
pub mod ended;
pub mod form;
pub mod icons;
pub mod info;
pub mod keys;
mod lists;
pub mod log;
pub mod output;
pub mod settings;
pub mod small;
pub mod tool;
pub mod toolbar;

use std::path::Path;
use std::rc::Rc;

use shellship_model::exec::spawn_local;
use shellship_model::options::{Row, Shape};
use shellship_model::places;

use crate::app::app;
use crate::menu::Item;
use crate::system::system;
use crate::sheet::{At, Open, Sheet, step};

/// Open one, with the keyboard on a row ("": nowhere).
pub fn show(sheet: Rc<dyn Sheet>, focus: &str) -> Rc<Open> {
    let o = app().sheets.open(sheet);
    if !focus.is_empty() {
        o.focus(focus);
    }
    o
}

/// The buttons beside an option of the model: `set` gets the new value.
pub fn press(row: Option<Row>, button: &str, at: At, set: impl Fn(&str) + 'static) {
    let Some(row) = row else { return };
    match (button, &row.kind) {
        ("less" | "more", _) => {
            if let Some(v) = step(&row, button == "more") {
                set(&v);
            }
        }
        ("choose", Shape::File { folder, keys, .. }) => {
            let (folder, title, set) = (*folder, row.title.clone(), Rc::new(set));
            let put = set.clone();
            let look = move || {
                let (title, put) = (title.clone(), put.clone());
                spawn_local(async move {
                    if let Some(p) = system().choose(&title, folder, None).await {
                        put(&short(&p));
                    }
                });
            };
            if !keys {
                return look();
            }
            let now = places::expand(&row.value);
            let mut menu: Vec<Item> = shellship_model::keys::choices()
                .into_iter()
                .map(|(path, name)| {
                    let (set, on) = (set.clone(), places::expand(&path) == now);
                    Item::new(name, move || set(&path)).radio(on)
                })
                .collect();
            if !menu.is_empty() {
                menu.push(Item::line());
            }
            menu.push(Item::new("From a File…", look));
            crate::menu::open(menu, at, 0.0, 0.0);
        }
        ("choose", Shape::Icon { .. }) => icons::open(&row.title, &row.value, set),
        _ => {}
    }
}

/// A path as it is written in a field.
#[must_use]
pub fn short(p: &Path) -> String {
    places::tilde(p)
}
