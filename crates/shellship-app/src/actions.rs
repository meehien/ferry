//! Keys and menus from the list that all front ends share (actions.rs of shellship-model).

use shellship_model::actions::{self, Entry};
use shellship_model::shortcut::Shortcut;
use gtk::{gio, prelude::*};

/// GTK has no menu bar here, and its toolbar is the title bar.
const NOT_HERE: &[&str] = &["show-menu-bar", "show-toolbar"];

pub fn install_keys(app: &adw::Application) {
    for a in actions::ACTIONS.iter().filter(|a| !NOT_HERE.contains(&a.id)) {
        let keys: Vec<String> = actions::keys(a.id).iter().filter_map(|k| Shortcut::parse(k).ok()).map(|k| k.for_gtk()).collect();
        app.set_accels_for_action(&format!("win.{}", a.id), &keys.iter().map(String::as_str).collect::<Vec<_>>());
    }
}

pub fn menu(entries: Vec<Entry>) -> gio::Menu {
    let menu = gio::Menu::new();
    for part in actions::only(entries, &|id| !NOT_HERE.contains(&id)).split(|e| *e == Entry::Line) {
        let section = gio::Menu::new();
        for e in part {
            match e {
                Entry::Do { id, label } => {
                    let item = gio::MenuItem::new(Some(label), Some(&format!("win.{id}")));
                    // Keys of the list alone, which the application does not know.
                    if let Some(k) = actions::fixed(id).filter(|_| actions::keys(id).is_empty()).and_then(|k| Shortcut::any(k).ok()) {
                        item.set_attribute_value("accel", Some(&k.for_gtk().to_variant()));
                    }
                    section.append_item(&item);
                }
                Entry::Sub(label, inside) => section.append_submenu(Some(label), &self::menu(inside.clone())),
                Entry::Own("commands") => section.append_submenu(Some("Commands"), &crate::commands::menu()),
                Entry::Own("tags") => {
                    let tags = gio::Menu::new();
                    for (id, label) in crate::tags::COLOURS {
                        tags.append(Some(label), Some(&format!("win.toggle-tag::{id}")));
                    }
                    section.append_submenu(Some("Tags"), &tags);
                }
                Entry::Own("sort-by") => section.append_submenu(Some("Sort By"), &crate::viewoptions::sort_menu()),
                Entry::Own("group-by") => section.append_submenu(Some("Group By"), &crate::viewoptions::group_menu()),
                _ => {}
            }
        }
        menu.append_section(None, &section);
    }
    menu
}
