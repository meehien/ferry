//! ShellShip with real mouse events on a Mac: `on-the-mac FOLDER [x,y | double:x,y | right:x,y | control:x,y | type:TEXT | key:NAME | size:W,H | select:NAME,NAME | Menu>Entry ...]` presses at each
//! place of the window (from its top left corner), selects files or uses an entry of the menu bar, says what
//! arrived, and puts pictures of the window in the folder. SHELLSHIP_OPEN is the folder that it shows.
//! It needs no permission, because it only touches and photographs its own window.
#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    mac::main();
}

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::c_void;
    use std::time::Duration;

    use shellship_desktop::screen::window as shown;
    use shellship_ui::inside::app::app;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{MainThreadMarker, class, msg_send};
    use objc2_app_kit::{NSApplication, NSEvent, NSEventModifierFlags, NSEventType, NSWindow};
    use objc2_foundation::{NSData, NSPoint, NSProcessInfo, NSRect, NSString};
    use slint::ComponentHandle;
    use slint::platform::{Key, WindowEvent};
    use slint::winit_030::{EventResult, WinitWindowAccessor};

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGWindowListCreateImage(bounds: NSRect, list: u32, window: u32, image: u32) -> *mut c_void;
        static CGRectNull: NSRect;
    }

    fn window() -> Retained<NSWindow> {
        let mtm = MainThreadMarker::new().unwrap();
        let all = NSApplication::sharedApplication(mtm).windows();
        // A window beside the main one is in front of it.
        let front = NSApplication::sharedApplication(mtm).keyWindow();
        front.or_else(|| all.iter().find(|w| w.isVisible() && w.frame().size.height > 300.0)).expect("the window")
    }

    fn picture(file: &str) {
        let w = window();
        // The window alone, in all its pixels, without its shadow.
        let image = unsafe { CGWindowListCreateImage(CGRectNull, 1 << 3, w.windowNumber() as u32, 1 | 1 << 3) };
        if image.is_null() {
            return println!("no picture");
        }
        unsafe {
            let rep: *mut AnyObject = msg_send![class!(NSBitmapImageRep), alloc];
            let rep: *mut AnyObject = msg_send![rep, initWithCGImage: image.cast::<AnyObject>()];
            let none: *mut AnyObject = msg_send![class!(NSDictionary), dictionary];
            let png: Retained<NSData> = msg_send![rep, representationUsingType: 4usize, properties: none];
            let _: bool = msg_send![&png, writeToFile: &*NSString::from_str(file), atomically: false];
        }
        println!("{file}");
    }

    fn mouse(kind: NSEventType, x: f64, y: f64) {
        mouse_with(kind, NSEventModifierFlags::empty(), x, y);
    }

    fn mouse_with(kind: NSEventType, keys: NSEventModifierFlags, x: f64, y: f64) {
        let mtm = MainThreadMarker::new().unwrap();
        let w = window();
        let at = NSPoint::new(x, w.frame().size.height - y);
        let e = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            kind, at, keys, 0.0, w.windowNumber(), None, 0, 1, 1.0,
        );
        NSApplication::sharedApplication(mtm).postEvent_atStart(&e.expect("an event"), false);
    }

    /// Clicks at a place of the screen, where it stays while the window changes.
    fn click_on_screen(kind: NSEventType, at: NSPoint, count: isize) {
        let mtm = MainThreadMarker::new().unwrap();
        let w = window();
        let e = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            kind, w.convertPointFromScreen(at), NSEventModifierFlags::empty(), NSProcessInfo::processInfo().systemUptime(), w.windowNumber(), None, 0, count, 1.0,
        );
        println!("  {kind:?} {count} at {:?}", w.convertPointFromScreen(at));
        NSApplication::sharedApplication(mtm).postEvent_atStart(&e.expect("an event"), false);
    }

    fn frame(when: &str) {
        let w = window();
        println!("  {when}: frame {:?} zoomed {} known as large {}", w.frame(), w.isZoomed(), shown().ui.window().is_maximized());
    }

    fn key(text: slint::SharedString) {
        shown().ui.window().dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        shown().ui.window().dispatch_event(WindowEvent::KeyReleased { text });
    }

    fn state(what: &str) {
        let a = app();
        let style = shellship_model::settings::peek(|s| s.toolbar.style.id());
        println!("{what}: sheets {}, menu {}, sidebar {}, files {}, toolbar {style}", a.sheets.top().is_some(), shown().menus.is_open(), a.sidebar.get(), a.tab().chosen().len());
    }

    /// An entry of the menu bar, as the system uses it when it is chosen.
    fn choose(path: &str) {
        let mtm = MainThreadMarker::new().unwrap();
        let (menu, entry) = path.split_once('>').unwrap();
        let find = |m: &objc2_app_kit::NSMenu, title: &str| m.itemArray().iter().position(|i| i.title().to_string() == title);
        let bar = NSApplication::sharedApplication(mtm).mainMenu().expect("a menu bar");
        let Some(n) = find(&bar, menu) else { return println!("no menu {menu}") };
        let menu = bar.itemAtIndex(n as isize).unwrap().submenu().unwrap();
        // As the system asks for its entries when it opens.
        if let Some(d) = menu.delegate() {
            let _: () = unsafe { msg_send![&*d, menuNeedsUpdate: &*menu] };
        }
        if entry == "?" {
            return println!("{:?}", menu.itemArray().iter().map(|i| (i.title().to_string(), i.keyEquivalent().to_string(), i.isEnabled())).collect::<Vec<_>>());
        }
        let Some(n) = find(&menu, entry) else {
            return println!("no entry {entry}: {:?}", menu.itemArray().iter().map(|i| i.title().to_string()).collect::<Vec<_>>());
        };
        println!("{path}: enabled {}", menu.itemAtIndex(n as isize).unwrap().isEnabled());
        menu.performActionForItemAtIndex(n as isize);
    }

    fn select(names: &str) {
        app().tab().set_chosen(names.split(',').map(String::from));
    }

    pub fn main() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let folder = std::path::absolute(&args[0]).unwrap();
        let steps = args[1..].to_vec();
        std::thread::spawn(move || {
            let step = |ms: u64, f: Box<dyn FnOnce() + Send>| {
                std::thread::sleep(Duration::from_millis(ms));
                slint::invoke_from_event_loop(f).unwrap();
            };
            step(3000, Box::new(|| {
                shown().ui.window().on_winit_window_event(|_, e| {
                    if !matches!(e, slint::winit_030::winit::event::WindowEvent::RedrawRequested) {
                        println!("  winit {e:?}");
                    }
                    EventResult::Propagate
                });
                let w = window();
                println!("frame {:?} content {:?} key {} scale {}", w.frame(), w.contentView().unwrap().frame(), w.isKeyWindow(), w.backingScaleFactor());
                state("start");
            }));
            let to = folder.join("start.png").display().to_string();
            step(100, Box::new(move || picture(&to)));
            for (n, what) in steps.into_iter().enumerate() {
                if let Some((x, y)) = what.split_once(',').and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?))) {
                    step(100, Box::new(move || mouse(NSEventType::MouseMoved, x, y)));
                    step(50, Box::new(move || mouse(NSEventType::LeftMouseDown, x, y)));
                    step(50, Box::new(move || mouse(NSEventType::LeftMouseUp, x, y)));
                } else if let Some((x, y)) = what.strip_prefix("double:").and_then(|at| at.split_once(',')).and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?))) {
                    let at = std::sync::Arc::new(std::sync::Mutex::new(NSPoint::ZERO));
                    let place = at.clone();
                    step(100, Box::new(move || {
                        frame("before");
                        let w = window();
                        *place.lock().unwrap() = w.convertPointToScreen(NSPoint::new(x, w.frame().size.height - y));
                        mouse(NSEventType::MouseMoved, x, y);
                    }));
                    for (kind, count) in [(NSEventType::LeftMouseDown, 1), (NSEventType::LeftMouseUp, 1), (NSEventType::LeftMouseDown, 2), (NSEventType::LeftMouseUp, 2)] {
                        let at = at.clone();
                        step(60, Box::new(move || click_on_screen(kind, *at.lock().unwrap(), count)));
                    }
                    step(800, Box::new(|| frame("after")));
                    // The hand does not stay still.
                    for n in 1..=5 {
                        let at = at.clone();
                        step(60, Box::new(move || {
                            let at = *at.lock().unwrap();
                            click_on_screen(NSEventType::MouseMoved, NSPoint::new(at.x + 2.0 * n as f64, at.y - n as f64), 0);
                        }));
                    }
                    step(1200, Box::new(|| frame("after the pointer has moved")));
                } else if let Some((x, y)) = what.strip_prefix("right:").and_then(|at| at.split_once(',')).and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?))) {
                    step(100, Box::new(move || mouse(NSEventType::MouseMoved, x, y)));
                    step(50, Box::new(move || mouse(NSEventType::RightMouseDown, x, y)));
                    step(50, Box::new(move || mouse(NSEventType::RightMouseUp, x, y)));
                } else if let Some((x, y)) = what.strip_prefix("control:").and_then(|at| at.split_once(',')).and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?))) {
                    step(100, Box::new(move || mouse(NSEventType::MouseMoved, x, y)));
                    step(50, Box::new(move || mouse_with(NSEventType::LeftMouseDown, NSEventModifierFlags::Control, x, y)));
                    step(50, Box::new(move || mouse_with(NSEventType::LeftMouseUp, NSEventModifierFlags::Control, x, y)));
                } else if let Some(text) = what.strip_prefix("type:").map(String::from) {
                    step(100, Box::new(move || text.chars().for_each(|c| key(c.into()))));
                } else if let Some(name) = what.strip_prefix("key:") {
                    let k = if name == "Return" { Key::Return } else { Key::Escape };
                    step(100, Box::new(move || key(k.into())));
                } else if let Some((w, h)) = what.strip_prefix("size:").and_then(|s| s.split_once(',')).and_then(|(w, h)| Some((w.parse::<f32>().ok()?, h.parse::<f32>().ok()?))) {
                    step(100, Box::new(move || shown().ui.window().set_size(slint::LogicalSize::new(w, h))));
                } else if let Some(names) = what.strip_prefix("select:").map(String::from) {
                    step(100, Box::new(move || {
                        while let Some(o) = app().sheets.top() {
                            app().sheets.close(&o);
                        }
                        app().end_toast(None);
                        select(&names);
                    }));
                } else {
                    let what = what.clone();
                    step(100, Box::new(move || choose(&what)));
                }
                step(if what.contains('>') { 1500 } else { 400 }, Box::new(move || {
                    state(&format!("after {what}"));
                    let a = app();
                    if let Some(o) = a.sheets.top() {
                        println!("  window: {}", o.sheet.view().title);
                    }
                    println!("  message: {:?}", shown().ui.get_toast());
                }));
                let to = folder.join(format!("step-{:02}.png", n + 1)).display().to_string();
                step(50, Box::new(move || picture(&to)));
            }
            step(100, Box::new(|| std::process::exit(0)));
        });
        shellship_desktop::start::program(std::env::var_os("SHELLSHIP_OPEN")).unwrap();
    }
}
