//! The pointer does what it should: buttons, menus, fields and lists are pressed where they are drawn.
#![cfg(feature = "shots")]

use shellship_desktop::app::app;
use shellship_desktop::stage::{self, Stage};
use i_slint_backend_testing::{AccessibleRole, ElementHandle, ElementRoot};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{LogicalPosition, Model};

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
    let all = app().ui.root_element().query_descendants().match_accessible_role(AccessibleRole::Button).find_all();
    all.into_iter().rfind(found).unwrap_or_else(|| panic!("no button “{label}”"))
}

fn on(s: &Stage, label: &str) {
    let b = button(label);
    let (at, size) = (b.absolute_position(), b.size());
    press(s, at.x + size.width / 2.0, at.y + size.height / 2.0);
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
    on(&s, "Connect");
    assert!(a.sheets.top().is_some(), "the window of the connections");
    stage::clear();
    // On macOS the system shows the menus.
    if !a.mac() {
        on(&s, "Settings");
        assert!(a.menus.is_open(), "a menu of the bar");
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
            let shown = a.menus.model();
            (0..shown.row_count()).filter_map(|n| shown.row_data(n)).map(|m| m.entries.row_data(m.current as usize).map(|e| e.label.to_string())).collect::<Vec<_>>()
        };
        let (tools, inside) = (middle("Tools"), middle("Saved Syncs and Searches…"));
        assert_eq!(marked(), [Some("Tools".into()), None]);
        for part in 1..=10u8 {
            let part = f32::from(part) / 10.0;
            stage::point(&s.window, tools.0 + (inside.0 - tools.0) * part, tools.1 + (inside.1 - tools.1) * part);
            let _ = s.draw();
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
    shellship_desktop::act::run("preferences");
    stage::settle();
    // By its title it goes with the pointer, and not out of reach.
    let place = |s: &Stage| {
        let _ = s.draw();
        let w = ElementHandle::find_by_element_type_name(&app().ui, "SheetView").last().expect("a window");
        (w.absolute_position().x, w.absolute_position().y, w.size().width)
    };
    let (x, y, _) = place(&s);
    drag(&s, (x + 200.0, y + 14.0), (x + 140.0, y + 54.0));
    let now = place(&s);
    assert_eq!((now.0, now.1), (x - 60.0, y + 40.0), "a window inside the window");
    drag(&s, (x + 140.0, y + 54.0), (-3000.0, -3000.0));
    let (x, y, w) = place(&s);
    assert!(x + w > 60.0 && y >= a.ui.get_title_height(), "{x} {y} {w}");
    stage::clear();
    // The right button on the status bar hides it.
    let _ = s.draw();
    let bar = ElementHandle::find_by_element_id(&a.ui, "PaneView::status-line").next().expect("a status bar");
    let position = LogicalPosition::new(bar.absolute_position().x + bar.size().width / 2.0, bar.absolute_position().y + bar.size().height / 2.0);
    stage::point(&s.window, position.x, position.y);
    s.window.dispatch_event(WindowEvent::PointerPressed { position, button: PointerEventButton::Right });
    s.window.dispatch_event(WindowEvent::PointerReleased { position, button: PointerEventButton::Right });
    let _ = s.draw();
    on(&s, "Show Status Bar");
    let shown = || shellship_model::settings::peek(|s| s.status_bar);
    assert!(!shown());
    shellship_desktop::act::run("show-status-bar");
    assert!(shown());
    stage::settle();
    let _ = s.draw();
    // The second row of the list
    let area = (a.ui.get_area_x(), a.ui.get_area_y());
    press(&s, area.0 + 60.0, area.1 + 130.0);
    assert_eq!(a.tab().chosen().len(), 1, "a row of a list");
    // A tab goes to the other pane, where it is let go.
    let [l, r] = a.panes();
    let extra = l.open(a.tab().loc());
    stage::settle();
    let _ = s.draw();
    let count = |p: &shellship_desktop::pane::Pane| p.tabs.borrow().len();
    let (left, right) = (count(&l), count(&r));
    let head = |n: usize| {
        let all = a.ui.root_element().query_descendants().match_accessible_role(AccessibleRole::Tab).find_all();
        let e = all.into_iter().filter(|e| e.size().width > 1.0).nth(n).expect("a tab");
        (e.absolute_position().x + 20.0, e.absolute_position().y + 15.0)
    };
    let from = head(l.at.get());
    drag(&s, from, (from.0 + 5.0, from.1 + 200.0));
    assert_eq!((count(&l), count(&r)), (left, right), "let go over its own pane");
    drag(&s, from, (area.0 + a.ui.get_area_width() * 0.75, area.1 + 200.0));
    assert_eq!((count(&l), count(&r)), (left - 1, right + 1), "to the other pane");
    assert!(std::rc::Rc::ptr_eq(&a.tab(), &extra) && a.active() == 1, "it is in front there");
    // The only one stays as well.
    while count(&l) > 1 {
        l.close(0);
    }
    stage::settle();
    let _ = s.draw();
    drag(&s, head(0), (area.0 + a.ui.get_area_width() * 0.75, area.1 + 200.0));
    assert_eq!((count(&l), count(&r)), (1, right + 2), "a pane keeps one");
}
