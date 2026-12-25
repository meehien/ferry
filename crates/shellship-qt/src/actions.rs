//! The C interface, continued: names, keys and menus (actions.rs of shellship-model).

use std::ffi::c_char;

use shellship_model::actions::{self, Entry, Facts};

use crate::ffi::{arg, out};
use crate::options::{FIELD, ROW};

/// Label and keys, separated by spaces.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_action(id: *const c_char) -> *mut c_char {
    let id = unsafe { arg(id) };
    out([actions::label(&id), &actions::keys(&id).join(" ")].join(FIELD))
}

/// A text with the key of an action, for a tooltip.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_tip(text: *const c_char, id: *const c_char) -> *mut c_char {
    out(actions::tip(&unsafe { arg(text) }, &unsafe { arg(id) }))
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_hidden_items(n: u32) -> *mut c_char {
    out(actions::hidden_items(n))
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_shortcuts() -> *mut c_char {
    let mut rows = Vec::new();
    for (group, all) in actions::shortcuts() {
        rows.push([group, "", ""].join(FIELD));
        rows.extend(all.iter().map(|(label, keys)| ["", label, keys].join(FIELD)));
    }
    out(rows.join(ROW))
}

/// The entries of a menu, one a row: do (id, label), sub (label) up to its end, heading (title),
/// site (label, title, whether it is pinned), own (name) and line.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_menu(name: *const c_char, facts: i32) -> *mut c_char {
    let has = |bit: i32| facts & bit != 0;
    let facts = Facts { files: has(1), folders: has(2), link: has(4), archive: has(8), remote: has(16) };
    let menu = match unsafe { arg(name) }.as_str() {
        "selection" => actions::selection_menu(facts),
        "folder" => actions::folder_menu(),
        "tab" => actions::tab_menu(),
        "new-tab" => actions::new_tab_menu(facts.remote),
        "main" => actions::main_menu(),
        "connections-button" => actions::connections_button(),
        which @ ("connections" | "top-connections" | "new-tab-connections") => actions::connections(which),
        _ => actions::menu_bar(),
    };
    let mut rows = Vec::new();
    add(&actions::only(menu, &|_| true), &mut rows);
    out(rows.join(ROW))
}

/// How All Connections shows its groups, see `sites::GROUP_STYLES`.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_group_style() -> *mut c_char {
    out(shellship_model::sites::group_style().to_string())
}

fn add(menu: &[Entry], rows: &mut Vec<String>) {
    for e in menu {
        match e {
            Entry::Do { id, label } => rows.push(["do", id, label].join(FIELD)),
            Entry::Own(name) => rows.push(["own", name].join(FIELD)),
            Entry::Site(s) => rows.push(["site", &s.label, &s.title, if s.pinned { "1" } else { "0" }, &crate::ffi::picture(&s.sign)].join(FIELD)),
            Entry::Heading(title) => rows.push(["heading", title].join(FIELD)),
            Entry::Line => rows.push("line".into()),
            Entry::Sub(label, inside) => {
                rows.push(["sub", label].join(FIELD));
                add(inside, rows);
                rows.push("end".into());
            }
        }
    }
}

