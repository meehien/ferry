//! How long ShellShip needs from a movement of the pointer until the window is drawn:
//! `speed RENDERER RESULTS [WIDTH HEIGHT]` opens the window (without taking the keyboard), moves over the entries of the
//! main menu, scrolls a list, and writes the times to a file. RENDERER is "software" or "femtovg".
use std::cell::{Cell, RefCell};
use std::fmt::Write;
use std::rc::Rc;
use std::time::{Duration, Instant};

use shellship_desktop::app::app;
use shellship_model::vfs::Location;
use slint::platform::WindowEvent as Event;
use slint::winit_030::winit::event::WindowEvent;
use slint::winit_030::{EventResult, WinitWindowAccessor};
use slint::{ComponentHandle, LogicalPosition};

/// The time between two movements, longer than a picture takes, and how many there are.
const EVERY: Duration = Duration::from_millis(32);
const STEPS: usize = 100;

#[derive(Default)]
struct Run {
    phase: Cell<usize>,
    step: Cell<usize>,
    /// The last movement.
    asked: Cell<Option<Instant>>,
    /// From there until it is drawn, and of that the drawing.
    times: RefCell<Vec<(f64, f64)>>,
    text: RefCell<String>,
    file: String,
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

const PHASES: [&str; 2] = ["over a menu", "scrolling"];

/// 0, 1 … most … 1, 0, 1 …
fn there_and_back(n: usize, most: usize) -> f32 {
    let n = n % (2 * most);
    n.min(2 * most - n) as f32
}

impl Run {
    fn event(&self) -> Event {
        let n = self.step.get();
        let a = app();
        let (w, h) = a.room();
        match self.phase.get() {
            0 => Event::PointerMoved { position: LogicalPosition::new(a.menus.place().0 + 40.0, 60.0 + 24.0 * there_and_back(n, 14)) },
            _ => Event::PointerScrolled { position: LogicalPosition::new(w / 4.0, h / 2.0), delta_x: 0.0, delta_y: if n < STEPS / 2 { -30.0 } else { 30.0 } },
        }
    }

    fn begin(self: &Rc<Self>) {
        match self.phase.get() {
            0 => shellship_desktop::bars::tool_pressed("menu", app().room().0 - 300.0, 40.0),
            1 => app().menus.close(),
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
            me.next();
        });
    }

    fn next(self: &Rc<Self>) {
        let me = self.clone();
        if self.step.get() >= STEPS {
            self.report();
            self.phase.set(self.phase.get() + 1);
            return self.begin();
        }
        self.asked.set(Some(Instant::now()));
        app().ui.window().dispatch_event(self.event());
        self.step.set(self.step.get() + 1);
        slint::Timer::single_shot(EVERY, move || me.next());
    }

    fn drawn(&self, began: Instant) {
        if let Some(asked) = self.asked.take() {
            self.times.borrow_mut().push((ms(asked.elapsed()), ms(began.elapsed())));
        }
    }

    fn report(&self) {
        let mut all = self.times.take();
        let n = all.len();
        let mut of = |f: fn(&(f64, f64)) -> f64| {
            all.sort_by(|a, b| f(a).total_cmp(&f(b)));
            let at = |i: usize| all.get(i.min(n.saturating_sub(1))).map_or(0.0, f);
            (at(n / 2), at(n * 95 / 100), at(n))
        };
        let (until, draw) = (of(|t| t.0), of(|t| t.1));
        writeln!(self.text.borrow_mut(), "{:12} {n:3} pictures; until drawn: median {:.1}, 95 % {:.1}, longest {:.1} ms; drawing: {:.1}, {:.1}, {:.1} ms", PHASES[self.phase.get()], until.0, until.1, until.2, draw.0, draw.1, draw.2).unwrap();
    }
}

fn main() {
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
    let a = shellship_desktop::start::window(shellship_desktop::host::Loop, vec![Location::Local(folder)]).expect("the window");
    let run = Rc::new(Run { text: RefCell::new(format!("{renderer}\n")), file, ..Run::default() });
    let r = run.clone();
    a.ui.window().on_winit_window_event(move |_, e| {
        if matches!(e, WindowEvent::RedrawRequested) {
            // This runs after the window is drawn.
            let (r, began) = (r.clone(), Instant::now());
            let _ = slint::spawn_local(async move { r.drawn(began) });
        }
        EventResult::Propagate
    });
    a.ui.window().set_size(size);
    a.ui.show().unwrap();
    slint::Timer::single_shot(Duration::ZERO, shellship_desktop::top::dress);
    slint::Timer::single_shot(Duration::from_millis(1500), move || run.begin());
    slint::run_event_loop().unwrap();
    let s = a.ui.window().size();
    println!("{} x {}, scale {}", s.width, s.height, a.ui.window().scale_factor());
}
