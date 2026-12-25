//! How long ShellShip needs from a movement of the pointer until the window is drawn:
//! `speed RENDERER RESULTS [WIDTH HEIGHT]` opens the window (without taking the keyboard), moves over the entries of the
//! main menu, scrolls a list, opens and closes a menu, changes the size of the window, and writes the times to a file.
//! RENDERER is "software" or "femtovg". With SPEED_UNSEEN the window is on a desktop of Windows that nobody sees.
use std::cell::{Cell, RefCell};
use std::fmt::Write;
use std::rc::Rc;
use std::time::{Duration, Instant};

use shellship_desktop::screen::window;
use shellship_ui::inside::app::app;
use slint::platform::WindowEvent as Event;
use slint::winit_030::winit::event::WindowEvent;
use slint::winit_030::{EventResult, WinitWindowAccessor};
use slint::{ComponentHandle, LogicalPosition};

/// The time between two movements, longer than a picture takes, and how many there are.
const EVERY: Duration = Duration::from_millis(90);
const STEPS: usize = 60;

#[derive(Default)]
struct Run {
    phase: Cell<usize>,
    step: Cell<usize>,
    /// The last movement.
    asked: Cell<Option<Instant>>,
    /// The pictures since then: when the last one was drawn, how long all of them took, and how many there are.
    last: Cell<(f64, f64, usize)>,
    /// The first one that has the lists as wide as they are now.
    first: Cell<f64>,
    firsts: RefCell<Vec<f64>>,
    times: RefCell<Vec<(f64, f64, usize)>>,
    text: RefCell<String>,
    size: Cell<(u32, u32)>,
    dragged: Cell<Option<Instant>>,
    wanted: Cell<(u32, u32)>,
    right: Cell<bool>,
    file: String,
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

const PHASES: [&str; 7] = ["over a menu", "scrolling", "a menu opens", "another size", "at the edge", "menu, moving", "dragging"];

/// As the user does it with the edge of the window.
#[cfg(windows)]
fn edge(w: &slint::winit_030::winit::window::Window, width: u32, height: u32) {
    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    #[link(name = "user32")]
    unsafe extern "system" {
        fn SetWindowPos(window: isize, after: isize, x: i32, y: i32, width: i32, height: i32, flags: u32) -> i32;
    }
    if let Ok(RawWindowHandle::Win32(h)) = w.window_handle().map(|h| h.as_raw()) {
        // SAFETY: the window is of this thread. It is not moved or activated.
        unsafe { SetWindowPos(h.hwnd.get(), 0, 0, 0, width as i32, height as i32, 0x0002 | 0x0004 | 0x0010) };
    }
}
/// Another program asks what is in the window, as those for speech, clipboards and the places of windows do.
#[cfg(windows)]
fn look_at(w: &slint::winit_030::winit::window::Window) {
    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    #[link(name = "user32")]
    unsafe extern "system" {
        fn SendMessageW(window: isize, message: u32, w: usize, l: isize) -> isize;
    }
    if let Ok(RawWindowHandle::Win32(h)) = w.window_handle().map(|h| h.as_raw()) {
        // SAFETY: WM_GETOBJECT for the root of the accessible objects; the window is of this thread.
        let r = unsafe { SendMessageW(h.hwnd.get(), 0x003D, 0, -25) };
        println!("accessible: {r}");
    }
}
#[cfg(not(windows))]
fn look_at(_: &slint::winit_030::winit::window::Window) {}

#[cfg(not(windows))]
fn edge(_: &slint::winit_030::winit::window::Window, _: u32, _: u32) {}

/// 0, 1 … most … 1, 0, 1 …
fn there_and_back(n: usize, most: usize) -> f32 {
    let n = n % (2 * most);
    n.min(2 * most - n) as f32
}

thread_local! { static ME: RefCell<std::rc::Weak<Run>> = RefCell::default(); }

/// How large the window is.
fn room() -> (f32, f32) {
    let w = window();
    let w = w.ui.window();
    let s = w.size().to_logical(w.scale_factor());
    (s.width, s.height)
}

impl Run {
    fn event(&self) -> Option<Event> {
        let n = self.step.get();
        let (w, h) = room();
        Some(match self.phase.get() {
            2 => {
                if n.is_multiple_of(2) { window().menus.title(2, 90.0, 30.0, true) } else { window().menus.close() }
                return None;
            }
            3 => {
                let by = there_and_back(n, 20) as u32 * 8 + 8;
                let (w, h) = self.size.get();
                window().ui.window().set_size(slint::PhysicalSize::new(w - by, h - by));
                return None;
            }
            5 => {
                // The pointer comes from somewhere, and the button is pressed in the middle of a refresh of the screen.
                for i in 0..6u64 {
                    slint::Timer::single_shot(Duration::from_millis(4 * i), move || {
                        window().ui.window().dispatch_event(Event::PointerMoved { position: LogicalPosition::new(150.0 + 12.0 * i as f32, 160.0 + 24.0 * i as f32) });
                    });
                }
                self.asked.set(None);
                let me = ME.with(|m| m.borrow().upgrade()).expect("it runs");
                slint::Timer::single_shot(Duration::from_millis(22 + n as u64 % 7), move || {
                    me.last.take();
                    me.first.take();
                    me.asked.set(Some(Instant::now()));
                    if n.is_multiple_of(2) { window().menus.title(2, 90.0, 30.0, true) } else { window().menus.close() }
                });
                return None;
            }
            4 => {
                let by = there_and_back(n, 20) as u32 * 8 + 8;
                let (w, h) = self.size.get();
                window().ui.window().with_winit_window(|win| edge(win, w - by, h - by));
                return None;
            }
            0 => Event::PointerMoved { position: LogicalPosition::new(window().menus.place().0 + 40.0, 60.0 + 24.0 * there_and_back(n, 14)) },
            _ => Event::PointerScrolled { position: LogicalPosition::new(w / 4.0, h / 2.0), delta_x: 0.0, delta_y: if n < STEPS / 2 { -30.0 } else { 30.0 } },
        })
    }

    fn begin(self: &Rc<Self>) {
        match self.phase.get() {
            0 => shellship_ui::inside::bars::tool_pressed("menu", room().0 - 300.0, 40.0),
            1 => window().menus.close(),
            2 => {}
            4 => {}
            5 => {}
            6 => return self.drag(),
            3 => {
                window().menus.close();
                let s = window().ui.window().size();
                self.size.set((s.width, s.height));
            }
            _ => {
                std::fs::write(&self.file, &*self.text.borrow()).unwrap();
                let _ = slint::quit_event_loop();
                return;
            }
        }
        self.step.set(0);
        let me = self.clone();
        slint::Timer::single_shot(Duration::from_millis(500), move || {
            me.times.take();
            me.firsts.take();
            me.first.take();
            me.next();
        });
    }

    /// One size after the other, each as soon as the last one is drawn, as with a mouse that sends many movements.
    fn drag(self: &Rc<Self>) {
        window().menus.close();
        self.step.set(0);
        let me = self.clone();
        slint::Timer::single_shot(Duration::from_millis(500), move || {
            me.times.take();
            me.asked.set(None);
            me.dragged.set(Some(Instant::now()));
            me.further();
        });
    }

    fn further(self: &Rc<Self>) {
        let n = self.step.get();
        self.step.set(n + 1);
        let (w, h) = self.size.get();
        let by = there_and_back(n, 40) as u32 * 8 + 8;
        self.wanted.set((w - by, h - by));
        window().ui.window().with_winit_window(|win| edge(win, w - by, h - by));
    }

    fn next(self: &Rc<Self>) {
        let me = self.clone();
        if self.asked.take().is_some() && self.last.get().2 > 0 {
            self.times.borrow_mut().push(self.last.take());
            self.firsts.borrow_mut().push(self.first.take());
        }
        if self.step.get() >= STEPS {
            self.report();
            self.phase.set(self.phase.get() + 1);
            return self.begin();
        }
        self.asked.set(Some(Instant::now()));
        if let Some(e) = self.event() {
            window().ui.window().dispatch_event(e);
        }
        self.step.set(self.step.get() + 1);
        slint::Timer::single_shot(EVERY, move || me.next());
    }

    fn drawn(self: &Rc<Self>, began: Instant) {
        if let Some(since) = self.dragged.get() {
            let s = window().ui.window().size();
            if (s.width, s.height) != self.wanted.get() {
                return;
            }
            self.times.borrow_mut().push((ms(since.elapsed()), ms(began.elapsed()), 1));
            self.dragged.set(Some(Instant::now()));
            if self.step.get() < 120 {
                return self.further();
            }
            self.dragged.set(None);
            self.report();
            self.phase.set(self.phase.get() + 1);
            let me = self.clone();
            slint::Timer::single_shot(Duration::from_millis(300), move || me.begin());
            return;
        }
        if let Some(asked) = self.asked.get() {
            let (_, all, n) = self.last.get();
            self.last.set((ms(asked.elapsed()), all + ms(began.elapsed()), n + 1));
            // What it was drawn with.
            if self.first.get() == 0.0 && self.right.get() {
                self.first.set(ms(asked.elapsed()));
            }
        }
    }

    fn report(&self) {
        let mut all = self.times.take();
        let n = all.len();
        let mut of = |f: fn(&(f64, f64, usize)) -> f64| {
            all.sort_by(|a, b| f(a).total_cmp(&f(b)));
            let at = |i: usize| all.get(i.min(n.saturating_sub(1))).map_or(0.0, f);
            (at(n / 2), at(n * 95 / 100), at(n))
        };
        let (until, draw, pictures) = (of(|t| t.0), of(|t| t.1), of(|t| t.2 as f64));
        let mut first = self.firsts.take();
        first.sort_by(f64::total_cmp);
        let f = |p: usize| first.get(first.len() * p / 100).copied().unwrap_or(0.0);
        write!(self.text.borrow_mut(), "first right picture: median {:5.1}, 95 % {:5.1} ms | ", f(50), f(95)).unwrap();
        writeln!(self.text.borrow_mut(), "{:12} {n:3} times; until the last picture: median {:.1}, 95 % {:.1}, longest {:.1} ms; drawing: {:.1}, {:.1}, {:.1} ms; pictures: {}, at most {}", PHASES[self.phase.get()], until.0, until.1, until.2, draw.0, draw.1, draw.2, pictures.0, pictures.2).unwrap();
    }
}

/// A desktop beside that of the user. Its windows are drawn like others, and nobody sees them.
#[cfg(windows)]
fn unseen() {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn CreateDesktopW(name: *const u16, device: *const u16, mode: *const u8, flags: u32, access: u32, security: *const u8) -> isize;
        fn SetThreadDesktop(desktop: isize) -> i32;
    }
    let name: Vec<u16> = "shellship-speed\0".encode_utf16().collect();
    // SAFETY: the name ends with 0, and this thread has no window yet.
    let ok = unsafe { SetThreadDesktop(CreateDesktopW(name.as_ptr(), std::ptr::null(), std::ptr::null(), 0, 0x1000_0000, std::ptr::null())) };
    assert!(ok != 0, "no desktop: {}", std::io::Error::last_os_error());
}
#[cfg(not(windows))]
fn unseen() {}

fn main() {
    if std::env::var_os("SPEED_UNSEEN").is_some() {
        unseen();
    }
    let mut args = std::env::args().skip(1);
    let (renderer, file) = (args.next().expect("a renderer"), args.next().expect("a file"));
    let folder = std::path::PathBuf::from(if cfg!(windows) { "C:\\Windows\\System32" } else { "/usr/bin" });
    let mut side = |or: f32| args.next().map_or(or, |a| a.parse().expect("a number"));
    let size = slint::LogicalSize::new(side(1280.0), side(800.0));
    // SAFETY: nothing else runs yet.
    unsafe { std::env::set_var("SHELLSHIP_SETTINGS", format!("{file}.ini")) };
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name(renderer.clone())
        .with_winit_window_attributes_hook(|a| a.with_active(false))
        .select()
        .expect("the renderer");
    let w = shellship_desktop::start::window(shellship_desktop::start::Loop, [folder.into()]).expect("the window");
    let run = Rc::new(Run { text: RefCell::new(format!("{renderer}\n")), file, ..Run::default() });
    ME.with(|m| *m.borrow_mut() = Rc::downgrade(&run));
    let r = run.clone();
    let trace = std::env::var_os("SPEED_TRACE").is_some();
    let start = Instant::now();
    w.ui.window().on_winit_window_event(move |_, e| {
        if trace && r.phase.get() >= 3 && r.step.get() < 4 {
            println!("{:9.2} phase {} step {} {e:?}", ms(start.elapsed()), r.phase.get(), r.step.get());
        }
        // What the program does with it.
        shellship_desktop::start::heard(e);
        if matches!(e, WindowEvent::RedrawRequested) {
            r.right.set(app().is_settled());
        }
        if matches!(e, WindowEvent::RedrawRequested) {
            // This runs after the window is drawn.
            let (r, began) = (r.clone(), Instant::now());
            let _ = slint::spawn_local(async move { r.drawn(began) });
        }
        EventResult::Propagate
    });
    w.ui.window().set_size(size);
    w.ui.show().unwrap();
    slint::Timer::single_shot(Duration::ZERO, shellship_desktop::top::dress);
    if std::env::var_os("SPEED_ACCESS").is_some() {
        slint::Timer::single_shot(Duration::from_millis(700), || {
            window().ui.window().with_winit_window(look_at);
        });
    }
    slint::Timer::single_shot(Duration::from_millis(1500), move || run.begin());
    slint::run_event_loop().unwrap();
    let s = w.ui.window().size();
    println!("{} x {}, scale {}", s.width, s.height, w.ui.window().scale_factor());
}
