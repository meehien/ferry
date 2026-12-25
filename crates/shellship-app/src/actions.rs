//! Keys and menus from the list that all front ends share (actions.rs of shellship-model).

use shellship_model::actions::{self, Entry};
use shellship_model::shortcut::Shortcut;
use gtk::{gio, prelude::*};

fn is_here(id: &str) -> bool {
    actions::is_in(shellship_model::options::FrontEnd::Gtk, id)
}

pub fn install_keys(app: &adw::Application) {
    for a in actions::ACTIONS.iter().filter(|a| is_here(a.id)) {
        let keys: Vec<String> = actions::keys(a.id).iter().filter_map(|k| Shortcut::parse(k).ok()).map(|k| k.for_gtk()).collect();
        app.set_accels_for_action(&format!("win.{}", a.id), &keys.iter().map(String::as_str).collect::<Vec<_>>());
    }
}

/// The user changes keys in the settings.
pub fn follow_keys(app: &adw::Application) {
    install_keys(app);
    let app = app.clone();
    shellship_model::settings::listen(move |change| {
        if change == shellship_model::settings::Change::Keys {
            install_keys(&app);
        }
        true
    });
}

/// The tooltip of a widget that stays: its key can change.
pub fn tooltip(w: &impl IsA<gtk::Widget>, text: &'static str, id: &'static str) {
    w.set_tooltip_text(Some(&actions::tip(text, id)));
    let weak = w.upcast_ref::<gtk::Widget>().downgrade();
    shellship_model::settings::listen(move |change| {
        let Some(w) = weak.upgrade() else { return false };
        if change == shellship_model::settings::Change::Keys {
            w.set_tooltip_text(Some(&actions::tip(text, id)));
        }
        true
    });
}

/// While keys are recorded none of them does what it does otherwise. Gives them back.
pub fn without_keys(app: &gtk::Application) -> impl FnOnce() + 'static {
    let all: Vec<_> = app.list_action_descriptions().into_iter().map(|a| (app.accels_for_action(&a), a)).filter(|(k, _)| !k.is_empty()).collect();
    for (_, a) in &all {
        app.set_accels_for_action(a, &[]);
    }
    let app = app.clone();
    move || all.iter().for_each(|(k, a)| app.set_accels_for_action(a, &k.iter().map(|k| k.as_str()).collect::<Vec<_>>()))
}

/// A name in a menu, where "_" would mark the letter that chooses the item.
pub fn plain(name: &str) -> String {
    name.replace('_', "__")
}

fn fill_favorites(menu: &gio::Menu) {
    menu.remove_all();
    for p in shellship_model::places::places() {
        let item = gio::MenuItem::new(Some(&plain(&p.name)), None);
        item.set_action_and_target_value(Some("win.open-location"), Some(&p.id().to_variant()));
        menu.append_item(&item);
    }
}

fn custom(id: &str) -> gio::MenuItem {
    let item = gio::MenuItem::new(None, None);
    item.set_attribute_value("custom", Some(&id.to_variant()));
    item
}

pub fn menu(entries: Vec<Entry>) -> gio::Menu {
    let menu = gio::Menu::new();
    let mut entries = actions::only(entries, &is_here);
    // The first of the two brings a line with it, when there are any.
    if let Some(n) = entries.iter().position(|e| *e == Entry::Own("top-connections")) {
        entries.remove(n + 1);
    }
    for part in entries.split(|e| *e == Entry::Line) {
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
                // They have buttons, see sites.rs.
                Entry::Own("top-connections") => section.append_item(&custom(crate::sites::TOP)),
                Entry::Own("new-tab-connections") => section.append_item(&custom(crate::sites::NEW_TAB)),
                Entry::Own("connections") => {
                    let all = gio::Menu::new();
                    all.append_item(&custom(crate::sites::ALL));
                    section.append_submenu(Some("All Connections"), &all);
                }
                Entry::Own("favorites") => {
                    let all = gio::Menu::new();
                    fill_favorites(&all);
                    let weak = all.downgrade();
                    shellship_model::settings::listen(move |change| {
                        let Some(m) = weak.upgrade() else { return false };
                        if change == shellship_model::settings::Change::Favorites {
                            fill_favorites(&m);
                        }
                        true
                    });
                    section.append_submenu(Some("Favorites"), &all);
                }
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
