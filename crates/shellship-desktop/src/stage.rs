//! The window without a display: for pictures (`shots.rs`) and for the test of
//! the layout (`tests/layout.rs`). It has a home folder of its own with some
//! files, servers and keys, and [`scenes`] goes through everything it can show.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex};
use std::task::{Context, Poll, Wake, Waker};
use std::time::{Duration, Instant};

use shellship_model::exec::{Executor, LocalFuture};
use shellship_model::settings::{self, Change};
use shellship_model::vfs::Location;
use shellship_ui::inside::app::{self, App, app};
use shellship_ui::inside::sheets::{self, ask};
use shellship_ui::inside::{act, bars, host, menu};
use slint::{ComponentHandle, Model};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};

use crate::screen::window;

// ---- a loop that is turned by hand ------------------------------------------------------------------

#[derive(Default)]
struct Bell {
    rung: Mutex<bool>,
    heard: Condvar,
}

impl Wake for Bell {
    fn wake(self: Arc<Self>) {
        *self.rung.lock().unwrap() = true;
        self.heard.notify_all();
    }
}

type Due = (Instant, Box<dyn FnOnce()>);

#[derive(Default)]
struct Turning {
    tasks: RefCell<Vec<Pin<Box<dyn Future<Output = ()>>>>>,
    timers: RefCell<Vec<Due>>,
    /// The time does not go on by itself: see `rest`.
    still: Cell<bool>,
    bell: Arc<Bell>,
}

thread_local! {
    static LOOP: Rc<Turning> = Rc::default();
}

struct ByHand;

impl Executor for ByHand {
    fn spawn_local(&self, f: LocalFuture) {
        LOOP.with(|l| {
            l.tasks.borrow_mut().push(f);
            l.bell.clone().wake();
        });
    }
    fn after(&self, d: Duration, f: Box<dyn FnOnce()>) {
        // What takes long is not waited for in a test that has to see the same each time.
        let d = if d > SHORT && LOOP.with(|l| l.still.get()) { Duration::from_secs(86400) } else { d };
        LOOP.with(|l| l.timers.borrow_mut().push((Instant::now() + d, f)));
    }
    fn every(&self, d: Duration, mut f: Box<dyn FnMut() -> bool>) {
        let d = if LOOP.with(|l| l.still.get()) { SHORT * 2 } else { d };
        self.after(d, Box::new(move || {
            if f() {
                ByHand.every(d, f);
            }
        }));
    }
}

/// Do what waits. False: there was nothing.
fn turn() -> bool {
    let l = LOOP.with(Rc::clone);
    let mut some = false;
    if std::mem::take(&mut *l.bell.rung.lock().unwrap()) {
        some = true;
        let waker = Waker::from(l.bell.clone());
        let mut cx = Context::from_waker(&waker);
        for mut t in l.tasks.take() {
            if t.as_mut().poll(&mut cx) == Poll::Pending {
                l.tasks.borrow_mut().push(t);
            }
        }
    }
    let now = Instant::now();
    let (due, later): (Vec<Due>, Vec<Due>) = l.timers.take().into_iter().partition(|t| t.0 <= now);
    l.timers.borrow_mut().extend(later);
    for (_, f) in due {
        some = true;
        f();
    }
    slint::platform::update_timers_and_animations();
    some
}

/// Turn until nothing is left to do. While the program waits for another thread or a time that comes soon, nothing has to
/// happen for a while.
pub fn settle() {
    const QUIET: Duration = Duration::from_millis(60);
    let end = Instant::now() + Duration::from_secs(10);
    let mut last = Instant::now();
    while last.elapsed() < QUIET && Instant::now() < end {
        if turn() {
            last = Instant::now();
        } else {
            let soon = LOOP.with(|l| l.timers.borrow().iter().any(|t| t.0 < Instant::now() + QUIET));
            if shellship_model::rt::waited() == 0 && !soon && !*LOOP.with(|l| l.bell.clone()).rung.lock().unwrap() {
                break;
            }
            let bell = LOOP.with(|l| l.bell.clone());
            let rung = bell.rung.lock().unwrap();
            let _ = bell.heard.wait_timeout_while(rung, Duration::from_millis(10), |r| !*r).unwrap();
        }
    }
}

/// The pauses of the program itself, e.g. before a folder that has changed is read again.
const SHORT: Duration = Duration::from_millis(300);

/// From now on what is seen does not depend on how fast the computer is: only `rest` ends the pauses.
pub fn hold_time() {
    LOOP.with(|l| l.still.set(true));
}

/// Turn until nothing is left to do, and after each pause of the program again. What another thread has noticed is there too.
pub fn rest() {
    const QUIET: Duration = Duration::from_millis(40);
    loop {
        settle();
        let bell = LOOP.with(|l| l.bell.clone());
        let heard = *bell.heard.wait_timeout_while(bell.rung.lock().unwrap(), QUIET, |r| !*r).unwrap().0;
        let now = Instant::now();
        let ended = LOOP.with(|l| l.timers.borrow_mut().iter_mut().filter(|t| t.0 < now + SHORT).map(|t| t.0 = now).count());
        if !heard && ended == 0 && shellship_model::rt::waited() == 0 {
            break;
        }
    }
}

struct Headless(Rc<MinimalSoftwareWindow>);

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}

// ---- the home folder ----------------------------------------------------------------------------------

/// A folder for one run, removed at the end.
pub struct Stage {
    pub home: PathBuf,
    pub window: Rc<MinimalSoftwareWindow>,
}

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

/// Remove a folder, whatever was done to its modes.
fn remove(folder: &Path) {
    #[cfg(unix)]
    if let Ok(all) = std::fs::read_dir(folder).or_else(|_| {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700))?;
        std::fs::read_dir(folder)
    }) {
        for e in all.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())) {
            remove(&e.path());
        }
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700));
    }
    let _ = std::fs::remove_dir_all(folder);
}

fn files(home: &Path) -> std::io::Result<()> {
    for d in ["Documents/Reports", "Documents/Letters", "Downloads", "Pictures/Holiday", "Projects/website/css", "Projects/website/images", "Music", ".ssh"] {
        std::fs::create_dir_all(home.join(d))?;
    }
    let sizes: &[(&str, usize)] = &[
        ("budget-2026.ods", 48_213),
        ("minutes of the meeting.odt", 21_004),
        ("a very long file name that does not fit into a narrow column of the list.txt", 812),
        ("notes.md", 3_902),
        ("backup.tar.gz", 2_400_311),
        ("photo.jpg", 1_833_004),
        ("script.sh", 640),
        ("readme.txt", 1_204),
        (".hidden", 12),
    ];
    for (name, size) in sizes {
        let line = b"The quick brown fox jumps over the lazy dog.\n";
        let data: Vec<u8> = line.iter().copied().cycle().take(*size).collect();
        std::fs::write(home.join("Documents").join(name), data)?;
    }
    for (name, text) in [("index.html", "<!doctype html>\n<title>Hello</title>\n"), ("server.conf", "listen 443 ssl;\n"), ("css/main.css", "body { margin: 0 }\n"), ("readme.txt", "Other text\n")] {
        std::fs::write(home.join("Projects/website").join(name), text)?;
    }
    std::fs::write(
        home.join(".ssh/config"),
        "Host web\n  HostName web.example.org\n  User deploy\n  IdentityFile ~/.ssh/id_ed25519\n\nHost database\n  HostName 192.0.2.17\n  User admin\n  Port 2222\n  ProxyJump web\n\nHost archive-of-the-department\n  HostName archive.example.org\n",
    )?;
    for (name, passphrase) in [("id_ed25519", ""), ("office", "secret")].into_iter().filter(|(n, _)| !home.join(".ssh").join(n).exists()) {
        let _ = std::process::Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", passphrase, "-C", "me@computer", "-f"]).arg(home.join(".ssh").join(name)).stdin(std::process::Stdio::null()).status();
    }
    std::fs::write(home.join(".ssh/known_hosts"), "")?;
    Ok(())
}

fn own_settings(home: &Path) {
    let fields = |f: &[(&str, &str)]| f.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect();
    settings::update(Change::Commands, |s| {
        s.commands = vec![
            fields(&[("id", "a1"), ("name", "Count the Lines"), ("command", "wc -l {files}"), ("output", "true"), ("shortcut", "Ctrl+Alt+L")]),
            fields(&[("id", "a2"), ("name", "Restart the Web Server"), ("command", "sudo systemctl restart nginx"), ("place", "server")]),
        ];
        s.editors = vec![fields(&[("id", "b1"), ("files", "*.html, *.css"), ("command", "code --wait {file}")])];
    });
    let at = |p: &str| Location::Local(home.join(p));
    settings::update(Change::Favorites, |s| {
        let site = shellship_model::places::encode(&at("Projects/website"), Some(&Location::Remote { server: shellship_model::vfs::Server::new("web"), path: "/srv/www".into() }));
        s.favorite_names.insert(site.clone(), "Website".into());
        s.favorites = vec![site, at("Projects/website").encode(), at("Documents/Reports").encode()];
    });
    settings::update(Change::Favorites, |s| {
        for (label, values) in [
            ("web", &[("group", "Work/Web"), ("favorite", "true"), ("colour", "green"), ("icon", "nvr")][..]),
            ("deploy@staging.example.org", &[("name", "Staging"), ("group", "Work/Web"), ("saved", "true"), ("key-file", "~/.ssh/id_ed25519")]),
            ("admin@backup.example.org", &[("name", "Backup"), ("group", "Work"), ("saved", "true")]),
            ("me@raspberry.local", &[("name", "Raspberry Pi"), ("saved", "true"), ("favorite", "true")]),
        ] {
            s.servers.insert(label.into(), fields(values));
        }
    });
    settings::update(Change::Session, |s| {
        s.workspaces = vec![settings::Workspace { name: "Website".into(), panes: vec![(vec![at("Projects/website").encode()], 0), (vec![at("Documents").encode()], 0)], active: 0 }];
    });
}

/// The window with that home folder. Once in a program, before anything else runs.
pub fn open(width: f32, height: f32, scale: f32) -> Stage {
    open_with(width, height, scale, RepaintBufferType::NewBuffer)
}

/// The same with a buffer that keeps the last picture, as on Windows, where only what has changed is drawn.
pub fn open_with(width: f32, height: f32, scale: f32, buffer: RepaintBufferType) -> Stage {
    let home = std::env::temp_dir().join(format!("shellship-stage-{}", std::env::var("SHELLSHIP_STAGE").unwrap_or_else(|_| std::process::id().to_string())));
    let _ = std::fs::remove_dir_all(&home);
    files(&home).expect("the files of the stage");
    for (name, folder) in [("HOME", ""), ("USERPROFILE", ""), ("XDG_CONFIG_HOME", ".config"), ("XDG_DATA_HOME", ".local/share"), ("XDG_STATE_HOME", ".local/state"), ("XDG_CACHE_HOME", ".cache"), ("SHELLSHIP_SETTINGS", "settings.ini")] {
        // SAFETY: no other thread runs yet.
        unsafe { std::env::set_var(name, home.join(folder)) };
    }
    let window = MinimalSoftwareWindow::new(buffer);
    slint::platform::set_platform(Box::new(Headless(window.clone()))).expect("the first platform");
    own_settings(&home);
    let w = crate::start::window(ByHand, [Location::Local(home.join("Documents")).uri().into()]).expect("the window");
    shellship_model::jobs::listen(|| {
        app().change(app::JOBS);
        true
    });
    app().panes()[1].tab().browser.navigate(Location::Local(home.join("Projects/website")));
    let stage = Stage { home, window };
    stage.size(width, height, scale);
    w.ui.show().expect("show");
    settle();
    stage
}

impl Stage {
    pub fn size(&self, width: f32, height: f32, scale: f32) {
        self.window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: scale });
        self.window.set_size(slint::PhysicalSize::new((width * scale) as u32, (height * scale) as u32));
        render_all();
        settle();
    }

    /// Draw it as a screen would: width, height and the pixels.
    #[must_use]
    pub fn draw(&self) -> (u32, u32, Vec<slint::Rgb8Pixel>) {
        let size = WindowAdapter::size(&*self.window);
        let mut pixels = vec![slint::Rgb8Pixel::default(); (size.width * size.height) as usize];
        self.window.request_redraw();
        // Drawing can change sizes, and those the rest.
        for _ in 0..8 {
            let drawn = self.window.draw_if_needed(|r| {
                r.render(&mut pixels, size.width as usize);
            });
            settle();
            if !drawn {
                break;
            }
        }
        (size.width, size.height, pixels)
    }
}

/// Draw every part again.
fn render_all() {
    app().render_all();
    let w = window();
    w.menus.show(&w.ui);
}

// ---- all there is to see ------------------------------------------------------------------------------

fn select(names: &[&str]) {
    app().tab().set_chosen(names.iter().map(|n| (*n).to_string()));
}

/// Close all that is open.
pub fn clear() {
    let a = app();
    while let Some(o) = a.sheets.top() {
        a.sheets.close(&o);
    }
    window().menus.close();
    a.end_toast(None);
    settle();
}

/// The window as it was, for tests that change it.
pub struct Before {
    settings: settings::Settings,
    tabs: [(Vec<String>, u32); 2],
    active: usize,
    flags: [bool; 6],
}

impl Before {
    #[must_use]
    pub fn take() -> Before {
        let a = app();
        Before { settings: settings::get(), tabs: a.panes().map(|p| p.stored()), active: a.active(), flags: Self::flags(&a) }
    }

    fn flags(a: &App) -> [bool; 6] {
        [a.sidebar.get(), window().ui.get_mac(), a.bottom.is_shown(0), a.bottom.is_shown(1), a.sync_browsing.get(), a.marking()]
    }

    pub fn restore(&self, stage: &Stage) {
        use Change::{Browsing, Commands, Editing, Favorites, Keys, Layout, Theme, Toolbar, Transfers, Views};
        shellship_model::jobs::goes_on();
        clear();
        for f in ["Documents", "Projects"] {
            remove(&stage.home.join(f));
        }
        files(&stage.home).expect("the files of the stage");
        let a = app();
        settings::update(Change::Session, |s| s.clone_from(&self.settings));
        for change in [Theme, Toolbar, Favorites, Transfers, Editing, Browsing, Views, Layout, Commands, Keys] {
            settings::update(change, |_| {});
        }
        // The first two are the transfers and the log.
        while a.bottom.has_output() {
            a.bottom.close_output(2);
        }
        let [sidebar, mac, jobs, log, sync, marking] = self.flags;
        a.sidebar.set(sidebar);
        if window().ui.get_mac() != mac {
            window().set_mac(mac);
        }
        for (n, on) in [(0, jobs), (1, log)] {
            if a.bottom.is_shown(n) && !on {
                a.bottom.toggle(n);
            }
        }
        for (n, on) in [(0, jobs), (1, log)] {
            if on && !a.bottom.is_shown(n) {
                a.bottom.toggle(n);
            }
        }
        a.sync_browsing.set(sync);
        a.set_marking(marking);
        for (pane, (tabs, at)) in a.panes().iter().zip(&self.tabs) {
            pane.restore(tabs, *at as usize);
            pane.tab().filtering.set(false);
            pane.tab().editing.set(false);
        }
        a.activate(self.active);
        render_all();
        settle();
    }
}

/// The window of the keys, once it has read them.
pub fn keys() -> Rc<shellship_ui::inside::sheet::Open> {
    act::run("ssh-keys");
    let o = app().sheets.top().expect("a window");
    for _ in 0..100 {
        settle();
        if !o.sheet.view().busy {
            break;
        }
    }
    o
}

/// The entry of the menu that is open.
pub fn pick(label: &str) {
    settle();
    let all: Vec<String> = window().menus.model().iter().next().map(|m| m.entries.iter().map(|e| e.label.to_string()).collect()).unwrap_or_default();
    let n = all.iter().position(|l| l == label);
    window().menus.pick(0, n.unwrap_or_else(|| panic!("no entry “{label}” in {all:?}")));
    settle();
}

fn setting(id: &str, value: &str) {
    shellship_model::options::set(id, value).expect(id);
}

/// A menu of the bar, where the bar has it.
fn bar_menu(n: i32) {
    window().menus.title(n, 60.0 * n as f32, 28.0, true);
}

pub type Scene = (String, Box<dyn Fn(&App)>);

/// Each one is shown on the window as the one before it has left it, after [`clear`].
#[must_use]
pub fn scenes() -> Vec<Scene> {
    let mut all: Vec<Scene> = Vec::new();
    let mut add = |name: &str, f: Box<dyn Fn(&App)>| all.push((name.to_string(), f));
    let run = |id: &'static str| Box::new(move |_: &App| act::run(id)) as Box<dyn Fn(&App)>;
    let with = |names: &'static [&'static str], id: &'static str| {
        Box::new(move |_: &App| {
            select(names);
            act::run(id);
        }) as Box<dyn Fn(&App)>
    };

    add("main", Box::new(|_| select(&["notes.md", "readme.txt"])));
    add("main-with-everything", Box::new(|a| {
        a.sidebar.set(true);
        settings::update(Change::Toolbar, |s| s.toolbar.menu_bar = true);
        a.bottom.open(0);
        a.panes()[0].open(a.tab().loc());
        a.panes()[1].tab().filtering.set(true);
        a.panes()[1].tab().filter("*.css");
        a.change(app::LAYOUT | app::SIDE | app::PANES);
    }));
    for n in 0..shellship_ui::menu::bar().len() as i32 {
        add(&format!("menu-{n}"), Box::new(move |_| bar_menu(n)));
    }
    add("submenu", Box::new(|_| {
        bar_menu(2);
        settle();
        window().menus.hover(0, 4, (0.0, 0.0));
    }));
    add("menu-of-connections", Box::new(|_| {
        menu::open_live(|| act::entries(shellship_model::actions::connections_button()), (420.0, 60.0), 0.0);
        settle();
        let n = window().menus.model().iter().next().and_then(|m| m.entries.iter().position(|e| e.label == "All Connections"));
        window().menus.hover(0, n.expect("all connections"), (0.0, 0.0));
    }));
    for (id, _) in &shellship_model::sites::GROUP_STYLES[1..] {
        add(&format!("menu-of-connections-{id}"), Box::new(move |_| {
            setting("connection-groups", id);
            menu::open(menu::grouped(act::entries(shellship_model::actions::connections("connections"))), (420.0, 60.0), 0.0, 0.0);
        }));
    }
    add("menu-of-the-plus-button", Box::new(|_| menu::open(bars::new_tab_menu(), (300.0, 100.0), 0.0, 0.0)));
    add("menu-of-a-file", Box::new(|a| {
        a.panes()[1].tab().end_filter();
        select(&["notes.md"]);
        act::context_menu(true, (300.0, 200.0));
    }));
    add("menu-of-the-folder", Box::new(|_| act::context_menu(false, (300.0, 200.0))));
    add("menu-of-a-column", Box::new(|_| act::head_menu("size", (400.0, 120.0))));
    add("menu-of-the-toolbar", Box::new(|_| bars::bar_menu("end:2", 500.0, 60.0)));
    add("log", Box::new(|a| a.bottom.open(1)));
    add("path", Box::new(|a| {
        a.bottom.toggle(1);
        a.tab().editing.set(true);
        a.change(app::PANES);
    }));
    add("icons", Box::new(|a| {
        a.tab().editing.set(false);
        act::run("view-mode::icons");
    }));
    add("columns", run("view-mode::columns"));
    add("groups", Box::new(|a| {
        act::run("view-mode::list");
        shellship_model::views::set(&a.tab().loc(), "group", "kind");
    }));
    add("stacked", Box::new(|a| {
        shellship_model::views::set(&a.tab().loc(), "group", "none");
        act::run("panes::stacked");
    }));
    add("one-pane", run("panes::one"));
    add("differences", Box::new(|_| {
        act::run("panes::side");
        act::run("mark-differences");
    }));
    add("transfers", Box::new(|a| {
        act::run("mark-differences");
        select(&["photo.jpg", "budget-2026.ods"]);
        act::run("copy-to-other");
        a.bottom.open(0);
    }));
    add("text-under-icons", Box::new(|a| {
        a.bottom.toggle(0);
        settings::update(Change::Toolbar, |s| s.toolbar.style = settings::ToolbarStyle::TextUnderIcons);
    }));
    add("toast", Box::new(|a| {
        settings::update(Change::Toolbar, |s| s.toolbar.style = settings::ToolbarStyle::ActionLabels);
        a.toast("Sync Browsing on: steps repeat in the other pane");
    }));

    add("new-folder", run("new-folder"));
    add("rename", with(&["notes.md"], "rename"));
    add("rename-many", with(&["notes.md", "readme.txt", "photo.jpg"], "rename"));
    add("new-link", run("new-link"));
    add("delete", with(&["notes.md", "readme.txt"], "delete"));
    add("delete-permanently", with(&["notes.md"], "delete-permanently"));
    add("copy-over", with(&["readme.txt"], "copy-to-other"));
    add("copy-with-options", with(&["notes.md"], "copy-with-options"));
    add("compress", with(&["notes.md", "readme.txt"], "compress"));
    add("open-with", with(&["notes.md"], "open-with"));
    add("preview", with(&["notes.md"], "preview"));
    add("checksums", with(&["notes.md", "readme.txt"], "checksums"));
    add("properties", with(&["notes.md"], "get-info"));
    add("properties-of-many", with(&["notes.md", "readme.txt", "Reports"], "get-info"));
    add("find", run("find"));
    add("quick-open", run("quick-open"));
    add("quick-select", run("quick-select"));
    add("view-options", run("view-options"));
    add("tab-options", run("tab-options"));
    add("connect", run("connect"));
    add("connections", run("manage-connections"));
    add("menu-of-favorites", Box::new(|_| {
        menu::open_live(bars::favorites, (420.0, 60.0), 0.0);
        window().menus.hover(0, 0, (0.0, 0.0));
        settle();
        // On the button that removes the first one.
        window().ui.window().dispatch_event(WindowEvent::PointerMoved { position: slint::LogicalPosition::new(609.0, 78.0) });
    }));
    add("connection", Box::new(|_| sheets::connection::open(Some("database"))));
    add("icon-of-a-connection", Box::new(|_| {
        sheets::connection::open(Some("web"));
        sheets::icons::open("Icon", "nvr", |_| {});
    }));
    add("server", Box::new(|_| sheets::small::server(&shellship_model::vfs::Server::new("web"))));
    add("keys", Box::new(|_| drop(keys())));
    let of_keys = |id: &'static str| {
        Box::new(move |_: &App| {
            let o = keys();
            o.select([0]);
            o.sheet.clone().button(id, (420.0, 200.0));
        }) as Box<dyn Fn(&App)>
    };
    add("keys-menu", of_keys("more"));
    add("keys-import", Box::new(|_| {
        menu::open(keys().menu(Some(1)), (420.0, 300.0), 0.0, 0.0);
        pick("Import…");
    }));
    add("sync", run("sync"));
    add("sync-with-differences", Box::new(|a| {
        act::run("sync");
        settle();
        if let Some(o) = a.sheets.top() {
            o.sheet.clone().button("go", (0.0, 0.0));
        }
    }));
    add("saved", run("saved"));
    add("workspaces", run("workspaces"));
    add("shortcuts", run("shortcuts"));
    add("about", run("about"));
    add("add-favorite", run("add-favorite"));
    add("favorite", Box::new(|_| bars::edit_favorite(&settings::peek(|s| s.favorites[0].clone()))));
    add("command", Box::new(|_| sheets::command::open(shellship_model::commands::List::Commands, Some("a1"))));
    add("editor", Box::new(|_| sheets::command::open(shellship_model::commands::List::Editors, None)));
    add("errors", Box::new(|_| sheets::small::errors(&["/srv/www/a: Permission denied".into(), "/srv/www/b: No space left on device".into()])));
    for p in shellship_model::options::PAGES {
        add(&format!("settings-{}", p.id), Box::new(|_| sheets::settings::open(p.id)));
    }
    add("settings-search", Box::new(|a| {
        sheets::settings::open("");
        if let Some(o) = a.sheets.top() {
            o.sheet.clone().side_find("key");
        }
    }));

    add("question-host-key", Box::new(|_| {
        use shellship_model::askpass::Prompts;
        let text = "The authenticity of host 'web.example.org (192.0.2.4)' can't be established.\nED25519 key fingerprint is SHA256:3xH0mV8yJxkq0mXv1wYc9nRr7Tq2bLp5dFs8GhJkLmN.\nThis key is not known by any other names.\nAre you sure you want to continue connecting (yes/no/[fingerprint])?";
        shellship_model::exec::spawn_local(async move {
            host::Questions.host_key("web".into(), text.into()).await;
        });
    }));
    add("question-password", Box::new(|_| {
        use shellship_model::askpass::Prompts;
        shellship_model::exec::spawn_local(async {
            host::Questions.secret("web".into(), "deploy@web.example.org's password:".into(), true, false).await;
        });
    }));
    add("question-sleep", Box::new(|_| {
        use shellship_model::afterwards::{Ended, Then};
        sheets::ended::done(&Ended { text: String::new(), failed: false, then: Then::Sleep });
    }));
    add("message", Box::new(|_| ask::say("Can't Connect", "ssh: connect to host web.example.org port 22: Connection timed out")));
    add("flat", Box::new(|_| setting("theme", "flat")));
    add("one-bar", Box::new(|_| settings::update(Change::Toolbar, |s| s.toolbar.menu_bar = false)));
    add("main-menu", Box::new(|_| bars::tool_pressed("menu", 1100.0, 34.0)));
    add("without-status-bar", run("show-status-bar"));
    // The pointer is on the button that closes the first tab.
    let on_cross = |x: f32, y: f32| move |_: &App| window().ui.window().dispatch_event(WindowEvent::PointerMoved { position: slint::LogicalPosition::new(x, y) });
    let cross = on_cross(294.0, 60.0);
    add("tabs-with-the-pointer-on-a-cross", Box::new(move |a| {
        many_tabs(a);
        settle();
        cross(a);
    }));
    add("as-on-macos", Box::new(|a| {
        act::run("show-status-bar");
        window().set_mac(true);
        a.change(app::TOOLS);
    }));
    add("tabs-of-the-flat-theme", Box::new(on_cross(229.0, 68.0)));
    for (id, _) in &shellship_model::tablook::STYLES[1..] {
        add(&format!("tabs-with-{id}"), Box::new(move |a| {
            a.panes()[0].select(2);
            setting("tab-colors", id);
        }));
    }
    for style in settings::ToolbarStyle::ALL {
        add(&format!("toolbar-on-macos-{}", style.id()), Box::new(move |_| settings::update(Change::Toolbar, |s| s.toolbar.set_style(style))));
    }
    add("toolbar-menu-on-macos", Box::new(|_| {
        settings::update(Change::Toolbar, |s| s.toolbar.set_style(settings::ToolbarStyle::ActionLabels));
        bars::bar_menu("", 600.0, 30.0);
    }));
    add("settings-on-macos", run("preferences"));
    add("connect-on-macos", run("connect"));
    add("question-on-macos", Box::new(|_| ask::say("Can't Connect", "ssh: connect to host web.example.org port 22: Connection timed out")));
    add("no-toolbar-on-macos", Box::new(|_| settings::update(Change::Toolbar, |s| s.toolbar.visible = false)));
    add("title-bar-of-the-system", Box::new(|_| {
        window().set_mac(false);
        settings::update(Change::Toolbar, |s| {
            s.toolbar.visible = true;
            s.toolbar.menu_bar = true;
            s.toolbar.blend = false;
        });
    }));
    for at in ["left", "right", "bottom"] {
        add(&format!("toolbar-at-the-{at}"), Box::new(move |_| {
            setting("toolbar-position", at);
            settings::update(Change::Toolbar, |s| (s.toolbar.blend, s.toolbar.menu_bar) = (true, at == "bottom"));
        }));
    }
    add("large-text", Box::new(|_| {
        setting("toolbar-position", "top");
        setting("list-text", "150");
    }));
    add("light", Box::new(|_| setting("theme", "light")));
    add("folder-that-cannot-be-read", Box::new(|a| a.tab().browser.navigate(Location::Local("/nothing/is/here".into()))));
    add("output-of-a-command", Box::new(|a| {
        a.tab().browser.navigate(Location::home().join("Documents"));
        settle();
        select(&["notes.md"]);
        shellship_ui::inside::files::command("a1");
        settle();
        a.change(app::JOBS);
    }));
    // Its file has gone.
    let failed = |list: bool| {
        Box::new(move |a: &App| {
            for n in 0..3 {
                if a.bottom.is_shown(n) {
                    a.bottom.toggle(n);
                }
            }
            let Location::Local(here) = a.tab().loc() else { return };
            let _ = std::fs::write(here.join("script.sh"), "");
            a.tab().browser.reload();
            settle();
            select(&["script.sh"]);
            let _ = std::fs::remove_file(here.join("script.sh"));
            act::run("copy-to-other");
            settle();
            if list {
                a.bottom.open(0);
            }
            a.change(app::JOBS);
        }) as Box<dyn Fn(&App)>
    };
    add("transfer-that-failed", failed(false));
    add("list-with-a-transfer-that-failed", failed(true));
    all
}

fn many_tabs(a: &App) {
    let [l, r] = a.panes();
    for (p, names) in [(&r, ["Staging", "Local"].as_slice()), (&l, ["Backup", "Local", "web"].as_slice())] {
        let loc = p.tab().loc();
        for n in names {
            let colour = match *n { "Backup" | "Staging" => "green", "web" => "red", _ => "" };
            p.open_as(shellship_model::tablook::Look { name: (*n).into(), colour: colour.into(), ..Default::default() }, loc.clone());
        }
    }
    a.activate(0);
    l.select(0);
}

/// Hold the pointer over a place of the window.
pub fn point(window: &MinimalSoftwareWindow, x: f32, y: f32) {
    window.dispatch_event(WindowEvent::PointerMoved { position: slint::LogicalPosition::new(x, y) });
}

/// All scenes one after the other; `see` looks at each of them.
pub fn walk(stage: &Stage, mut see: impl FnMut(&Stage, &str)) {
    for (n, (name, show)) in scenes().into_iter().enumerate() {
        clear();
        show(&app());
        settle();
        see(stage, &format!("{:02}-{name}", n + 1));
    }
    clear();
}
