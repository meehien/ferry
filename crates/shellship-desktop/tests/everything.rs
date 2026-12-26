//! Everything that the window has is used: each element of each scene is pressed, each action is done and each shortcut
//! typed. Nothing is listed here. What there is comes from the window itself, and what has never been used is a fault, so
//! that something new cannot be forgotten. The scenes are shared out to several processes.
#![cfg(feature = "shots")]

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};
use std::time::{Duration, Instant};

use i_slint_backend_testing::{AccessibleRole, ElementHandle, ElementRoot};
use shellship_desktop::screen::window as the_window;
use shellship_ui::inside::app::app;
use shellship_desktop::stage::{self, Before, Stage};
use shellship_desktop::ui::Dbg;
use shellship_ui::inside::{act, heard};
use shellship_model::actions::{self, ACTIONS};
use shellship_model::options::FrontEnd;
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition};

mod common;
use common::{Area, faults, layers, uneven};

/// What an action does that cannot be seen in the window.
const UNSEEN: &[(&str, &str)] = &[("reload", "the folder is the same"), ("quit", "there is no window that could close")];

/// Buttons whose press leaves the picture as it is, and why. Each other one has to change something.
const SAME: &[(&[&str], &str)] = &[
    (&["Choose…", "Import…", "Export…"], "the system asks for a file, and there is none here"),
    (&["Copy All"], "it is in the clipboard"),
    (&["Refresh", "Try Again", "Retry", "Compare Again"], "it is the same again"),
    (&["Minimize", "Maximize", "Close ShellShip"], "there is no window on a screen"),
    (&["List", "Transfers", "Documents", "website", "here"], "it is what is shown already"),
    (&["Sort By"], "the scene has opened it"),
    (&["New"], "the empty connection is shown already"),
    (&["Unpin “Raspberry Pi”"], "the scene has made a menu that does not follow"),
];

/// What says nothing about the user: the window tells its sizes, and where the pointer is.
const ALWAYS: [&str; 6] = ["field", "pane-size", "menu-place", "menu-hover", "key-first", "key"];

const ACTION_PARTS: usize = 3;

// ---- the elements --------------------------------------------------------------------------------------

struct Element {
    key: String,
    role: AccessibleRole,
    at: Area,
    enabled: bool,
    element: ElementHandle,
}

fn title() -> String {
    app().sheets.top().map(|o| o.sheet.view().title).unwrap_or_default()
}

/// All that can be used now, each kind once: the first two rows of each list count.
fn elements(s: &Stage) -> Vec<Element> {
    let _ = s.draw();
    let size = s.window.size().to_logical(1.0);
    let window = Area { x: 0.0, y: 0.0, w: size.width, h: size.height };
    let used = [AccessibleRole::Button, AccessibleRole::Checkbox, AccessibleRole::Switch, AccessibleRole::Combobox, AccessibleRole::TextInput, AccessibleRole::ListItem, AccessibleRole::Tab];
    let mut all = Vec::new();
    // Below a menu or a window inside the window nothing can be reached; without one, everything can.
    let parts: Vec<(String, Area)> = layers(&the_window().ui).iter().map(|l| (l.type_name().unwrap_or_default().to_string(), Area::of(l))).collect();
    let below = !the_window().menus.is_open() && app().sheets.is_empty();
    let on_top = if below { vec![the_window().ui.root_element()] } else { layers(&the_window().ui) };
    for l in on_top {
        let own = Area::of(&l).both(window);
        let views: Vec<(Area, Vec<Area>)> = ["ListView", "ScrollView", "Flickable"].iter().flat_map(|k| common::below(&l, k)).map(|v| (Area::of(&v), v.query_descendants().find_all().iter().map(Area::of).collect())).collect();
        let mut rows: BTreeMap<usize, usize> = BTreeMap::new();
        for role in used {
            for e in l.query_descendants().match_accessible_role(role).find_all() {
                let at = Area::of(&e);
                let inside: Vec<usize> = (0..views.len()).filter(|i| views[*i].1.contains(&at)).collect();
                let seen = inside.iter().fold(own, |s, i| s.both(views[*i].0)).both(at);
                let only_read = role == AccessibleRole::TextInput && e.accessible_read_only() == Some(true);
                if only_read || !seen.is_seen() || seen.h < at.h / 2.0 || e.computed_opacity() < 0.01 {
                    continue;
                }
                // “2 failed” is the same as “3 failed”.
                let mut name = e.accessible_label().unwrap_or_default().replace(|c: char| c.is_ascii_digit(), "#");
                if role == AccessibleRole::ListItem {
                    let list = inside.first().copied().unwrap_or(usize::MAX);
                    let n = rows.entry(list).or_default();
                    *n += 1;
                    if *n > 2 {
                        continue;
                    }
                    name = format!("row {n} of list {list}");
                }
                let kind = parts.iter().find(|(_, p)| p.both(Area { x: at.x + at.w / 2.0 - 1.0, y: at.y + at.h / 2.0 - 1.0, w: 2.0, h: 2.0 }).is_seen()).map_or("window", |(k, _)| k);
                all.push(Element { key: format!("{kind} “{}”: {role:?} “{name}”", title()), role, at: seen, enabled: e.accessible_enabled() != Some(false), element: e });
            }
        }
    }
    // Of a field of many alike, as the icons to choose from, the first ones are enough.
    let size = |e: &Element| (e.at.w.round() as i32, e.at.h.round() as i32);
    let mut alike: BTreeMap<(i32, i32), usize> = BTreeMap::new();
    for e in all.iter().filter(|e| e.role == AccessibleRole::Button && !below) {
        *alike.entry(size(e)).or_default() += 1;
    }
    let mut left: BTreeMap<(i32, i32), usize> = alike.iter().filter(|(_, n)| **n > 20).map(|(k, _)| (*k, 4)).collect();
    all.retain(|e| match left.get_mut(&size(e)) {
        Some(n) if e.role == AccessibleRole::Button => {
            *n = n.saturating_sub(1);
            *n > 0
        }
        _ => true,
    });
    all
}

fn press(s: &Stage, at: Area, button: PointerEventButton) {
    let position = LogicalPosition::new(at.x + at.w / 2.0, at.y + at.h / 2.0);
    stage::point(&s.window, position.x, position.y);
    s.window.dispatch_event(WindowEvent::PointerPressed { position, button });
    s.window.dispatch_event(WindowEvent::PointerReleased { position, button });
    stage::settle();
    let _ = s.draw();
}

fn heard() -> Vec<String> {
    let all = heard::take();
    for h in &all {
        println!("HEARD {h}");
    }
    all.into_iter().filter(|h| !ALWAYS.contains(&h.as_str())).collect()
}

fn type_one(s: &Stage, text: slint::SharedString) {
    s.window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    s.window.dispatch_event(WindowEvent::KeyReleased { text });
    stage::settle();
}

/// The first process that sees something presses it.
fn is_mine(key: &str) -> bool {
    let mut h = std::hash::DefaultHasher::new();
    key.hash(&mut h);
    std::env::var_os("TAKEN").is_none_or(|d| std::fs::File::create_new(std::path::Path::new(&d).join(h.finish().to_string())).is_ok())
}

// ---- the parts of the test -----------------------------------------------------------------------------

/// The scenes that are `mine`. Each is reached through the ones before it, because they build on each other.
fn press_all(s: &Stage, mine: impl Fn(usize, &str) -> bool) {
    let scenes = stage::scenes();
    let last = scenes.iter().enumerate().filter(|(n, (name, _))| mine(*n, name)).map(|(n, _)| n).max().expect("a scene");
    let mut done = BTreeSet::new();
    let mut before = Before::take();
    for (n, (scene, show)) in scenes.iter().enumerate() {
        if n > last {
            break;
        }
        if !mine(n, scene) {
            // The state that the scene leaves is needed, its picture is not.
            stage::clear();
            show(&app());
            stage::settle();
            before = Before::take();
            continue;
        }
        // Always the same way: the window becomes narrow after it was shown.
        let again = |before: &Before, (w, h): (f32, f32)| {
            s.size(1280.0, 800.0, 1.0);
            before.restore(s);
            let _ = s.draw();
            s.window.dispatch_event(WindowEvent::PointerExited);
            show(&app());
            stage::settle();
            if w < 1280.0 {
                s.size(w, h, 1.0);
            }
        };
        stage::clear();
        // What is under the pointer is shown in another way.
        s.window.dispatch_event(WindowEvent::PointerExited);
        show(&app());
        stage::settle();
        let after = Before::take();
        // A narrow window has other buttons: for what has no room.
        for (w, h) in [(1280.0, 800.0), (720.0, 440.0)] {
        // Only what the scene itself has, and not what is left of the one before it.
        again(&before, (w, h));
        let wanted: Vec<String> = elements(s).into_iter().filter(|e| e.enabled && !done.contains(&e.key)).map(|e| e.key).collect();
        for key in wanted {
            // Only these, to look into something: ONLY="Search settings"
            let not_looked_for = std::env::var("ONLY").is_ok_and(|o| !key.contains(&o));
            if not_looked_for || !done.insert(key.clone()) || !is_mine(&key) {
                continue;
            }
            let begin = Instant::now();
            let find = || elements(s).into_iter().find(|e| e.key == key && e.enabled);
            let mut e = find();
            if e.is_none() {
                again(&before, (w, h));
                e = find();
            }
            let Some(e) = e else {
                println!("FAULT {scene}: {key} did not come back");
                continue;
            };
            println!("PRESS {scene}: {key}");
            let _ = heard();
            let value = e.element.accessible_value();
            // The pointer changes what it is over, and opens a menu inside a menu.
            if !the_window().menus.is_open() {
                stage::point(&s.window, e.at.x + e.at.w / 2.0, e.at.y + e.at.h / 2.0);
                stage::settle();
            }
            let old = s.draw().2;
            let in_front = e.element.accessible_item_selected() == Some(true);
            press(s, e.at, PointerEventButton::Left);
            if e.role == AccessibleRole::TextInput {
                type_one(s, "a".into());
                let _ = s.draw();
                // A password is not told.
                if e.element.accessible_value() == value && heard().is_empty() {
                    println!("FAULT {scene}: nothing can be typed at {key} {:?}", e.at);
                }
            } else if heard().is_empty() {
                println!("FAULT {scene}: nothing happens at {key} {:?}", e.at);
            } else if e.role != AccessibleRole::ListItem && !in_front && s.draw().2 == old && !SAME.iter().any(|(l, _)| l.iter().any(|l| key.ends_with(&format!(" “{l}”")))) {
                println!("FAULT {scene}: nothing changes with {key}");
            }
            if e.role == AccessibleRole::TextInput {
                type_one(s, char::from(Key::Return).into());
            }
            // It can have closed the program.
            shellship_model::jobs::goes_on();
            if let Some(e) = find() {
                press(s, e.at, PointerEventButton::Right);
                let _ = heard();
                the_window().menus.close();
            }
            println!("TOOK {:.2} {scene}: {key}", begin.elapsed().as_secs_f32());
        }
        after.restore(s);
        }
        s.size(1280.0, 800.0, 1.0);
        before = after;
    }
}

/// What needs more than a click: two of them, a drag, another button or a key.
fn gestures(s: &Stage) {
    let a = app();
    let before = Before::take();
    let middle = |e: &ElementHandle| (e.absolute_position().x + e.size().width / 2.0, e.absolute_position().y + e.size().height / 2.0);
    let of = |kind: &str| ElementHandle::find_by_element_type_name(&the_window().ui, kind).filter(|e| Area::of(e).is_seen()).collect::<Vec<_>>();
    let with = |role: AccessibleRole| the_window().ui.root_element().query_descendants().match_accessible_role(role).find_all().into_iter().filter(|e| Area::of(e).is_seen()).collect::<Vec<_>>();
    let button = |label: &str| with(AccessibleRole::Button).into_iter().rfind(|e| e.accessible_label().is_some_and(|l| l == label)).unwrap_or_else(|| panic!("no button “{label}”"));
    let at = |(x, y): (f32, f32)| Area { x: x - 1.0, y: y - 1.0, w: 2.0, h: 2.0 };
    let twice = |p: (f32, f32)| {
        for _ in 0..2 {
            let (position, button) = (LogicalPosition::new(p.0, p.1), PointerEventButton::Left);
            stage::point(&s.window, p.0, p.1);
            s.window.dispatch_event(WindowEvent::PointerPressed { position, button });
            s.window.dispatch_event(WindowEvent::PointerReleased { position, button });
        }
        stage::settle();
        let _ = s.draw();
    };
    let drag = |from: (f32, f32), to: (f32, f32)| {
        let button = PointerEventButton::Left;
        stage::point(&s.window, from.0, from.1);
        s.window.dispatch_event(WindowEvent::PointerPressed { position: LogicalPosition::new(from.0, from.1), button });
        for n in 1..=4 {
            let part = n as f32 / 4.0;
            stage::point(&s.window, from.0 + (to.0 - from.0) * part, from.1 + (to.1 - from.1) * part);
            let _ = s.draw();
        }
        s.window.dispatch_event(WindowEvent::PointerReleased { position: LogicalPosition::new(to.0, to.1), button });
        stage::settle();
        let _ = s.draw();
    };
    // What each step has to bring.
    let expect = |what: &str, names: &[&str]| {
        println!("PRESS {what}");
        let all = heard();
        for n in names {
            if !all.iter().any(|h| h == n) {
                println!("FAULT {what} does not bring “{n}”, only {all:?}");
            }
        }
    };
    let fresh = || {
        before.restore(s);
        let _ = s.draw();
        let _ = heard();
    };

    fresh();
    let row = middle(&of("FileRow")[2]);
    press(s, at(row), PointerEventButton::Back);
    press(s, at(row), PointerEventButton::Forward);
    expect("the buttons at the side of a mouse", &["back", "forward"]);
    twice(row);
    expect("a double click on a file", &["press", "open"]);
    fresh();
    let window = s.window.size().to_logical(1.0);
    drag(row, (window.width * 0.75, window.height * 0.6));
    expect("a file that is dragged to the other pane", &["drag", "drop"]);

    fresh();
    let head = Area::of(&button("Size"));
    drag((head.x + 1.0, head.y + 8.0), (head.x + 31.0, head.y + 8.0));
    expect("the edge of a column", &["head-width"]);
    fresh();
    let head = Area::of(&button("Size"));
    twice((head.x + 1.0, head.y + 8.0));
    expect("a double click on the edge of a column", &["head-fit"]);
    fresh();
    let head = middle(&button("Size"));
    drag(head, (head.0 + 150.0, head.1));
    expect("a column that is dragged", &["head-moved"]);

    a.sidebar.set(true);
    a.bottom.open(0);
    a.render_all();
    stage::settle();
    let _ = s.draw();
    let edges = || ElementHandle::find_by_element_type_name(&the_window().ui, "Divider").map(|e| middle(&e)).collect::<Vec<_>>();
    for n in 0..edges().len() {
        let d = edges()[n];
        drag(d, (d.0 + 10.0, d.1 + 10.0));
    }
    expect("the edges of the parts", &["sidebar-width", "split", "panel-height"]);
    for n in 0..edges().len() {
        twice(edges()[n]);
    }
    expect("a double click between the panes", &["split-reset"]);

    fresh();
    for _ in 0..2 {
        a.pane().open(a.tab().loc());
    }
    stage::settle();
    let _ = s.draw();
    let tab = |n: usize| Area::of(&with(AccessibleRole::Tab)[n]);
    let (first, last) = (tab(0), tab(2));
    drag((first.x + 40.0, first.y + 12.0), (last.x + last.w - 10.0, last.y + 12.0));
    expect("a tab that is dragged beside another one", &["tab-drag", "tab-drop", "tab-moved"]);

    // A field, and what the keys do there
    fresh();
    let search = Area::of(&with(AccessibleRole::TextInput)[0]);
    press(s, search, PointerEventButton::Left);
    type_one(s, "n".into());
    type_one(s, char::from(Key::Return).into());
    type_one(s, char::from(Key::Escape).into());
    expect("the search", &["narrow", "search"]);
    fresh();
    press(s, search, PointerEventButton::Left);
    type_one(s, char::from(Key::Escape).into());
    expect("Escape in the search", &["search-leave"]);

    fresh();
    let status = ElementHandle::find_by_element_id(&the_window().ui, "PaneView::status-line").next().expect("a status bar");
    press(s, at(middle(&status)), PointerEventButton::Right);
    expect("the right button on the status bar", &["status-menu"]);
    press(s, at((window.width / 2.0 + 200.0, window.height * 0.5)), PointerEventButton::Left);
    expect("a click beside a menu", &["menu-close"]);
    press(s, at(middle(&status)), PointerEventButton::Left);
    expect("a click on the status bar", &["touch"]);
    a.toast("A message");
    stage::settle();
    let _ = s.draw();
    let toast = common::below(&the_window().ui.root_element(), "Label").into_iter().find(|e| e.accessible_label().is_some_and(|l| l == "A message")).expect("the message");
    press(s, at(middle(&toast)), PointerEventButton::Left);
    expect("a click on a message", &["toast"]);

    // The title, where it is ours
    let title = (window.width / 2.0, 12.0);
    twice(title);
    expect("a double click on the title", &["window-zoom"]);
    the_window().ui.window().set_maximized(false);
    drag((title.0 + 60.0, title.1), (title.0 + 100.0, title.1 + 20.0));
    expect("the title that is dragged", &["window-drag"]);

    // Windows inside the window
    fresh();
    shellship_ui::inside::sheets::connection::open(None);
    stage::settle();
    let _ = s.draw();
    let rows = || layers(&the_window().ui)[0].query_descendants().match_accessible_role(AccessibleRole::ListItem).find_all();
    assert!(rows().len() > 1, "“{}” has no connections", self::title());
    twice(middle(&rows()[1]));
    expect("a double click on a connection", &["side", "side-open"]);
    fresh();
    act::run("sync");
    stage::settle();
    app().sheets.top().expect("the window").sheet.clone().button("go", (0.0, 0.0));
    let end = Instant::now() + Duration::from_secs(5);
    while rows().is_empty() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
        stage::settle();
        let _ = s.draw();
    }
    let l = Area::of(rows().iter().find(|e| e.accessible_enabled() != Some(false)).expect("a difference"));
    press(s, at((l.x + 12.0, l.y + l.h / 2.0)), PointerEventButton::Left);
    expect("the box of a line", &["line-check"]);
    twice((l.x + 80.0, l.y + l.h / 2.0));
    expect("a double click on a line", &["line", "line-open"]);
    // Somebody who goes into a field does not want to give a shortcut any more.
    fresh();
    shellship_ui::inside::sheets::settings::open("shortcuts");
    stage::settle();
    let _ = s.draw();
    press(s, Area::of(&button(&shellship_ui::menu::keys("Ctrl+R"))), PointerEventButton::Left);
    assert!(app().sheets.top().is_some_and(|o| o.recording.borrow().is_some()), "it waits for the keys");
    let search = Area::of(&layers(&the_window().ui)[0].query_descendants().match_accessible_role(AccessibleRole::TextInput).find_all()[0]);
    let _ = heard();
    press(s, search, PointerEventButton::Left);
    type_one(s, "a".into());
    expect("a letter in a field after the button of a shortcut", &["side-find"]);
    fresh();
    shellship_ui::inside::sheets::settings::open("toolbar");
    stage::settle();
    let _ = s.draw();
    let sheet = Area::of(&layers(&the_window().ui)[0]);
    s.window.dispatch_event(WindowEvent::PointerScrolled { position: LogicalPosition::new(sheet.x + sheet.w * 0.6, sheet.y + sheet.h * 0.6), delta_x: 0.0, delta_y: -2000.0 });
    let _ = s.draw();
    let item = |label: &str| Area::of(of("FormRow").iter().rfind(|e| e.accessible_label().is_some_and(|l| l == label)).unwrap_or_else(|| panic!("no row “{label}”")));
    let (from, to) = (item("Terminal"), item("VS Code"));
    drag((from.x + 40.0, from.y + from.h / 2.0), (to.x + 60.0, to.y + to.h - 6.0));
    expect("an item of the toolbar that is dragged", &["row-moved"]);
    before.restore(s);
}

fn do_all(s: &Stage, part: usize) {
    let before = Before::take();
    for a in ACTIONS.iter().filter(|a| actions::is_in(FrontEnd::Desktop, a.id)).skip(part).step_by(ACTION_PARTS) {
        before.restore(s);
        // Somewhere to go back and forward to, a tab more, and a view that is not the one to come.
        let t = app().tab();
        let here = t.loc();
        for to in [here.join("Reports"), here.clone(), here.join("Letters")] {
            t.browser.navigate(to);
            stage::settle();
        }
        t.browser.back();
        stage::settle();
        app().pane().open(here);
        app().pane().select(0);
        if let (Some((group, _)), (_, Some(true))) = (a.id.split_once("::"), act::state(a.id)) {
            act::run(ACTIONS.iter().find(|o| o.id != a.id && o.id.starts_with(group)).unwrap().id);
        }
        stage::settle();
        app().tab().set_chosen(["notes.md".to_string()]);
        stage::settle();
        let (_, _, old) = s.draw();
        let _ = heard();
        println!("PRESS action {}", a.id);
        act::run(a.id);
        stage::settle();
        let mut new = s.draw().2;
        // Work on files is done elsewhere, and the system says later that the folder has changed.
        let end = Instant::now() + Duration::from_secs(3);
        while new == old && !UNSEEN.iter().any(|(id, _)| *id == a.id) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(5));
            stage::settle();
            new = s.draw().2;
        }
        if heard().iter().any(|h| h.starts_with("unknown")) {
            println!("FAULT the action “{}” is not done", a.id);
        }
        if (old == new) != UNSEEN.iter().any(|(id, _)| *id == a.id) {
            println!("FAULT the action “{}” {} the window", a.id, if old == new { "does not change" } else { "changes" });
        }
        for (w, h) in [(1280.0, 800.0), (720.0, 440.0)] {
            s.size(w, h, 1.0);
            let _ = s.draw();
            for l in layers(&the_window().ui) {
                for f in faults(&l, Area { x: 0.0, y: 0.0, w, h }).into_iter().chain(uneven(&l)) {
                    println!("FAULT the action “{}” at {w}x{h}: {f}", a.id);
                }
            }
        }
        s.size(1280.0, 800.0, 1.0);
    }
}

/// The keys as the system sends them.
fn type_keys(s: &Stage, keys: &str) {
    const NAMES: &[(&str, Key)] = &[
        ("Left", Key::LeftArrow), ("Right", Key::RightArrow), ("Up", Key::UpArrow), ("Down", Key::DownArrow), ("Home", Key::Home), ("End", Key::End), ("Return", Key::Return), ("Space", Key::Space),
        ("Del", Key::Delete), ("Backspace", Key::Backspace), ("Tab", Key::Tab), ("Escape", Key::Escape), ("Insert", Key::Insert), ("PgUp", Key::PageUp), ("PgDown", Key::PageDown),
    ];
    let mut parts: Vec<&str> = keys.split('+').collect();
    if keys.ends_with("++") {
        parts.truncate(parts.len() - 2);
        parts.push("+");
    }
    let last = parts.pop().unwrap();
    let held: Vec<Key> = parts.iter().map(|p| match *p { "Ctrl" => Key::Control, "Alt" => Key::Alt, "Shift" => Key::Shift, p => panic!("{p}") }).collect();
    let text = |k: Key| slint::SharedString::from(char::from(k));
    let sign = if let Some((_, k)) = NAMES.iter().find(|(n, _)| *n == last) {
        text(*k)
    } else if let Some(n) = last.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()) {
        slint::SharedString::from(char::from_u32(u32::from(char::from(Key::F1)) + n - 1).unwrap())
    } else if held.contains(&Key::Shift) { last.to_uppercase().into() } else { last.to_lowercase().into() };
    for k in &held {
        s.window.dispatch_event(WindowEvent::KeyPressed { text: text(*k) });
    }
    type_one(s, sign);
    for k in held.iter().rev() {
        s.window.dispatch_event(WindowEvent::KeyReleased { text: text(*k) });
    }
}

fn type_all(s: &Stage) {
    let before = Before::take();
    for a in ACTIONS.iter().filter(|a| actions::is_in(FrontEnd::Desktop, a.id)) {
        for keys in a.keys.split_whitespace().chain(actions::fixed(a.id)) {
            before.restore(s);
            app().focus();
            app().tab().set_chosen(["notes.md".to_string()]);
            stage::settle();
            let _ = s.draw();
            let _ = heard();
            println!("PRESS keys {keys}");
            type_keys(s, keys);
            if !heard().contains(&format!("run {}", a.id)) {
                println!("FAULT {keys} does not do “{}”", a.id);
            }
        }
    }
}

/// One of the processes.
#[test]
#[ignore = "started by everything_is_used"]
fn a_part() {
    let Ok(part) = std::env::var("PART") else { return };
    let begin = Instant::now();
    // Other programs are not started, except those that the tests need.
    let bin = std::env::temp_dir().join(format!("shellship-bin-{}", std::process::id()));
    std::fs::create_dir_all(&bin).unwrap();
    #[cfg(unix)]
    for program in ["ssh-keygen", "sh", "wc", "hostname"] {
        if let Some(found) = std::env::split_paths(&std::env::var_os("PATH").unwrap()).map(|p| p.join(program)).find(|p| p.exists()) {
            let _ = std::os::unix::fs::symlink(found, bin.join(program));
        }
    }
    #[cfg(unix)]
    // SAFETY: no other thread runs yet that reads it.
    unsafe {
        std::env::set_var("PATH", &bin);
    }
    let s = stage::open(1280.0, 800.0, 1.0);
    the_window().ui.global::<Dbg>().set_on(true);
    match part.as_str() {
        "keys" => type_all(&s),
        "gestures" => gestures(&s),
        n => match n.split_once('/') {
            Some(("actions", n)) => do_all(&s, n.parse().unwrap()),
            Some((n, of)) => {
                let (n, share) = (n.parse::<usize>().unwrap(), stage::scenes().len().div_ceil(of.parse().unwrap()));
                press_all(&s, |i, _| (n * share..(n + 1) * share).contains(&i));
            }
            // One scene, to look into something: PART=menu-0
            None => press_all(&s, |_, name| name == n),
        },
    }
    let _ = std::fs::remove_dir_all(&bin);
    println!("TIME {part}: {:.1} s", begin.elapsed().as_secs_f32());
    println!("DONE");
}

#[test]
fn everything_is_used() {
    let of = std::thread::available_parallelism().map_or(4, usize::from).clamp(2, 24);
    let parts: Vec<String> = (0..of).map(|n| format!("{n}/{of}")).chain((0..ACTION_PARTS).map(|n| format!("actions/{n}"))).chain(["keys".into(), "gestures".into()]).collect();
    let taken = std::env::temp_dir().join(format!("shellship-taken-{}", std::process::id()));
    std::fs::create_dir_all(&taken).unwrap();
    let (mut found, mut used, mut pressed) = (BTreeSet::new(), BTreeSet::new(), 0);
    for (part, out) in common::run_parts("a_part", &parts, &[("TAKEN", &taken)]) {
        let text = String::from_utf8_lossy(&out.stdout);
        for l in text.lines() {
            // The first line of the program that runs the tests is not ended.
            if let Some(f) = l.split_once("FAULT ") { found.insert(f.1.to_string()); }
            if let Some(h) = l.strip_prefix("HEARD ") { used.insert(h.to_string()); }
            if l.contains("PRESS ") { pressed += 1; }
            if l.starts_with("TIME ") { println!("{l}"); }
        }
        if !text.lines().any(|l| l.ends_with("DONE")) {
            let last = text.lines().filter(|l| l.contains("PRESS ")).next_back().unwrap_or("the start");
            let why = String::from_utf8_lossy(&out.stderr).lines().filter(|l| !l.is_empty()).take(6).collect::<Vec<_>>().join(" | ");
            found.insert(format!("part {part} ended ({}) after {last}: {why}", out.status));
        }
    }
    let _ = std::fs::remove_dir_all(&taken);
    // Every callback of the interface was used by somebody.
    let ui = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/act.slint")).unwrap();
    for name in ui.lines().filter_map(|l| l.trim().strip_prefix("callback ")).map(|l| l.split(['(', ';']).next().unwrap().trim()) {
        if !used.contains(name) {
            found.insert(format!("nothing has used the callback “{name}”"));
        }
    }
    println!("{pressed} elements, actions and shortcuts in {} processes", parts.len());
    if let Some(f) = std::env::var_os("EVERYTHING_FAULTS") {
        std::fs::write(f, found.iter().cloned().collect::<Vec<_>>().join("\n")).unwrap();
    }
    assert!(pressed > 500, "only {pressed}");
    assert!(found.is_empty(), "{} faults:\n{}", found.len(), found.into_iter().collect::<Vec<_>>().join("\n"));
}
