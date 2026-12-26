//! What macOS draws around the window: the menu bar at the top of the screen, filled from the same lists as the menus
//! in the window, and the title bar, whose buttons are in our toolbar.

use std::cell::Cell;
use std::ptr::NonNull;
use std::rc::Rc;

use block2::RcBlock;

use shellship_ui::draw::Colour;
use shellship_ui::menu::{self, GroupStyle, Item, Source, What};
use shellship_ui::{user, words};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::encode::{Encode, Encoding};
use objc2::{AnyThread, ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSBezierPath, NSColor, NSControlStateValueOff, NSControlStateValueOn, NSEvent, NSEventMask, NSEventModifierFlags, NSEventType, NSImage, NSMenu, NSMenuDelegate, NSMenuItem, NSTitlebarSeparatorStyle, NSToolbar, NSView, NSWindow, NSWindowStyleMask,
    NSWindowTitleVisibility, NSWindowToolbarStyle,
};
use objc2_foundation::{NSAppleEventManager, NSPoint, NSRect, NSSize, NSString, NSUserDefaults, ns_string};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::winit_030::winit::window::{Theme, Window};
use slint::{ComponentHandle, LogicalPosition};

use crate::screen::window as screen;
use crate::top::Bar;

// ---- the menu bar ------------------------------------------------------------------------------

struct Work {
    run: Rc<dyn Fn()>,
    /// Not while a window is open inside the window.
    alone: bool,
}

define_class!(
    /// What an entry of a menu does.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ShellShipEntry"]
    #[ivars = Work]
    struct Doer;

    impl Doer {
        #[unsafe(method(press:))]
        fn press(&self, _from: Option<&AnyObject>) {
            self.later();
        }

        /// macOS quits a program from the Dock and at the end of a session.
        #[unsafe(method(quit:answer:))]
        fn quit(&self, _event: Option<&AnyObject>, _answer: Option<&AnyObject>) {
            self.later();
        }

        #[unsafe(method(validateMenuItem:))]
        fn validate(&self, _item: &NSMenuItem) -> bool {
            !self.ivars().alone || menu::is_free()
        }
    }

    unsafe impl NSObjectProtocol for Doer {}
);

impl Doer {
    /// The menu has to be closed first.
    fn later(&self) {
        let run = self.ivars().run.clone();
        let _ = slint::spawn_local(async move { run() });
    }
}

/// `SEL *`
#[repr(transparent)]
struct SelPlace(*mut std::ffi::c_void);
// SAFETY: it is a pointer, and what it points to is a selector.
unsafe impl Encode for SelPlace {
    const ENCODING: Encoding = Encoding::Pointer(&Encoding::Sel);
}

define_class!(
    /// Fills a menu when it opens.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ShellShipMenu"]
    #[ivars = Source]
    struct Filler;

    unsafe impl NSObjectProtocol for Filler {}

    unsafe impl NSMenuDelegate for Filler {
        #[unsafe(method(menuNeedsUpdate:))]
        fn needs_update(&self, menu: &NSMenu) {
            menu.removeAllItems();
            for i in (self.ivars())() {
                menu.addItem(&entry(&i, self.mtm()));
                // With the Option key the entry of a connection pins it.
                if let Some(p) = &i.pin {
                    let e = own(&format!("{} “{}”", if p.0 { "Unpin" } else { "Pin" }, i.label), "", p.1.clone(), true, self.mtm());
                    e.setKeyEquivalentModifierMask(NSEventModifierFlags::Option);
                    e.setAlternate(true);
                    menu.addItem(&e);
                }
            }
        }

        /// The window does what the keys say: they are the user's own, and a text field needs some of them.
        #[unsafe(method(menuHasKeyEquivalent:forEvent:target:action:))]
        fn has_key(&self, _menu: &NSMenu, _event: &NSEvent, _target: *mut *mut AnyObject, _action: SelPlace) -> bool {
            false
        }
    }
);

fn doer(run: Rc<dyn Fn()>, alone: bool, mtm: MainThreadMarker) -> Retained<Doer> {
    let d = Doer::alloc(mtm).set_ivars(Work { run, alone });
    unsafe { msg_send![super(d), init] }
}

fn plain(label: &str, action: Option<Sel>, keys: &str, mtm: MainThreadMarker) -> Retained<NSMenuItem> {
    let (mods, key) = equivalent(keys);
    let i = unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &NSString::from_str(label), action, &NSString::from_str(&key)) };
    i.setKeyEquivalentModifierMask(mods);
    i
}

/// The entry has its object, which keeps what it does.
fn own(label: &str, keys: &str, run: Rc<dyn Fn()>, alone: bool, mtm: MainThreadMarker) -> Retained<NSMenuItem> {
    let i = plain(label, Some(sel!(press:)), keys, mtm);
    let d = doer(run, alone, mtm);
    unsafe {
        i.setTarget(Some(&d));
        i.setRepresentedObject(Some(&d));
    }
    i
}

fn folder(label: &str, fill: Source, mtm: MainThreadMarker) -> Retained<NSMenuItem> {
    let i = plain(label, None, "", mtm);
    let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(label));
    let f = Filler::alloc(mtm).set_ivars(fill);
    let f: Retained<Filler> = unsafe { msg_send![super(f), init] };
    menu.setDelegate(Some(ProtocolObject::from_ref(&*f)));
    unsafe { i.setRepresentedObject(Some(&f)) };
    i.setSubmenu(Some(&menu));
    i
}

fn entry(i: &Item, mtm: MainThreadMarker) -> Retained<NSMenuItem> {
    let e = match &i.what {
        What::Line | What::Gap => return NSMenuItem::separatorItem(mtm),
        What::Heading => return heading(&i.label, mtm),
        What::Sub(f) => folder(&i.label, f.clone(), mtm),
        What::Do(f) if i.enabled => own(&i.label, &i.keys, f.clone(), true, mtm),
        // Without an action it is grey.
        What::Do(_) => plain(&i.label, None, &i.keys, mtm),
    };
    e.setState(if i.on == Some(true) { NSControlStateValueOn } else { NSControlStateValueOff });
    if i.group.is_some_and(|g| g.style == GroupStyle::Tree) {
        e.setIndentationLevel(1);
    }
    if let Some(c) = i.dot {
        e.setImage(Some(&dot(c, mtm)));
    }
    e
}

/// As the system draws it, since macOS 14.
fn heading(label: &str, mtm: MainThreadMarker) -> Retained<NSMenuItem> {
    if NSMenuItem::class().metaclass().responds_to(sel!(sectionHeaderWithTitle:)) {
        return NSMenuItem::sectionHeaderWithTitle(&NSString::from_str(label), mtm);
    }
    plain(label, None, "", mtm)
}

/// The colour of a tag.
#[allow(deprecated)]
fn dot(c: Colour, _mtm: MainThreadMarker) -> Retained<NSImage> {
    let part = |v: u8| f64::from(v) / 255.0;
    let image = NSImage::initWithSize(NSImage::alloc(), NSSize::new(12.0, 12.0));
    image.lockFocus();
    NSColor::colorWithSRGBRed_green_blue_alpha(part(c.r), part(c.g), part(c.b), 1.0).setFill();
    NSBezierPath::bezierPathWithOvalInRect(NSRect::new(NSPoint::new(1.0, 1.0), NSSize::new(10.0, 10.0))).fill();
    image.unlockFocus();
    image
}

/// "⌘⇧N" (`menu::keys`) as macOS takes it.
fn equivalent(keys: &str) -> (NSEventModifierFlags, String) {
    let mut mods = NSEventModifierFlags::empty();
    let mut rest = keys;
    // The last sign is the key itself.
    while let Some(c) = rest.chars().next().filter(|c| rest.len() > c.len_utf8()) {
        mods |= match c {
            '⌘' => NSEventModifierFlags::Command,
            '⌥' => NSEventModifierFlags::Option,
            '⇧' => NSEventModifierFlags::Shift,
            '⌃' => NSEventModifierFlags::Control,
            _ => break,
        };
        rest = &rest[c.len_utf8()..];
    }
    let key = match rest {
        "Return" => "\r".into(),
        "Space" => " ".into(),
        "Tab" => "\t".into(),
        "Escape" => "\u{1b}".into(),
        "Backspace" => "\u{8}".into(),
        "Up" => "\u{f700}".into(),
        "Down" => "\u{f701}".into(),
        "Left" => "\u{f702}".into(),
        "Right" => "\u{f703}".into(),
        "Insert" => "\u{f727}".into(),
        "Del" => "\u{f728}".into(),
        "Home" => "\u{f729}".into(),
        "End" => "\u{f72b}".into(),
        "PgUp" => "\u{f72c}".into(),
        "PgDown" => "\u{f72d}".into(),
        k => match k.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()) {
            Some(n) => char::from_u32(0xf703 + n).map(String::from).unwrap_or_default(),
            None if k.chars().count() == 1 => k.to_lowercase(),
            None => String::new(),
        },
    };
    (mods, key)
}

/// What macOS has in the menu of the program is not in the others.
const ELSEWHERE: &[&str] = &["quit", "preferences", "about"];

/// The menus at the top of the screen. Again when the keys have changed.
pub fn menus() {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let program = NSApplication::sharedApplication(mtm);
    let bar = NSMenu::new(mtm);
    let menu = |title: &str, items: Vec<Retained<NSMenuItem>>| {
        let m = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(title));
        items.iter().for_each(|i| m.addItem(i));
        let i = plain(title, None, "", mtm);
        i.setSubmenu(Some(&m));
        bar.addItem(&i);
        m
    };
    let act = |label: &str, id: &'static str, alone: bool| {
        own(label, &menu::keys_of(id), Rc::new(move || user::run(id)), alone, mtm)
    };
    let line = || NSMenuItem::separatorItem(mtm);
    let system = |label: &str, action: Sel, keys: &str| plain(label, Some(action), keys, mtm);
    menu("ShellShip", vec![
        act(words::ABOUT, "about", true),
        line(),
        act(words::SETTINGS, "preferences", true),
        line(),
        system(words::HIDE, sel!(hide:), "⌘H"),
        system(words::HIDE_OTHERS, sel!(hideOtherApplications:), "⌘⌥H"),
        system(words::SHOW_ALL, sel!(unhideAllApplications:), ""),
        line(),
        act(words::QUIT, "quit", false),
    ]);
    for (title, inside) in menu::bar_without(ELSEWHERE) {
        if title == "Help" {
            let windows = menu(words::WINDOW, vec![system(words::MINIMIZE, sel!(performMiniaturize:), "⌘M"), system(words::ZOOM, sel!(performZoom:), ""), system(words::FULL_SCREEN, sel!(toggleFullScreen:), "⌃⌘F")]);
            program.setWindowsMenu(Some(&windows));
        }
        // Its entries are read when it opens.
        bar.addItem(&folder(title, inside, mtm));
    }
    program.setMainMenu(Some(&bar));
    follow_quit(mtm);
}

/// Quit from the Dock asks about transfers and keeps the tabs, like the entry of the menu.
fn follow_quit(mtm: MainThreadMarker) {
    thread_local! { static DOER: std::cell::OnceCell<Retained<Doer>> = const { std::cell::OnceCell::new() }; }
    DOER.with(|d| {
        d.get_or_init(|| {
            let d = doer(Rc::new(|| user::run("quit")), false, mtm);
            let code = |c: &[u8; 4]| u32::from_be_bytes(*c);
            let events = NSAppleEventManager::sharedAppleEventManager();
            let _: () = unsafe { msg_send![&*events, setEventHandler: &*d, andSelector: sel!(quit:answer:), forEventClass: code(b"aevt"), andEventID: code(b"quit")] };
            d
        });
    });
}

// ---- the title bar -----------------------------------------------------------------------------

fn native(window: &Window) -> Option<Retained<NSWindow>> {
    let RawWindowHandle::AppKit(h) = window.window_handle().ok()?.as_raw() else { return None };
    // SAFETY: the view lives as long as the window, and this is its thread.
    unsafe { h.ns_view.cast::<NSView>().as_ref() }.window()
}

/// An empty toolbar of macOS makes room for ours: the buttons of the window are then in its middle.
const TOOLBAR: f32 = 50.0;

pub fn dress(window: &Window, bar: Bar) {
    let (Some(w), Some(mtm)) = (native(window), MainThreadMarker::new()) else { return };
    clicks(&w);
    let ours = matches!(bar, Bar::Ours(_));
    let mask = w.styleMask();
    let full = NSWindowStyleMask::FullSizeContentView;
    if mask.contains(full) != ours {
        w.setStyleMask(if ours { mask | full } else { mask & !full });
    }
    w.setTitlebarAppearsTransparent(ours);
    w.setTitleVisibility(if ours { NSWindowTitleVisibility::Hidden } else { NSWindowTitleVisibility::Visible });
    w.setTitlebarSeparatorStyle(if ours { NSTitlebarSeparatorStyle::None } else { NSTitlebarSeparatorStyle::Automatic });
    // On the whole screen macOS would draw it over ours.
    let high = matches!(bar, Bar::Ours(h) if h > TOOLBAR);
    if high != w.toolbar().is_some() {
        w.setToolbar(high.then(|| NSToolbar::new(mtm)).as_deref());
        w.setToolbarStyle(NSWindowToolbarStyle::Unified);
    }
}

/// The toolbar of macOS has a menu of its own about icons and text, which changes nothing in ours. The right button is
/// therefore for the window there as well, and so is a click with Control everywhere. A double click is only ours too:
/// macOS would zoom the window on a button as well, and keep the end of the click for itself.
fn clicks(window: &NSWindow) {
    thread_local! {
        static WINDOW: Cell<isize> = const { Cell::new(0) };
        /// The button is down, and its release goes the same way.
        static DOWN: Cell<bool> = const { Cell::new(false) };
    }
    if WINDOW.replace(window.windowNumber()) != 0 {
        return;
    }
    let handler = RcBlock::new(|event: NonNull<NSEvent>| -> *mut NSEvent {
        // SAFETY: macOS gives a valid event, on the thread of the interface.
        let e = unsafe { event.as_ref() };
        let window = MainThreadMarker::new().filter(|_| e.windowNumber() == WINDOW.get()).and_then(|mtm| e.window(mtm));
        let Some(w) = window else { return event.as_ptr() };
        let at = e.locationInWindow();
        let title = w.styleMask().contains(NSWindowStyleMask::FullSizeContentView) && at.y >= w.contentLayoutRect().size.height;
        let pass = || if title && matches!(e.r#type(), NSEventType::LeftMouseDown | NSEventType::LeftMouseUp) && e.clickCount() > 1 { single(e) } else { event.as_ptr() };
        let pressed = match e.r#type() {
            NSEventType::RightMouseDown => w.toolbar().is_some() && at.y >= w.contentLayoutRect().size.height,
            NSEventType::LeftMouseDown => e.modifierFlags().contains(NSEventModifierFlags::Control),
            _ if DOWN.take() => false,
            _ => return pass(),
        };
        let down = matches!(e.r#type(), NSEventType::RightMouseDown | NSEventType::LeftMouseDown);
        if down && !pressed {
            return pass();
        }
        DOWN.set(pressed);
        let height = w.contentView().map_or(0.0, |v| v.frame().size.height);
        let (position, button) = (LogicalPosition::new(at.x as f32, (height - at.y) as f32), PointerEventButton::Right);
        // After this event of macOS, as the other events of the window.
        _ = slint::invoke_from_event_loop(move || {
            let e = if pressed { WindowEvent::PointerPressed { position, button } } else { WindowEvent::PointerReleased { position, button } };
            screen().ui.window().dispatch_event(e);
        });
        std::ptr::null_mut()
    });
    let kinds = NSEventMask::RightMouseDown | NSEventMask::RightMouseUp | NSEventMask::LeftMouseDown | NSEventMask::LeftMouseUp;
    // SAFETY: the handler returns the event that it got, or none.
    let monitor = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(kinds, &handler) };
    // For as long as the program runs.
    std::mem::forget(monitor);
}

/// The same event as if it were the first click.
fn single(e: &NSEvent) -> *mut NSEvent {
    let new = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        e.r#type(), e.locationInWindow(), e.modifierFlags(), e.timestamp(), e.windowNumber(), None, e.eventNumber(), 1, e.pressure(),
    );
    new.map_or_else(|| std::ptr::from_ref(e).cast_mut(), Retained::autorelease_ptr)
}

/// The title bar of a window beside the main one is that of macOS in the colours of the theme.
pub fn dress_beside(window: &Window, dark: bool, bar: Colour, _text: Colour) {
    window.set_theme(Some(if dark { Theme::Dark } else { Theme::Light }));
    let Some(w) = native(window) else { return };
    let c = |v: u8| f64::from(v) / 255.0;
    w.setTitlebarAppearsTransparent(true);
    w.setBackgroundColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(c(bar.r), c(bar.g), c(bar.b), 1.0)));
}

/// A double click on a title bar does what the user chose for all programs.
pub fn zoomed(window: &Window) -> bool {
    let Some(w) = native(window) else { return false };
    let wish = NSUserDefaults::standardUserDefaults().stringForKey(ns_string!("AppleActionOnDoubleClick")).map(|s| s.to_string());
    match wish.as_deref() {
        Some("None") => {}
        Some(words::MINIMIZE) => w.performMiniaturize(None),
        _ => w.performZoom(None),
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_of_menus() {
        let of = |k: &str| equivalent(&menu::keys(k));
        assert_eq!(of("Ctrl+Shift+N"), (NSEventModifierFlags::Command | NSEventModifierFlags::Shift, "n".into()));
        assert_eq!(of("F5"), (NSEventModifierFlags::empty(), "\u{f708}".into()));
        assert_eq!(of("Alt+F12"), (NSEventModifierFlags::Option, "\u{f70f}".into()));
        assert_eq!(of("Del").1, "\u{f728}");
        assert_eq!(of("Ctrl+>").1, ">");
        assert_eq!(of("").1, "");
        for k in shellship_model::actions::ACTIONS.iter().flat_map(|a| a.keys.split_whitespace()) {
            assert!(!of(k).1.is_empty(), "{k}");
        }
    }
}
