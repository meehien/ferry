//! The actions of shellship-model's list (menus, shortcuts and toolbar), done.

use std::rc::Rc;

use shellship_model::actions::{self, Entry, Facts};
use shellship_model::commands::{self, List};
use shellship_model::favorite::Favorite;
use shellship_model::settings::{self, Change, ColumnLayout};
use shellship_model::shortcut::Shortcut;
use shellship_model::tablook::{Look, TabOptions};
use shellship_model::vfs::Location;
use shellship_model::views::{self, Group};
use shellship_model::{options, sites, tags};

use crate::app::{JOBS, LAYOUT, PANES, SIDE, TOOLS, app};
use crate::files;
use crate::menu::{GroupStyle, Item, in_groups};
use crate::sheets::{self, tool};
use crate::{Front, for_gtk, front};

/// Whether the menus are in a bar. In the version for GTK they are at the end of the title bar if the user has not chosen that.
pub fn menu_bar() -> bool {
    settings::peek(|s| if front() == Front::Gtk { s.toolbar.gtk_menu_bar } else { s.toolbar.menu_bar })
}

/// Do an action by its name.
pub fn run(id: &str) {
    crate::heard::note(|| format!("run {id}"));
    let a = app();
    let t = a.tab();
    if commands::from_toolbar(id).is_some() {
        return files::command(id.trim_start_matches("command:"));
    }
    if let Some(mode) = id.strip_prefix("view-mode::") {
        views::set(&t.loc(), "view-mode", mode);
        return;
    }
    if let Some(how) = id.strip_prefix("panes::") {
        return settings::update(Change::Layout, |s| s.panes = how.into());
    }
    match id {
        "back" => t.browser.back(),
        "forward" => t.browser.forward(),
        "go-up" => t.browser.up(),
        "go-home" => t.browser.navigate(Location::home()),
        "reload" => t.browser.reload_now(),
        "quick-open" => sheets::small::quick_open(""),
        "add-favorite" => {
            let [l, r] = a.panes().map(|p| p.tab().loc());
            tool::open(Favorite::add([&l, &r], a.active()));
        }
        "open-selected" => files::open_selected(),
        "open-with" => files::choose_program(),
        "open-default" => files::open_in_default(),
        "edit" => files::edit_selected(),
        "preview" => sheets::small::preview(),
        "copy-to-other" => files::to_other(false),
        "move-to-other" => files::to_other(true),
        "copy-with-options" => files::with_options(),
        "copy-to" => files::to_folder(false),
        "move-to" => files::to_folder(true),
        "clipboard-cut" => files::to_clipboard(true),
        "clipboard-copy" => files::to_clipboard(false),
        "clipboard-paste" => files::paste(),
        "copy-name" => files::copy_as("name"),
        "copy-path" => files::copy_as("path"),
        "copy-url" => files::copy_as("url"),
        "new-folder" => files::new_folder(),
        "new-file" => files::new_file(),
        "new-folder-with" => files::new_folder_with(),
        "new-link" => files::new_link(),
        "change-link" => files::change_link(),
        "show-original" => files::show_original(),
        "rename" => files::rename(),
        "duplicate" => files::duplicate(),
        "delete" => files::delete(false),
        "delete-permanently" => files::delete(true),
        "compress" => files::compress(),
        "extract" => files::extract(),
        "compare" => files::compare(),
        "checksums" => sheets::checksums::open(),
        "get-info" => sheets::info::open(),
        "find" => tool::open(shellship_model::finder::Finder::open(&t.loc())),
        "select-all" => t.select_all(),
        "select-invert" => t.invert(),
        "quick-select" => sheets::small::quick_select(),
        "show-hidden" => {
            let on = !t.view.borrow().show_hidden;
            views::set(&t.loc(), "show-hidden", if on { "true" } else { "false" });
        }
        "view-options" => sheets::small::view_options(),
        "filter" => {
            if t.filtering.get() {
                t.end_filter();
                a.focus();
            } else {
                t.filtering.set(true);
                a.change(PANES);
            }
        }
        "show-sidebar" => {
            a.sidebar.set(!a.sidebar.get());
            a.change(LAYOUT | SIDE | TOOLS);
        }
        "show-transfers" => {
            a.bottom.toggle(0);
            a.change(JOBS);
        }
        // GTK and Qt: in a window of its own, where its text can be selected.
        "show-log" if !crate::desktop() => sheets::log::open(),
        "show-log" => {
            a.bottom.toggle(1);
            a.change(JOBS);
        }
        "close-tab" => a.pane().close(a.pane().at.get()),
        "close-other-tabs" => a.pane().close_others(),
        "new-tab" | "duplicate-tab" => a.open_as(Look { pinned: false, ..t.look() }, t.loc()),
        "pin-tab" => t.set_look(Look { pinned: !t.look().pinned, ..t.look() }),
        "tab-options" => tool::open(TabOptions::open(&t.loc(), t.look(), move |look| t.set_look(look))),
        "tab-to-other" => {
            a.other().open(t.loc());
        }
        "open-in-new-tab" => {
            for l in files::folders() {
                a.pane().open(l);
            }
        }
        "open-in-other" => {
            let mut all = files::folders().into_iter();
            if let Some(first) = all.next() {
                a.other().tab().browser.navigate(first);
            }
            for l in all {
                a.other().open(l);
            }
        }
        "swap-panes" => a.swap(),
        "mark-differences" => a.set_marking(!a.marking()),
        "sync-browsing" => {
            let on = !a.sync_browsing.get();
            a.sync_browsing.set(on);
            // GNOME says what will happen as a sentence.
            a.toast(if on { for_gtk("Sync Browsing on: entering a folder in one pane enters it in the other", "Sync Browsing on: steps repeat in the other pane") } else { "Sync Browsing off" });
            a.change(TOOLS);
        }
        "connect" => sheets::connection::quick(),
        "manage-connections" => sheets::connection::open(None),
        "connection-settings" => on_server(|s| sheets::connection::open(Some(&s.label()))),
        "server-information" => on_server(|s| sheets::small::server(&s)),
        "disconnect" => on_server(|s| app().disconnect(&s)),
        "ssh-keys" => sheets::keys::open(""),
        "new-key" => sheets::keys::open("new-key"),
        "import-key" => sheets::keys::open("import-key"),
        "known-hosts" => sheets::keys::open("known-hosts"),
        "key-settings" => sheets::settings::open("keys"),
        "terminal" => {
            if let Err(e) = shellship_model::terminal::open(&t.loc()) {
                a.toast(&e);
            }
        }
        "open-vscode" => {
            if let Err(e) = shellship_model::edit::open_folder_in_vscode(&t.loc()) {
                a.toast(&e);
            }
        }
        "sync" => {
            let [l, r] = a.panes().map(|p| p.tab().loc());
            let names = t.chosen().into_iter().map(|e| e.name).collect();
            tool::open(shellship_model::sync::Sync::open(&l, &r, names));
        }
        "saved" => tool::open(shellship_model::saved::Saved::open()),
        "workspaces" => sheets::small::workspaces(),
        "edit-commands" => sheets::settings::open("commands"),
        "show-menu-bar" => {
            let on = !menu_bar();
            settings::update(Change::Toolbar, |s| if front() == Front::Gtk { s.toolbar.gtk_menu_bar = on } else { options::show_bars(s, None, Some(on)) });
            if !on {
                a.toast(&format!("The menus are at the end of the toolbar now{}", with_keys("show-menu-bar")));
            }
        }
        "show-toolbar" => {
            let on = !settings::peek(|s| s.toolbar.visible);
            settings::update(Change::Toolbar, |s| options::show_bars(s, Some(on), None));
            // Qt says how it comes back.
            if !on && crate::qt() {
                a.toast("Toolbar hidden: Settings › Show Toolbar shows it again");
            }
        }
        "show-status-bar" => settings::update(Change::Layout, |s| s.status_bar = !s.status_bar),
        // GTK has it in a window of its own, too; the others only in the settings.
        "customize-toolbar" if front() == Front::Gtk => sheets::toolbar::open(),
        "customize-toolbar" => sheets::settings::open("toolbar"),
        "preferences" => sheets::settings::open(""),
        "shortcuts" => sheets::small::shortcuts(),
        "about" => sheets::small::about(),
        "quit" => sheets::small::quit(),
        _ => crate::heard::note(|| format!("unknown {id}")),
    }
}

fn with_keys(id: &str) -> String {
    actions::keys(id).first().map(|k| format!(" ({} brings the bar back)", crate::menu::keys(k))).unwrap_or_default()
}

fn on_server(f: impl FnOnce(shellship_model::vfs::Server)) {
    match app().tab().loc().server().cloned() {
        Some(s) => f(s),
        None => app().toast("This tab is not on a server"),
    }
}

/// Can it be done, and is it on (None: it is not for switching)?
#[must_use]
pub fn state(id: &str) -> (bool, Option<bool>) {
    let a = app();
    if a.pane().tabs.borrow().is_empty() {
        return (true, None);
    }
    let t = a.tab();
    let bar = |f: fn(&settings::ToolbarLayout) -> bool| settings::peek(|s| f(&s.toolbar));
    let on = match id {
        "show-hidden" => t.view.borrow().show_hidden,
        "show-sidebar" => a.sidebar.get(),
        "show-transfers" => a.bottom.is_shown(0),
        "show-log" => a.bottom.is_shown(1),
        "pin-tab" => t.look().pinned,
        "mark-differences" => a.marking(),
        "sync-browsing" => a.sync_browsing.get(),
        "filter" => t.filtering.get(),
        "show-menu-bar" => menu_bar(),
        "show-toolbar" => bar(|b| b.visible),
        "show-status-bar" => settings::peek(|s| s.status_bar),
        // The GTK version keeps them as they are, whatever the history holds.
        "back" | "forward" | "go-up" if front() == Front::Gtk => return (true, None),
        "back" => return (t.browser.can_go_back(), None),
        "forward" => return (t.browser.can_go_forward(), None),
        "go-up" => return (t.loc().parent().is_some(), None),
        _ => match id.split_once("::") {
            Some(("view-mode", m)) => t.view.borrow().mode == m,
            Some(("panes", p)) => settings::peek(|s| s.panes == p),
            _ => return (true, None),
        },
    };
    (true, Some(on))
}

/// An action as an entry of a menu.
#[must_use]
pub fn item(id: &'static str) -> Item {
    named(id, actions::label(id))
}

fn named(id: &'static str, label: &str) -> Item {
    let (enabled, on) = state(id);
    let mut i = Item::new(label, move || run(id)).id(id).when(enabled);
    // Qt's menus do not say that Return opens.
    if let Some(k) = actions::keys(id).first().map(String::as_str).or(actions::fixed(id)).filter(|k| *k != "Return" || !crate::qt()) {
        i = i.keys(k);
    }
    match on {
        Some(on) if id.contains("::") => i.radio(on),
        Some(on) if id != "filter" => i.on(on),
        _ => i,
    }
}

/// An action as it is now.
#[non_exhaustive]
pub struct Now {
    pub id: &'static str,
    pub label: &'static str,
    pub enabled: bool,
    pub on: Option<bool>,
}

/// All of them, for a toolkit that knows the actions of a window by their names.
#[must_use]
pub fn all() -> Vec<Now> {
    actions::ACTIONS
        .iter()
        .filter(|a| is_here(a.id))
        .map(|a| {
            let (enabled, on) = state(a.id);
            Now { id: a.id, label: a.label, enabled, on }
        })
        .collect()
}

/// macOS always shows the menus.
#[must_use]
pub fn is_here(id: &str) -> bool {
    !app().screen().is_mac() || id != "show-menu-bar"
}

/// A menu of shellship-model.
#[must_use]
pub fn entries(menu: Vec<Entry>) -> Vec<Item> {
    actions::only(actions::live(menu), &is_here).into_iter()
        .filter_map(|e| {
            Some(match e {
                Entry::Do { id, label } => named(id, label),
                Entry::Line => Item::line(),
                Entry::Sub(label, inside) => Item::sub(label, move || entries(inside.clone())),
                Entry::Heading(title) => Item::heading(title),
                Entry::Site(s) => site(*s),
                Entry::Own(own @ "connections") => Item::sub("All Connections", move || in_groups(entries(actions::connections(own)), GroupStyle::now())).id("connections").pictured("network-server"),
                Entry::Own("commands") => Item::sub("Commands", own_commands).id("commands"),
                Entry::Own("tags") => Item::sub("Tags", tag_menu).id("tags"),
                Entry::Own("sort-by") => Item::sub("Sort By", sort_menu).id("sort-by"),
                Entry::Own("group-by") => Item::sub("Group By", group_menu).id("group-by"),
                Entry::Own("favorites") => Item::sub("Favorites", crate::bars::favorites).id("favorites"),
                Entry::Own(_) => return None,
            })
        })
        .collect()
}

/// A connection: to open, or to pin.
fn site(s: sites::Site) -> Item {
    let (server, pin, pinned) = (s.server.clone(), s.server, s.pinned);
    Item::new(s.title, move || app().go(crate::bars::home_of(&server), false)).picture(&s.sign.icon, crate::bars::tint(&s.sign)).pin(pinned, move || sites::pin(&pin, !pinned))
}

fn own_commands() -> Vec<Item> {
    let mut all: Vec<Item> = commands::all(List::Commands).into_iter().map(|c| Item::new(c.title, move || files::command(&c.id)).keys(&c.shortcut)).collect();
    if !all.is_empty() {
        all.push(Item::line());
    }
    all.push(item("edit-commands"));
    all
}

fn tag_menu() -> Vec<Item> {
    let t = app().tab();
    let all = t.chosen();
    tags::COLOURS
        .iter()
        .map(|(id, label)| {
            let on = !all.is_empty() && all.iter().all(|e| e.tags.iter().any(|x| x == id));
            Item::new(*label, move || toggle_tag(id)).dot(crate::list::tag_colour(id)).on(on)
        })
        .collect()
}

fn toggle_tag(id: &str) {
    let t = app().tab();
    // GTK also says why.
    let Location::Local(dir) = t.loc() else { return app().toast(for_gtk("Tags are for local files (servers keep no tags over SFTP)", "Tags are for local files")) };
    let paths: Vec<_> = t.chosen().iter().map(|e| dir.join(&e.name)).collect();
    match tags::toggle(&paths, id) {
        Ok(_) => t.browser.reload(),
        Err(e) => app().toast(&format!("Can't tag: {e}")),
    }
}

fn sort_menu() -> Vec<Item> {
    let t = app().tab();
    let v = t.view.borrow().clone();
    let mut all: Vec<Item> = ColumnLayout::of(t.loc().server().is_some())
        .map(|(id, label)| {
            let (t, down) = (t.clone(), v.descending);
            Item::new(*label, move || t.sort_by(id, down)).radio(v.sort == *id)
        })
        .collect();
    all.push(Item::line());
    for (label, down) in [("Ascending", false), ("Descending", true)] {
        let (t, sort) = (t.clone(), v.sort.clone());
        all.push(Item::new(label, move || t.sort_by(&sort, down)).radio(v.descending == down));
    }
    all
}

fn group_menu() -> Vec<Item> {
    let t = app().tab();
    let now = t.view.borrow().group;
    Group::ALL
        .iter()
        .map(|(g, id, label)| {
            let loc = t.loc();
            Item::new(*label, move || {
                views::set(&loc, "group", id);
            })
            .radio(now == *g)
        })
        .collect()
}

/// Of the selected files, or of the folder.
pub fn context_menu(on_item: bool, at: (f32, f32)) {
    let a = app();
    let t = a.tab();
    let loc = t.loc();
    let mut f = Facts { remote: loc.server().is_some(), ..Facts::default() };
    let menu = if on_item {
        let all = t.chosen();
        f.files = all.iter().any(|e| !e.is_dir);
        f.folders = all.iter().any(|e| e.is_dir);
        f.link = matches!(all.as_slice(), [e] if e.is_link);
        f.archive = all.iter().any(|e| !e.is_dir && shellship_model::archives::is_archive(e));
        entries(actions::selection_menu(f))
    } else {
        let mut m = entries(actions::folder_menu());
        // A way back while a bar is hidden.
        let (bar, tools) = (menu_bar() || front() == Front::Gtk || a.screen().is_mac(), settings::peek(|s| s.toolbar.visible));
        if !bar || !tools {
            m.push(Item::line());
        }
        if !bar {
            m.push(item("show-menu-bar"));
        }
        if !tools {
            m.push(item("show-toolbar"));
        }
        m
    };
    crate::menu::open(menu, at, 0.0, 0.0);
}

/// Of the title of a column: which there are, and in which order.
pub fn head_menu(id: &str, at: (f32, f32)) {
    let t = app().tab();
    let loc = t.loc();
    let remote = loc.server().is_some();
    let now = t.view.borrow().columns.clone();
    let change = move |f: Box<dyn Fn(&mut ColumnLayout)>| {
        let loc = loc.clone();
        move || views::update(Some(&loc), |v| f(&mut v.columns))
    };
    let mut places = Vec::new();
    if id != "name" && !id.is_empty() {
        for (label, step) in [("Move Left", -1), ("Move Right", 1)] {
            let id = id.to_string();
            places.push(Item::new(label, change(Box::new(move |l| l.move_shown(&id, remote, step)))));
        }
    }
    // GTK has one short title, as it has one list.
    let gtk = front() == Front::Gtk;
    let title = if gtk { "Show Columns" } else if remote { "Columns on Servers" } else { "Columns in Local Folders" };
    // GTK begins with its place.
    let mut m = if gtk { std::mem::take(&mut places) } else { Vec::new() };
    m.push(Item::heading(title));
    for (c, label) in ColumnLayout::of(remote).filter(|(c, _)| *c != "name") {
        let on = now.shows(c, remote);
        m.push(Item::new(*label, change(Box::new(move |l| l.set_shown(c, remote, !on)))).on(on));
    }
    m.push(Item::line());
    m.extend(places);
    let (loc, side) = (t.loc(), usize::from(!Rc::ptr_eq(&t, &app().panes()[0].tab())));
    m.push(Item::new("Reset Columns", move || views::reset_columns(Some(&loc), Some(side))));
    crate::menu::open(m, at, 0.0, 0.0);
}

/// The action or command that has these keys.
#[must_use]
pub fn with_shortcut(keys: &Shortcut) -> Option<String> {
    if let Some(a) = actions::with_keys(keys) {
        return Some(a.id.to_string());
    }
    let own = commands::all(List::Commands).into_iter().find(|c| Shortcut::any(&c.shortcut).as_ref() == Ok(keys))?;
    Some(commands::toolbar_id(&own.id))
}
