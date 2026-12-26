//! The pointer does what it should: buttons, menus, fields and lists are pressed where they are drawn.
#![cfg(feature = "shots")]

use shellship_desktop::screen::window;
use shellship_ui::inside::app::app;
use shellship_desktop::stage::{self, Stage};
use shellship_model::settings::{self, Zone};
use i_slint_backend_testing::{AccessibleRole, ElementHandle, ElementRoot};
use shellship_ui::Screen;
use shellship_ui::screen::ListText;
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, Model};

mod common;

fn press(s: &Stage, x: f32, y: f32) {
    let position = LogicalPosition::new(x, y);
    stage::point(&s.window, x, y);
    s.window.dispatch_event(WindowEvent::PointerPressed { position, button: PointerEventButton::Left });
    // A hand is never quite still.
    stage::point(&s.window, x + 1.0, y);
    s.window.dispatch_event(WindowEvent::PointerReleased { position, button: PointerEventButton::Left });
    stage::settle();
}

fn drag(s: &Stage, from: (f32, f32), to: (f32, f32)) {
    let at = |p: (f32, f32)| LogicalPosition::new(p.0, p.1);
    stage::point(&s.window, from.0, from.1);
    s.window.dispatch_event(WindowEvent::PointerPressed { position: at(from), button: PointerEventButton::Left });
    for n in 1..=4 {
        let part = n as f32 / 4.0;
        stage::point(&s.window, from.0 + (to.0 - from.0) * part, from.1 + (to.1 - from.1) * part);
        let _ = s.draw();
    }
    s.window.dispatch_event(WindowEvent::PointerReleased { position: at(to), button: PointerEventButton::Left });
    stage::settle();
}

/// The last one is on top.
fn button(label: &str) -> ElementHandle {
    let found = |e: &ElementHandle| e.accessible_label().is_some_and(|l| l == label) && e.size().width > 1.0 && e.computed_opacity() > 0.01;
    let all = window().ui.root_element().query_descendants().match_accessible_role(AccessibleRole::Button).find_all();
    all.into_iter().rfind(found).unwrap_or_else(|| panic!("no button “{label}”"))
}

fn on(s: &Stage, label: &str) {
    let b = button(label);
    let (at, size) = (b.absolute_position(), b.size());
    press(s, at.x + size.width / 2.0, at.y + size.height / 2.0);
}

/// The right button, on a button of the window.
fn menu_of(s: &Stage, label: &str) {
    let b = button(label);
    let position = LogicalPosition::new(b.absolute_position().x + b.size().width / 2.0, b.absolute_position().y + b.size().height / 2.0);
    stage::point(&s.window, position.x, position.y);
    s.window.dispatch_event(WindowEvent::PointerPressed { position, button: PointerEventButton::Right });
    s.window.dispatch_event(WindowEvent::PointerReleased { position, button: PointerEventButton::Right });
    stage::settle();
    let _ = s.draw();
}

#[test]
fn everything_is_pressed_where_it_is() {
    let s = stage::open(1280.0, 800.0, 1.0);
    let a = app();
    let _ = s.draw();
    on(&s, "Sidebar");
    assert!(a.sidebar.get(), "a button of the toolbar");
    on(&s, "Sidebar");
    assert!(!a.sidebar.get());
    on(&s, "Connections");
    on(&s, "Connect to Server…");
    let title = || a.sheets.top().map(|o| o.sheet.view().title).unwrap_or_default();
    assert_eq!(title(), "Connect to Server", "a small window");
    let _ = s.draw();
    on(&s, "More Options…");
    assert_eq!(title(), "Connections");
    stage::clear();
    // On macOS the system shows the menus.
    if !window().ui.get_mac() {
        on(&s, "Tools");
        assert!(window().menus.is_open(), "a menu of the bar");
        on(&s, "Settings…");
        assert!(a.sheets.top().is_some(), "an entry of a menu");
        stage::clear();
        // The same without a menu bar: the menus are in one of the toolbar, one inside the other.
        let menu_bar = |on: bool| shellship_model::settings::update(shellship_model::settings::Change::Toolbar, |s| s.toolbar.menu_bar = on);
        menu_bar(false);
        stage::settle();
        let _ = s.draw();
        for (entry, title) in [("Workspaces…", "Workspaces"), ("Saved Syncs and Searches…", "Saved Syncs and Searches"), ("Compare and Sync…", "Compare and Sync")] {
            on(&s, "Menu");
            on(&s, "Tools");
            on(&s, entry);
            assert_eq!(a.sheets.top().map(|o| o.sheet.view().title), Some(title.into()), "an entry of a menu in a menu");
            stage::clear();
        }
        // The highlight is where the pointer is, also beside an open menu. On the way into that one it stays.
        on(&s, "Menu");
        on(&s, "Tools");
        let middle = |label: &str| {
            let b = button(label);
            (b.absolute_position().x + b.size().width / 2.0, b.absolute_position().y + b.size().height / 2.0)
        };
        let marked = || {
            let shown = window().menus.model();
            (0..shown.row_count()).filter_map(|n| shown.row_data(n)).map(|m| m.entries.iter().zip(m.current.iter()).find(|(_, on)| *on).map(|(e, _)| e.label.to_string())).collect::<Vec<_>>()
        };
        let (tools, inside) = (middle("Tools"), middle("Saved Syncs and Searches…"));
        assert_eq!(marked(), [Some("Tools".into()), None]);
        for part in 1..=10u8 {
            let part = f32::from(part) / 10.0;
            stage::point(&s.window, tools.0 + (inside.0 - tools.0) * part, tools.1 + (inside.1 - tools.1) * part);
            let _ = s.draw();
            // A slow hand: each step is short, all of them take longer than a rest on one entry.
            stage::settle();
        }
        assert_eq!(marked(), [Some("Tools".into()), Some("Saved Syncs and Searches…".into())], "on the way into the menu beside");
        stage::point(&s.window, tools.0, tools.1);
        let _ = s.draw();
        let above = middle("Tools").1 - 24.0;
        for y in [tools.1 - 8.0, tools.1 - 16.0, above] {
            stage::point(&s.window, tools.0, y);
            let _ = s.draw();
        }
        assert!(marked()[0].as_deref().is_some_and(|l| l != "Tools"), "{:?}", marked());
        stage::clear();
        menu_bar(true);
        stage::settle();
        let _ = s.draw();
    }
    shellship_ui::inside::act::run("preferences");
    stage::settle();
    // By its title it goes with the pointer, and not out of reach.
    let place = |s: &Stage| {
        let _ = s.draw();
        let w = ElementHandle::find_by_element_type_name(&window().ui, "SheetView").last().expect("a window");
        (w.absolute_position().x, w.absolute_position().y, w.size().width)
    };
    let (x, y, _) = place(&s);
    drag(&s, (x + 200.0, y + 14.0), (x + 140.0, y + 54.0));
    let now = place(&s);
    assert_eq!((now.0, now.1), (x - 60.0, y + 40.0), "a window inside the window");
    drag(&s, (x + 140.0, y + 54.0), (-3000.0, -3000.0));
    let (x, y, w) = place(&s);
    assert!(x + w > 60.0 && y >= window().ui.get_title_height(), "{x} {y} {w}");
    stage::clear();
    // The right button on the status bar hides it.
    let _ = s.draw();
    let bar = ElementHandle::find_by_element_id(&window().ui, "PaneView::status-line").next().expect("a status bar");
    let position = LogicalPosition::new(bar.absolute_position().x + bar.size().width / 2.0, bar.absolute_position().y + bar.size().height / 2.0);
    stage::point(&s.window, position.x, position.y);
    s.window.dispatch_event(WindowEvent::PointerPressed { position, button: PointerEventButton::Right });
    s.window.dispatch_event(WindowEvent::PointerReleased { position, button: PointerEventButton::Right });
    let _ = s.draw();
    on(&s, "Show Status Bar");
    let shown = || shellship_model::settings::peek(|s| s.status_bar);
    assert!(!shown());
    shellship_ui::inside::act::run("show-status-bar");
    assert!(shown());
    stage::settle();
    let _ = s.draw();
    // The second row of the list
    let area = (window().ui.get_area_x(), window().ui.get_area_y());
    press(&s, area.0 + 60.0, area.1 + 130.0);
    assert_eq!(a.tab().chosen().len(), 1, "a row of a list");
    // Beside the tabs and on the status bar a click makes the pane the active one.
    for (x, active) in [(area.0 + window().ui.get_area_width() * 0.95, 1), (area.0 + window().ui.get_area_width() * 0.45, 0)] {
        for y in [area.1 + 15.0, area.1 + window().ui.get_area_height() - 10.0] {
            a.activate(1 - active);
            stage::settle();
            let _ = s.draw();
            let shown = a.panes()[active].at.get();
            press(&s, x, y);
            assert_eq!((a.active(), a.panes()[active].at.get()), (active, shown), "at {x}, {y}");
        }
    }
    // A tab goes to the other pane, where it is let go. It is held in the middle: macOS has the close button at the left.
    let own = window().ui.get_mac();
    let [l, r] = a.panes();
    for (mac, theme) in [(!own, "flat"), (own, "shellship-dark")] {
        // The tabs of this theme fill the whole bar.
        settings::update(settings::Change::Theme, |s| s.theme = theme.into());
        window().set_mac(mac);
        let extra = l.open(a.tab().loc());
        stage::settle();
        let _ = s.draw();
        let count = |p: &shellship_ui::inside::pane::Pane| p.tabs.borrow().len();
        let (left, right) = (count(&l), count(&r));
        let head = |n: usize| {
            let all = window().ui.root_element().query_descendants().match_accessible_role(AccessibleRole::Tab).find_all();
            let e = all.into_iter().filter(|e| e.size().width > 1.0).nth(n).expect("a tab");
            (e.absolute_position().x + e.size().width / 2.0, e.absolute_position().y + 15.0)
        };
        let from = head(l.at.get());
        drag(&s, from, (from.0 + 5.0, from.1 + 200.0));
        assert_eq!((count(&l), count(&r)), (left, right), "let go over its own pane");
        drag(&s, from, (area.0 + window().ui.get_area_width() * 0.75, area.1 + 200.0));
        assert_eq!((count(&l), count(&r)), (left - 1, right + 1), "to the other pane");
        assert!(std::rc::Rc::ptr_eq(&a.tab(), &extra) && a.active() == 1, "it is in front there");
        // The only one stays as well.
        while count(&l) > 1 {
            l.close(0);
        }
        stage::settle();
        let _ = s.draw();
        drag(&s, head(0), (area.0 + window().ui.get_area_width() * 0.75, area.1 + 200.0));
        assert_eq!((count(&l), count(&r)), (1, right + 2), "a pane keeps one");
    }
    stage::clear();

    // The menu of the toolbar changes what its buttons show, for one of them and for all.
    let wide = || button("Terminal").size().width > 60.0;
    let choose = |entries: &[&str]| {
        menu_of(&s, "Terminal");
        entries.iter().for_each(|e| on(&s, e));
        let _ = s.draw();
    };
    assert!(wide());
    choose(&["Hide Text on “Terminal”"]);
    assert!(!wide());
    choose(&["Show Text on “Terminal”"]);
    assert!(wide());
    choose(&["Icons and Text", "Icons Only"]);
    assert!(!wide());
    choose(&["Icons and Text", "Text Beside Icons"]);
    assert!(wide());
    choose(&["Remove “Terminal”"]);
    assert!(!settings::peek(|s| s.toolbar.contains("terminal")));
    settings::update(settings::Change::Toolbar, |s| s.toolbar = settings::ToolbarLayout::default());
    // Separators and spaces are added there, too, and a flexible space takes what is free.
    let right = || button("Terminal").absolute_position().x;
    stage::settle();
    let _ = s.draw();
    let x = right();
    menu_of(&s, "Connections");
    on(&s, "Add to Toolbar");
    on(&s, "Separator");
    let _ = s.draw();
    assert_eq!(settings::peek(|s| s.toolbar.end[1..4].join(" ")), "connections separator terminal");
    assert!((right() - x).abs() < 1.0 && button("Connections").absolute_position().x < x, "the end stays where it is");
    // With any font there is something free in a wide window.
    s.size(1600.0, 800.0, 1.0);
    let _ = s.draw();
    let left = button("Refresh").absolute_position().x;
    menu_of(&s, "Back");
    on(&s, "Add to Toolbar");
    on(&s, "Flexible Space");
    let _ = s.draw();
    assert!(button("Refresh").absolute_position().x > left + 60.0, "it is flexible");
    s.size(1280.0, 800.0, 1.0);
    settings::update(settings::Change::Toolbar, |s| s.toolbar = settings::ToolbarLayout::default());

    // The search field takes text, and Return searches.
    let _ = s.draw();
    let field = window().ui.root_element().query_descendants().match_accessible_role(AccessibleRole::TextInput).find_all();
    let field = field.into_iter().find(|e| e.accessible_label().is_some_and(|l| l == "Search")).expect("the search field");
    press(&s, field.absolute_position().x + 60.0, field.absolute_position().y + 12.0);
    assert!(a.sheets.top().is_none(), "a click only puts the cursor there");
    let keys = |all: &[&str]| {
        for key in all {
            s.window.dispatch_event(WindowEvent::KeyPressed { text: (*key).into() });
            s.window.dispatch_event(WindowEvent::KeyReleased { text: (*key).into() });
        }
        stage::settle();
        let _ = s.draw();
    };
    let narrowed = || a.tab().narrow.borrow().text.clone();
    keys(&["r", "e"]);
    assert_eq!((narrowed().as_str(), field.accessible_value().as_deref()), ("re", Some("re")), "while it is typed");
    keys(&["\u{1b}"]);
    assert_eq!((narrowed().as_str(), field.accessible_value().as_deref()), ("", Some("")), "Escape shows everything");
    press(&s, field.absolute_position().x + 60.0, field.absolute_position().y + 12.0);
    keys(&["r", "e", "p", "\n"]);
    assert_eq!((narrowed().as_str(), field.accessible_value().as_deref()), ("", Some("")));
    let o = a.sheets.top().expect("the search");
    assert!(o.sheet.view().rows.iter().any(|r| r.value == "rep"), "for what was typed");
    stage::clear();

    // A favorite is removed in the menu of the star, which stays open.
    let folders = || shellship_model::places::places().len();
    let before = folders();
    on(&s, "Favorites");
    window().menus.key("Down");
    stage::settle();
    let _ = s.draw();
    let first = shellship_model::places::places()[0].name.clone();
    on(&s, &format!("Remove “{first}”"));
    assert!(window().menus.is_open() && folders() == before - 1);
    window().menus.close();
    stage::settle();
    let _ = s.draw();
    // The menu of connections has all of them in one list, and the pin of one brings it to the front. Both menus stay.
    let shown = |level: usize| {
        let entries = window().menus.model().row_data(level).expect("a menu").entries;
        entries.iter().filter(|e| !e.line).map(|e| e.label.to_string()).collect::<Vec<_>>()
    };
    let point_at = |label: &str| {
        let b = button(label);
        stage::point(&s.window, b.absolute_position().x + 20.0, b.absolute_position().y + b.size().height / 2.0);
        stage::settle();
        let _ = s.draw();
    };
    on(&s, "Connections");
    let first = ["Manage Connections…", "Open Local", "Connect to Server…"];
    assert_eq!(shown(0), [&first[..], &["Raspberry Pi", "web", "All Connections"]].concat());
    on(&s, "All Connections");
    let _ = s.draw();
    assert_eq!(shown(1), ["Raspberry Pi", "Work", "Backup", "Work / Web", "Staging", "web", "~/.ssh/config", "database", "archive-of-the-department"]);
    point_at("Backup");
    on(&s, "Pin “Backup”");
    let _ = s.draw();
    assert_eq!(shown(0), [&first[..], &["Backup", "Raspberry Pi", "web", "All Connections"]].concat());
    on(&s, "Unpin “Backup”");
    let _ = s.draw();
    assert!(window().menus.model().row_count() == 2 && shown(0).len() == 6);
    window().menus.close();
    stage::settle();
    // A favorite can be a pair: it has a folder for each pane, and a name.
    let at = |p: &str| shellship_model::vfs::Location::Local(s.home.join(p));
    let (left, right) = (at("Documents/Reports"), at("Projects/website"));
    l.tab().browser.navigate(left.clone());
    r.tab().browser.navigate(right.clone());
    a.activate(1);
    stage::settle();
    let _ = s.draw();
    on(&s, "Favorites");
    on(&s, "Add to Favorites…");
    a.sheets.top().expect("a form").sheet.clone().set("name", "Both of them");
    let _ = s.draw();
    on(&s, "Add");
    l.tab().browser.navigate(at("Music"));
    r.tab().browser.navigate(at("Music"));
    stage::settle();
    let _ = s.draw();
    on(&s, "Favorites");
    on(&s, "Both of them");
    assert_eq!((l.tab().loc(), r.tab().loc(), a.active()), (left, right, 1));
    let _ = s.draw();
    // An item of the toolbar is dragged from one part to another.
    let row = |label: &str| {
        let all = ElementHandle::find_by_element_type_name(&window().ui, "FormRow").filter(|e| e.accessible_label().is_some_and(|l| l == label)).collect::<Vec<_>>();
        let e = all.last().unwrap_or_else(|| panic!("no row “{label}”"));
        (e.absolute_position().x, e.absolute_position().y, e.size().height)
    };
    let items = |z: Zone| settings::peek(|s| s.toolbar.zone(z).clone());
    settings::update(settings::Change::Toolbar, |s| {
        for (z, all) in [(Zone::Start, vec!["back-forward", "favorites"]), (Zone::Center, vec!["terminal"]), (Zone::End, vec!["connect"])] {
            *s.toolbar.zone_mut(z) = all.into_iter().map(String::from).collect();
        }
    });
    shellship_ui::inside::sheets::settings::open("toolbar");
    stage::settle();
    let _ = s.draw();
    let scroll = |to: &str| {
        // Down to the items
        let e = ElementHandle::find_by_element_type_name(&window().ui, "SheetView").last().expect("a window");
        let position = LogicalPosition::new(e.absolute_position().x + e.size().width * 0.6, e.absolute_position().y + e.size().height * 0.6);
        s.window.dispatch_event(WindowEvent::PointerScrolled { position, delta_x: 0.0, delta_y: -2000.0 });
        let _ = s.draw();
        row(to)
    };
    let from = scroll("Terminal");
    let to = row("Favorites");
    drag(&s, (from.0 + 40.0, from.1 + from.2 / 2.0), (to.0 + 60.0, to.1 + 6.0));
    assert_eq!((items(Zone::Start), items(Zone::Center)), (vec!["back-forward".into(), "terminal".into(), "favorites".into()], vec![]), "before an item of another part");
    let _ = s.draw();
    let (from, to) = (row("Terminal"), row("Items in the Middle"));
    drag(&s, (from.0 + 40.0, from.1 + from.2 / 2.0), (to.0 + 60.0, to.1 + to.2 / 2.0));
    assert_eq!(items(Zone::Center), ["terminal"], "to a part that is empty");
    let _ = s.draw();
    let (from, to) = (row("Terminal"), row("Connect"));
    drag(&s, (from.0 + 40.0, from.1 + from.2 / 2.0), (to.0 + 60.0, to.1 + to.2 - 7.0));
    assert_eq!(items(Zone::End), ["connect", "terminal"], "behind the last one");
    stage::clear();

    // A group of connections is closed with a click, and opened with another one.
    let line = |label: &str| {
        let all = window().ui.root_element().query_descendants().match_accessible_role(AccessibleRole::ListItem).find_all();
        let e = all.into_iter().rfind(|e| e.accessible_label().is_some_and(|l| l == label) && e.size().width > 1.0)?;
        Some((e.absolute_position().x + 40.0, e.absolute_position().y + e.size().height / 2.0))
    };
    shellship_ui::inside::act::run("manage-connections");
    stage::settle();
    let _ = s.draw();
    assert!(line("Staging").is_some() && line("Backup").is_some());
    let work = line("Work").expect("a group");
    press(&s, work.0, work.1);
    let _ = s.draw();
    assert!(line("Staging").is_none() && line("Backup").is_none() && line("Raspberry Pi").is_some(), "closed");
    press(&s, work.0, work.1);
    let _ = s.draw();
    let staging = line("Staging").expect("open again");
    press(&s, staging.0, staging.1);
    let _ = s.draw();
    assert_eq!(a.sheets.top().map(|o| o.sheet.view().heading), Some("Staging".into()));
    // Its key is one of the menu.
    let (x, y, high) = scroll("SSH key");
    let all = window().ui.root_element().query_descendants().match_accessible_role(AccessibleRole::Button).find_all();
    let choose = all.into_iter().find(|e| e.accessible_label().is_some_and(|l| l == "Choose…") && e.absolute_position().x > x && (y..y + high).contains(&e.absolute_position().y)).expect("its button");
    press(&s, choose.absolute_position().x + 20.0, choose.absolute_position().y + 10.0);
    let _ = s.draw();
    assert!(window().menus.is_open());
    assert!(button("From a File…").size().width > 1.0);
    stage::clear();

    // A connection gets an icon, and goes back to the usual one.
    shellship_ui::inside::sheets::connection::open(Some("web"));
    stage::settle();
    let icon = || shellship_model::sites::value("web", "icon");
    for (choice, saved) in [("nas", "nas"), ("", "")] {
        let form = a.sheets.top().expect("the form");
        form.sheet.clone().press("icon", "choose", (0.0, 0.0));
        stage::settle();
        let window = a.sheets.top().expect("the icons");
        assert_eq!(window.sheet.view().title, "Icon");
        window.sheet.clone().find("storage");
        assert_eq!(window.sheet.view().rows.len(), 2, "one group");
        if choice.is_empty() { window.sheet.clone().button("default", (0.0, 0.0)) } else { window.sheet.clone().press("icons", choice, (0.0, 0.0)) }
        stage::settle();
        form.sheet.clone().button("save", (0.0, 0.0));
        stage::settle();
        assert_eq!(icon(), saved);
    }
    stage::clear();

    // A key with a passphrase is imported for a connection; a wrong passphrase asks again.
    let keys = stage::keys();
    shellship_ui::inside::menu::open(keys.menu(Some(1)), (400.0, 300.0), 0.0, 0.0);
    stage::pick("Import…");
    let answer = |pass: &str| {
        let o = a.sheets.top().expect("a question");
        o.sheet.clone().set("pass", pass);
        o.sheet.clone().button("ok", (0.0, 0.0));
        stage::settle();
    };
    // The passphrase takes a while.
    let wait = |done: &dyn Fn() -> bool| {
        for _ in 0..100 {
            if done() {
                return true;
            }
            stage::settle();
        }
        false
    };
    answer("wrong");
    assert!(wait(&|| a.sheets.top().is_some_and(|o| o.sheet.view().title == "Import office" && !o.sheet.view().status.is_empty())), "the same question");
    answer("secret");
    assert!(wait(&|| keys.sheet.view().count == 3 && !keys.sheet.view().busy), "a third key");
    let own = shellship_model::keystore::list();
    assert_eq!(own.iter().map(|k| (k.name(), k.encrypted)).collect::<Vec<_>>(), [("office".to_string(), Some(true))]);
    // For all connections, until the user keeps it for those that choose it.
    keys.select([0]);
    assert_eq!(keys.sheet.line(0).cells[2], "All connections");
    let backup = |set: &str| {
        let mut d = shellship_model::sites::Draft::load(Some("admin@backup.example.org"));
        d.set("key-file", set);
        d.save(true).unwrap();
    };
    backup(&own[0].private.display().to_string());
    let menu = keys.sheet.clone().menu(&[0]);
    assert!(menu[0].on == Some(true), "Offer to All Connections");
    keys.sheet.clone().button("all", (0.0, 0.0));
    assert!(wait(&|| !keys.sheet.view().busy && keys.sheet.line(0).cells[2] == "Only Backup"), "{}", keys.sheet.line(0).cells[2]);
    backup("");
    keys.sheet.clone().button("all", (0.0, 0.0));
    assert!(wait(&|| !keys.sheet.view().busy && keys.sheet.line(0).cells[2] == "All connections"));
    stage::clear();
    hover_texts(&s);
    double_clicks_on_the_title(&s);
}

/// They end with whatever happens next, also when what they belong to is gone.
/// A double click on an empty place of the title makes the window large and small again, each time once.
fn double_clicks_on_the_title(s: &Stage) {
    stage::clear();
    settings::update(settings::Change::Toolbar, |s| s.toolbar.blend = true);
    stage::settle();
    let _ = s.draw();
    let large = || window().ui.window().is_maximized();
    let (x, y) = (700.0, window().ui.get_title_height() / 2.0);
    assert!(y > 10.0 && !large());
    let click = || {
        let (position, button) = (LogicalPosition::new(x, y), PointerEventButton::Left);
        stage::point(&s.window, x, y);
        s.window.dispatch_event(WindowEvent::PointerPressed { position, button });
        s.window.dispatch_event(WindowEvent::PointerReleased { position, button });
    };
    for wanted in [true, false, true, false] {
        click();
        assert_eq!(large(), !wanted, "one click");
        click();
        stage::settle();
        assert_eq!(large(), wanted, "a double click");
        // The next one is not the third of a row.
        press(s, 640.0, 600.0);
        let _ = s.draw();
    }
    // The second press can also be the start of a drag, and that is no double click.
    click();
    drag(s, (x, y), (x + 40.0, y + 5.0));
    assert!(!large(), "the window was only moved");
}

fn hover_texts(s: &Stage) {
    use shellship_desktop::start::heard;
    use slint::winit_030::winit::dpi::PhysicalPosition;
    use slint::winit_030::winit::event::{DeviceId, MouseScrollDelta, TouchPhase, WindowEvent as Event};
    let w = window();
    let tip = || w.ui.global::<shellship_desktop::ui::Tip>();
    let b = button("New Tab");
    let (x, y) = (b.absolute_position().x + b.size().width / 2.0, b.absolute_position().y + b.size().height / 2.0);
    let move_to = |x: f32, y: f32| {
        heard(&Event::CursorMoved { device_id: DeviceId::dummy(), position: PhysicalPosition::new(x.into(), y.into()) });
        stage::point(&s.window, x, y);
    };
    // The time that the pointer rests is what counts here.
    let comes = || (0..120).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(10));
        stage::settle();
        tip().get_shown()
    });
    let device_id = DeviceId::dummy();
    for (what, end) in [
        ("another program", Event::Focused(false)),
        ("out of the window", Event::CursorLeft { device_id }),
        ("the wheel", Event::MouseWheel { device_id, delta: MouseScrollDelta::LineDelta(0.0, 1.0), phase: TouchPhase::Moved }),
    ] {
        move_to(x, y);
        assert!(comes() && tip().get_text() == "New Tab", "before {what}");
        move_to(x + 2.0, y);
        assert!(tip().get_shown(), "it stays on its button");
        heard(&end);
        assert!(!tip().get_shown() && !comes(), "{what}");
        move_to(x, y + 300.0);
        stage::settle();
    }
    // Its button is gone: only the window hears where the pointer goes.
    move_to(x, y);
    assert!(comes());
    heard(&Event::CursorMoved { device_id, position: PhysicalPosition::new(f64::from(x), f64::from(y) + 300.0) });
    assert!(!tip().get_shown());
    stage::clear();
}

/// The line between two columns is the right edge of the one on its left and stays below the pointer. Only these two
/// change, and only in this pane. (Its own process: a program has one window.)
#[test]
fn the_edge_of_a_column() {
    let run = |test: &str| common::run_parts(test, &["1".into()], &[]).remove(0).1;
    let out = run("edges");
    assert!(out.status.success(), "{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
}

#[test]
#[ignore = "started by the_edge_of_a_column"]
fn edges() {
    if std::env::var_os("PART").is_none() {
        return;
    }
    let s = stage::open(1800.0, 800.0, 1.0);
    let _ = s.draw();
    // Where each title begins, and where the last one ends.
    let heads = |pane: usize| -> Vec<(String, f32, f32)> {
        let head = common::below(&window().ui.root_element(), "Heads").remove(pane);
        let all = head.query_descendants().match_accessible_role(AccessibleRole::Button).find_all();
        all.iter().map(|b| (b.accessible_label().unwrap().to_string(), b.absolute_position().x, b.size().width)).collect()
    };
    let y = button("Size").absolute_position().y + 10.0;
    for (at, by) in [(2, 30.0), (2, -20.0), (1, 25.0), (1, 2000.0)] {
        for pane in 0..2 {
            let (before, other) = (heads(pane), heads(1 - pane));
            drag(&s, (before[at].1, y), (before[at].1 + by, y));
            let _ = s.draw();
            let after = heads(pane);
            assert_eq!(heads(1 - pane), other, "the other pane stays as it is");
            let moved = after[at].1 - before[at].1;
            assert!(if by > 1000.0 { after[at].2 == shellship_model::arrange::COLUMN_LEAST as f32 } else { (moved - by).abs() <= 1.0 }, "the line went {moved} and the pointer {by}");
            for (n, (a, b)) in before.iter().zip(&after).enumerate() {
                let wider = if n + 1 == at { moved } else if n == at { -moved } else { 0.0 };
                assert!((b.2 - a.2 - wider).abs() <= 1.0, "{} from {} to {} at line {at}", a.0, a.2, b.2);
            }
        }
    }
    // Pressed twice, the column on the left of the line becomes as wide as its longest text, whatever it was before.
    let twice = |x: f32| {
        press(&s, x, y);
        press(&s, x, y);
        let _ = s.draw();
    };
    let longest = |head: &(String, f32, f32)| {
        let texts = common::below(&window().ui.root_element(), "FileRow").into_iter().flat_map(|r| common::below(&r, "Label"));
        let inside = texts.filter(|t| (head.1..head.1 + head.2).contains(&t.absolute_position().x));
        inside.map(|t| window().text_width(&t.accessible_label().unwrap_or_default(), ListText::Cell)).fold(0.0, f32::max)
    };
    for by in [90.0, -300.0] {
        drag(&s, (heads(0)[2].1, y), (heads(0)[2].1 + by, y));
        let before = heads(0);
        twice(before[2].1);
        let after = heads(0);
        let room = after[1].2 - longest(&after[1]);
        assert!((18.0..22.0).contains(&room) || after[1].2 < 60.0, "{} is {} wide, {room} more than its text", after[1].0, after[1].2);
        assert!(before.iter().zip(&after).skip(2).all(|(a, b)| (a.2 - b.2).abs() <= 1.0), "the others stay as they are");
    }
    // Both are kept, each for its side.
    let [left, right] = [0, 1].map(shellship_model::views::widths);
    assert!(!left.is_empty() && !right.is_empty());
}
