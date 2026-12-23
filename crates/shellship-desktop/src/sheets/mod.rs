//! The windows inside the window.

pub mod ask;
pub mod checksums;
pub mod command;
pub mod connection;
pub mod ended;
pub mod form;
pub mod info;
pub mod keys;
pub mod settings;
pub mod small;
pub mod tool;

use std::path::Path;
use std::rc::Rc;

use shellship_model::exec::spawn_local;
use shellship_model::options::{Row, Shape};

use crate::app::app;
use crate::sheet::{Open, Sheet, step};

/// Open one, with the keyboard on a row ("": nowhere).
pub fn show(sheet: Rc<dyn Sheet>, focus: &str) -> Rc<Open> {
    let o = app().sheets.open(sheet);
    if !focus.is_empty() {
        o.focus(focus);
    }
    o
}

/// The buttons beside an option of the model: `set` gets the new value.
pub fn press(row: Option<Row>, button: &str, set: impl FnOnce(&str) + 'static) {
    let Some(row) = row else { return };
    match (button, &row.kind) {
        ("less" | "more", _) => {
            if let Some(v) = step(&row, button == "more") {
                set(&v);
            }
        }
        ("choose", Shape::File { folder, .. }) => {
            let folder = *folder;
            spawn_local(async move {
                if let Some(p) = crate::files::choose(&row.title, folder).await {
                    set(&short(&p));
                }
            });
        }
        _ => {}
    }
}

/// A path as it is written in a field.
#[must_use]
pub fn short(p: &Path) -> String {
    shellship_model::places::tilde(p)
}
