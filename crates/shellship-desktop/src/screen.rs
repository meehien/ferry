//! The window: what shellship-ui says is drawn by the interface in `ui/`. Each value becomes a struct of
//! `ui/types.slint` in one place here, and the models of the one before are used again (`models.rs`), so that only what
//! has changed is drawn.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use shellship_ui::draw::{self, BtnKind, Fold, Mark, PaneState, Panes, RowKind, Sort, ToolKind, ToolsAt, ViewMode};
use shellship_ui::menu::MenuRequest;
use shellship_ui::screen::ListText;
use shellship_ui::{Metrics, Screen};
use slint::winit_030::{WinitWindowAccessor, winit, winit::window::UserAttentionType};
use slint::{Color, ComponentHandle, Global, Image, Model, ModelRc, SharedString};

use crate::menus::Menus;
use crate::models::{List, keep, reuse};
use crate::ui;

pub struct Window {
    pub ui: ui::AppWindow,
    pub menus: Menus,
    /// The file that is shown as a picture, already read.
    picture: RefCell<Option<(PathBuf, Image)>>,
    /// Something is drawn when this event is over.
    due: Cell<bool>,
    /// The windows beside this one. A test has a single window, and draws them in it.
    beside: RefCell<Vec<Rc<Beside>>>,
    pub many: Cell<bool>,
    /// The one of them that has the keyboard.
    front: RefCell<String>,
    colours: RefCell<Option<draw::Theme>>,
}

struct Beside {
    id: String,
    ui: ui::SheetWindow,
    focus: Cell<i32>,
}

impl Beside {
    fn dye(&self, t: &draw::Theme) {
        dye(&self.ui, t);
        if let (Some(bar), Some(text)) = (t.toolbar, t.text) {
            self.ui.window().with_winit_window(|w| crate::system::dress_beside(w, t.dark, bar, text));
        }
    }
}

thread_local! {
    static WINDOW: RefCell<Option<Rc<Window>>> = const { RefCell::new(None) };
}

/// It exists from the start of the program to its end.
pub fn window() -> Rc<Window> {
    WINDOW.with_borrow(Clone::clone).expect("the window")
}

impl Window {
    pub fn start(ui: ui::AppWindow) -> Rc<Window> {
        let w = Rc::new(Window { ui, menus: Menus::default(), picture: RefCell::default(), due: Cell::new(false), beside: RefCell::default(), many: Cell::new(false), front: RefCell::default(), colours: RefCell::default() });
        w.set_mac(cfg!(target_os = "macos"));
        w.ui.set_menus(w.menus.model());
        WINDOW.set(Some(w.clone()));
        w
    }

    /// Bars and buttons as macOS has them.
    pub fn set_mac(&self, on: bool) {
        self.ui.set_mac(on);
        self.ui.global::<ui::M>().set_mac(on);
    }

    /// Before a picture is drawn: what has changed belongs in it, because the next one comes a refresh of the screen
    /// later. No timers run here, as they do things that can wait until it is drawn.
    pub fn ready(&self) {
        if self.due.get() {
            shellship_ui::ready();
            self.show_menus();
        }
    }

    /// In the window that has the keyboard.
    fn show_menus(&self) {
        if self.menus.show(&self.ui) {
            let front = self.front.borrow();
            let model = |here: bool| if here { self.menus.model() } else { ModelRc::default() };
            let beside = self.beside.borrow();
            self.ui.set_menus(model(!beside.iter().any(|b| b.id == *front)));
            beside.iter().for_each(|b| b.ui.set_menus(model(b.id == *front)));
        }
    }

    /// The window with the keyboard is this one of those beside the main one, or the main one ("").
    pub fn fronted(&self, id: &str) {
        if *self.front.borrow() != id {
            self.menus.close();
            self.front.replace(id.into());
        }
        shellship_ui::user::front(id);
    }

    /// The windows beside the main one are there as `all` says, each with those that are over it.
    fn show_beside(&self, all: &[Rc<draw::Sheet>]) {
        let gone: Vec<_> = self.beside.borrow_mut().extract_if(.., |b| all.iter().all(|s| s.id != b.id)).collect();
        for b in gone {
            if *self.front.borrow() == b.id {
                self.front.take();
            }
            // It fails only when the loop has ended.
            let _ = b.ui.hide();
        }
        for s in all.iter().filter(|s| s.beside) {
            let there = self.beside.borrow().iter().find(|b| b.id == s.id).cloned();
            let b = match there {
                Some(b) => b,
                None => match self.open_beside(s) {
                    Ok(b) => b,
                    Err(e) => {
                        eprintln!("shellship: no window for {}: {e}", s.title);
                        continue;
                    }
                },
            };
            let old = b.ui.get_sheets();
            let mine = all.iter().filter(|x| x.id == s.id || x.over == s.id);
            b.ui.set_sheets(reuse(Some(&old), mine.map(|s| self.sheet(&old, s)).collect()));
            // Asked for again, or on a field of it.
            if b.focus.replace(s.focus_tick) != s.focus_tick && s.focus.is_empty() {
                b.ui.window().with_winit_window(winit::window::Window::focus_window);
            }
        }
    }

    fn open_beside(&self, s: &draw::Sheet) -> Result<Rc<Beside>, slint::PlatformError> {
        let b = Rc::new(Beside { id: s.id.clone(), ui: ui::SheetWindow::new()?, focus: Cell::new(s.focus_tick) });
        crate::wire::connect(&b.ui);
        b.ui.global::<ui::M>().set_mac(self.ui.get_mac());
        let (w, main) = (b.ui.window(), self.ui.window());
        // One that has the height of its content says so in a moment.
        let height = if s.height > 0.0 { s.height } else { 240.0 };
        b.ui.set_least_width((s.width * 0.6).max(320.0));
        b.ui.set_least_height(if s.height > 0.0 { (s.height * 0.5).max(240.0) } else { 120.0 });
        w.set_size(slint::LogicalSize::new(s.width, height));
        let (weak, asked) = (b.ui.as_weak(), Cell::new(0.0_f32));
        b.ui.on_needs(move |height| {
            let Some(ui) = weak.upgrade().filter(|_| (asked.replace(height) - height).abs() > 0.5) else { return };
            let (w, most) = (ui.window(), window().screen_height() * 0.9);
            let width = w.size().to_logical(w.scale_factor()).width;
            w.set_size(slint::LogicalSize::new(width, height.min(most)));
        });
        // In the middle of the main one, and in front of it.
        let (at, room, scale) = (main.position(), main.size(), main.scale_factor());
        let middle = |at: i32, room: u32, size: f32| at + (room as i32 - (size * scale) as i32) / 2;
        w.set_position(slint::PhysicalPosition::new(middle(at.x, room.width, s.width), middle(at.y, room.height, height)));
        crate::start::beside(&b.ui, &b.id);
        b.ui.show()?;
        if let Some(t) = &*self.colours.borrow() {
            b.dye(t);
        }
        // The system makes the window, and with it the title bar, a little later.
        let weak = Rc::downgrade(&b);
        let _ = slint::spawn_local(async move {
            let Some(b) = weak.upgrade() else { return };
            if b.ui.window().winit_window().await.is_ok()
                && let Some(t) = &*window().colours.borrow()
            {
                b.dye(t);
            }
        });
        self.front.replace(b.id.clone());
        self.beside.borrow_mut().push(b.clone());
        Ok(b)
    }

    /// Of the screen that this window is on.
    fn screen_height(&self) -> f32 {
        let of = |w: &winit::window::Window| w.current_monitor().map(|m| m.size().height as f32 / w.scale_factor() as f32);
        self.ui.window().with_winit_window(of).flatten().unwrap_or(800.0)
    }

    fn sheet(&self, old: &ModelRc<ui::Sheet>, s: &draw::Sheet) -> ui::Sheet {
        sheet(old.iter().find(|o| o.id == s.id.as_str()).unwrap_or_default(), s, s.picture.as_deref().and_then(|p| self.image(p)))
    }

    fn draw(&self) {
        self.due.set(false);
        shellship_ui::render();
        self.show_menus();
        // Slint waits with a picture until a refresh of the screen after the last one. This one is asked for
        // directly, because the window draws only what has changed and is done long before.
        if cfg!(windows) {
            self.ui.window().with_winit_window(winit::window::Window::request_redraw);
        }
    }

    /// A file as a picture. It is read once.
    fn image(&self, file: &Path) -> Option<Image> {
        let mut last = self.picture.borrow_mut();
        if last.as_ref().is_none_or(|(f, _)| f != file) {
            *last = Image::load_from_path(file).ok().map(|i| (file.to_path_buf(), i));
        }
        last.as_ref().map(|(_, i)| i.clone())
    }
}

impl Screen for Window {
    fn layout(&self, l: &draw::Layout) {
        let ui = &self.ui;
        ui.set_sidebar(l.sidebar);
        ui.set_sidebar_width(l.sidebar_width);
        ui.set_share(l.share);
        ui.set_bottom(l.bottom);
        ui.set_bottom_height(l.bottom_height);
        ui.set_panes(match l.panes { Panes::Side => "side", Panes::Stacked => "stacked", Panes::One => "one" }.into());
        ui.set_active(l.active as i32);
    }

    fn pane(&self, n: usize, p: &draw::Pane, s: &draw::Spot) {
        let ui = &self.ui;
        let s = ui::Spot { status: s.status.as_str().into(), scroll_tick: s.scroll_tick, scroll_row: s.scroll_row, top_tick: s.top_tick };
        if n == 0 {
            ui.set_pane0(pane(&ui.get_pane0(), p));
            ui.set_spot0(s);
        } else {
            ui.set_pane1(pane(&ui.get_pane1(), p));
            ui.set_spot1(s);
        }
    }

    fn tools(&self, b: &draw::Bars) {
        let ui = &self.ui;
        ui.global::<ui::Act>().set_narrowed(b.narrowed.as_str().into());
        ui.set_blend(b.blend);
        ui.set_tools_at(match b.tools_at { ToolsAt::Top => "top", ToolsAt::Bottom => "bottom", ToolsAt::Left => "left", ToolsAt::Right => "right" }.into());
        ui.set_menu_bar(b.menu_bar);
        ui.set_menu_titles(keep(Some(&ui.get_menu_titles()), b.menu_titles.iter().map(Into::into).collect()));
        ui.set_tools(b.tools);
        ui.set_tools_under(b.tools_under);
        ui.set_tools_pictures(b.tools_pictures);
        ui.set_tools_more(b.tools_more);
        let zone = |old: ModelRc<ui::Tool>, all: &[draw::Tool]| reuse(Some(&old), all.iter().map(tool).collect());
        ui.set_tools_start(zone(ui.get_tools_start(), &b.tools_start));
        ui.set_tools_center(zone(ui.get_tools_center(), &b.tools_center));
        ui.set_tools_end(zone(ui.get_tools_end(), &b.tools_end));
    }

    fn places(&self, all: &[draw::Place]) {
        self.ui.set_places(reuse(Some(&self.ui.get_places()), all.iter().map(place).collect()));
    }

    fn bottom(&self, b: &draw::Bottom) {
        let ui = &self.ui;
        ui.set_panels(reuse(Some(&ui.get_panels()), b.panels.iter().map(|p| ui::Panel { title: p.title.as_str().into(), closes: p.closes }).collect()));
        ui.set_panel(b.panel as i32);
        ui.set_panel_buttons(buttons(Some(&ui.get_panel_buttons()), &b.panel_buttons));
        let old = ui.get_jobs();
        ui.set_jobs(reuse(Some(&old), b.jobs.iter().enumerate().map(|(n, j)| job(old.row_data(n).as_ref(), j)).collect()));
        ui.set_panel_empty(b.panel_empty.as_str().into());
        ui.set_log(List::of(&ui.get_log(), &b.log, line));
        ui.set_log_tick(b.log_tick);
    }

    fn summary(&self, s: &draw::Summary) {
        let ui = &self.ui;
        ui.set_summary(s.summary.as_str().into());
        ui.set_summary_part(s.summary_part.unwrap_or(-1.0));
        ui.set_keeping(s.keeping.as_str().into());
        ui.set_keeping_bad(s.keeping_bad);
    }

    fn sheets(&self, all: &[Rc<draw::Sheet>]) {
        let old = self.ui.get_sheets();
        self.show_beside(all);
        let here = all.iter().filter(|s| !s.beside && s.over.is_empty());
        self.ui.set_sheets(reuse(Some(&old), here.map(|s| self.sheet(&old, s)).collect()));
        if all.iter().all(|s| s.picture.is_none()) {
            self.picture.take();
        }
    }

    fn theme(&self, t: &draw::Theme) {
        dye(&self.ui, t);
        self.beside.borrow().iter().for_each(|b| b.dye(t));
        self.colours.replace(Some(t.clone()));
    }
    fn caption(&self, text: &str) {
        self.ui.set_caption(text.into());
    }
    fn toast(&self, text: &str) {
        let front = self.front.borrow();
        self.ui.set_toast(if front.is_empty() { text } else { "" }.into());
        self.beside.borrow().iter().for_each(|b| b.ui.set_toast(if b.id == *front { text } else { "" }.into()));
    }
    fn focus(&self) {
        self.ui.set_focus_tick(self.ui.get_focus_tick().wrapping_add(1));
    }

    fn drag(&self, d: Option<&draw::Drag>) {
        let ui = &self.ui;
        if let Some(d) = d {
            ui.set_drag_text(d.drag_text.as_str().into());
            ui.set_drag_x(d.drag_x);
            ui.set_drag_y(d.drag_y);
        }
        ui.set_dragging(d.is_some());
    }

    fn menu(&self, m: MenuRequest) {
        self.menus.open(m);
    }
    fn close_menus(&self) {
        self.menus.close();
    }
    fn open_menu_bar(&self) {
        self.menus.enter_bar();
    }

    fn redraw(&self) {
        if !self.due.replace(true) {
            slint::Timer::single_shot(Duration::ZERO, || window().draw());
        }
    }

    fn attention(&self, _: &str) {
        self.ui.window().with_winit_window(|w| {
            if !w.has_focus() {
                w.request_user_attention(Some(UserAttentionType::Informational));
            }
        });
    }

    fn quit(&self) {
        // It fails only when the loop has ended.
        let _ = slint::quit_event_loop();
    }

    fn metrics(&self) -> Metrics {
        // The bar of a list lies over its right side.
        Metrics { character: 7.0, line: 18.0, letter: 7.0, unit: 6.0, bar: 14.0, head: 24.0, cell: 19.0, name: 50.0, dot: 12.0, tile: 116.0, title: self.ui.get_title_height() }
    }
    fn text_width(&self, text: &str, of: ListText) -> f32 {
        let ui = &self.ui;
        ui.set_ruler_text(text.into());
        ui.set_ruler_mono(of == ListText::Mono);
        ui.set_ruler_title(of == ListText::Title);
        // The arrow with its space.
        ui.get_ruler_width() + if of == ListText::Title { 14.0 } else { 0.0 }
    }
    fn room(&self) -> (f32, f32) {
        let w = self.ui.window();
        let s = w.size().to_logical(w.scale_factor());
        (s.width, s.height)
    }
    fn area(&self) -> (f32, f32, f32, f32) {
        let ui = &self.ui;
        (ui.get_area_x(), ui.get_area_y(), ui.get_area_width(), ui.get_area_height())
    }
    fn is_maximized(&self) -> bool {
        self.ui.window().is_maximized()
    }
    fn has_windows(&self) -> bool {
        self.many.get()
    }
    fn is_mac(&self) -> bool {
        self.ui.get_mac()
    }
    fn can_draw(&self, file: &Path) -> bool {
        // It may be another one than the last time.
        self.picture.take();
        self.image(file).is_some()
    }
}

// ---- each value as the interface has it ----------------------------------------------------------------

/// The colours and measures of a window: each has its own.
fn dye<'a, U: ComponentHandle>(ui: &'a U, t: &draw::Theme)
where
    ui::C<'a>: Global<'a, U>,
    ui::M<'a>: Global<'a, U>,
{
    let c = ui.global::<ui::C>();
    c.set_window(colour(t.window));
    c.set_text(colour(t.text));
    c.set_list(colour(t.list));
    c.set_toolbar(colour(t.toolbar));
    c.set_sidebar(colour(t.sidebar));
    c.set_popover(colour(t.popover));
    c.set_card(colour(t.card));
    c.set_accent(colour(t.accent));
    c.set_accent_text(colour(t.accent_text));
    c.set_on_accent(colour(t.on_accent));
    c.set_border(colour(t.border));
    c.set_zebra(colour(t.zebra));
    c.set_secondary(colour(t.secondary));
    c.set_faint(colour(t.faint));
    c.set_bar(colour(t.bar));
    c.set_line(colour(t.line));
    c.set_other_selection(colour(t.other_selection));
    c.set_icon(colour(t.icon));
    c.set_hover(colour(t.hover));
    c.set_tint(colour(t.tint));
    c.set_tint_strong(colour(t.tint_strong));
    c.set_tab(colour(t.tab));
    c.set_panel(colour(t.panel));
    c.set_trough(colour(t.trough));
    c.set_folder(colour(t.folder));
    c.set_dark(t.dark);
    let m = ui.global::<ui::M>();
    m.set_font(t.font);
    m.set_small(t.small);
    m.set_list(t.list_text);
    m.set_mono(t.mono.as_str().into());
    m.set_wide_tabs(t.wide_tabs);
    m.set_tab_bar(t.tab_bar);
    m.set_tab_tint(t.tab_tint);
}

/// None is transparent.
pub fn colour(c: Option<draw::Colour>) -> Color {
    c.map(|c| Color::from_argb_u8(c.a, c.r, c.g, c.b)).unwrap_or_default()
}

fn buttons(old: Option<&ModelRc<ui::Btn>>, all: &[draw::Btn]) -> ModelRc<ui::Btn> {
    let one = |b: &draw::Btn| ui::Btn {
        id: b.id.as_str().into(),
        label: b.label.as_str().into(),
        icon: b.icon.as_str().into(),
        enabled: b.enabled,
        kind: match b.kind { BtnKind::Plain => "", BtnKind::Primary => "primary", BtnKind::Danger => "danger" }.into(),
        tip: b.tip.as_str().into(),
        on: b.on,
    };
    reuse(old, all.iter().map(one).collect())
}

fn columns(old: &ModelRc<ui::Column>, all: &[draw::Column]) -> ModelRc<ui::Column> {
    let one = |c: &draw::Column| ui::Column {
        id: c.id.as_str().into(),
        title: c.title.as_str().into(),
        width: c.width,
        right: c.right,
        mono: c.mono,
        tags: c.tags,
        sort: match c.sort { Sort::None => 0, Sort::Up => 1, Sort::Down => 2 },
    };
    reuse(Some(old), all.iter().map(one).collect())
}

fn entry(e: &draw::Entry, old: Option<&ui::Entry>) -> ui::Entry {
    ui::Entry {
        name: e.name.as_str().into(),
        icon: e.icon.as_str().into(),
        cells: keep(old.map(|o| &o.cells), e.cells.iter().map(Into::into).collect()),
        tags: keep(old.map(|o| &o.tags), e.tags.iter().map(|c| colour(Some(*c))).collect()),
        sign: e.sign.as_str().into(),
        sign_colour: colour(e.sign_colour),
        tip: e.tip.as_str().into(),
        header: e.header,
        open: e.open,
        selected: e.selected,
        current: e.current,
        dim: e.dim,
    }
}

fn pane(old: &ui::Pane, p: &draw::Pane) -> ui::Pane {
    let tab = |t: &draw::Tab| ui::Tab {
        title: t.title.as_str().into(),
        icon: t.icon.as_str().into(),
        tip: t.tip.as_str().into(),
        pinned: t.pinned,
        coloured: t.colour.is_some(),
        colour: colour(t.colour),
        on: t.on,
        off: t.off,
    };
    let crumb = |c: &draw::Crumb| ui::Crumb { text: c.text.as_str().into(), tip: c.tip.as_str().into(), last: c.last };
    let beside = |old: &ModelRc<ui::Entry>, all: &[draw::Entry]| reuse(Some(old), all.iter().enumerate().map(|(n, e)| entry(e, old.row_data(n).as_ref())).collect());
    ui::Pane {
        tabs: reuse(Some(&old.tabs), p.tabs.iter().map(tab).collect()),
        crumbs: reuse(Some(&old.crumbs), p.crumbs.iter().map(crumb).collect()),
        columns: columns(&old.columns, &p.columns),
        rows: List::of(&old.rows, &p.rows, entry),
        active: p.active,
        mode: match p.mode { ViewMode::List => "list", ViewMode::Icons => "icons", ViewMode::Columns => "columns" }.into(),
        row_height: p.row_height,
        icon_size: p.icon_size,
        zebra: p.zebra,
        status_bar: p.status_bar,
        name_width: p.name_width,
        state: match p.state { PaneState::List => "", PaneState::Loading => "loading", PaneState::Message => "message" }.into(),
        message: p.message.as_str().into(),
        empty: p.empty.as_str().into(),
        editing: p.editing,
        path: p.path.as_str().into(),
        filtering: p.filtering,
        filter: p.filter.as_str().into(),
        before: beside(&old.before, p.before.last().map_or(&[], Vec::as_slice)),
        after: beside(&old.after, &p.after),
        drop: p.drop,
    }
}

fn line(l: &draw::Line, old: Option<&ui::Line>) -> ui::Line {
    ui::Line {
        cells: keep(old.map(|o| &o.cells), l.cells.iter().map(Into::into).collect()),
        detail: l.detail.as_str().into(),
        icon: l.icon.as_str().into(),
        colour: colour(l.colour),
        coloured: l.colour.is_some(),
        mark: match l.mark { Mark::Usual => 0, Mark::Dim => 1, Mark::Problem => 2 },
        check: match l.check { None => 0, Some(false) => 1, Some(true) => 2 },
        tip: l.tip.as_str().into(),
        selected: l.selected,
        current: l.current,
        header: l.header,
    }
}

fn row(old: Option<&ui::Row>, r: &draw::Row) -> ui::Row {
    let kind = match r.kind {
        RowKind::Heading => "heading",
        RowKind::Line => "line",
        RowKind::Switch => "switch",
        RowKind::Choice => "choice",
        RowKind::Combo => "combo",
        RowKind::Number => "number",
        RowKind::Text => "text",
        RowKind::Password => "password",
        RowKind::File => "file",
        RowKind::Colour => "colour",
        RowKind::Icon => "icon",
        RowKind::Keys => "keys",
        RowKind::Example => "example",
        RowKind::Secret => "secret",
        RowKind::Code => "code",
        RowKind::Tick => "tick",
        RowKind::Value => "value",
        RowKind::Buttons => "buttons",
        RowKind::Item => "item",
        RowKind::Cells => "cells",
        RowKind::Signs => "signs",
        RowKind::Note => "note",
        // Only Qt's version has these.
        RowKind::List | RowKind::Chips => "",
    };
    // Another field has models of its own.
    let old = old.filter(|o| o.id == r.id.as_str() && o.kind == kind);
    let cell = |c: &draw::Cell| ui::Cell { label: c.label.as_str().into(), on: c.on, part: c.part, tip: c.tip.as_str().into() };
    ui::Row {
        id: r.id.as_str().into(),
        kind: kind.into(),
        title: r.title.as_str().into(),
        help: r.help.as_str().into(),
        value: r.value.as_str().into(),
        hint: r.hint.as_str().into(),
        detail: r.detail.as_str().into(),
        icon: r.icon.as_str().into(),
        choices: reuse(old.map(|o| &o.choices), r.choices.iter().map(Into::into).collect()),
        choice: r.choice.as_str().into(),
        on: r.on,
        enabled: r.enabled,
        changed: r.changed,
        bad: r.bad,
        unit: r.unit.as_str().into(),
        colour: colour(r.colour),
        cells: reuse(old.map(|o| &o.cells), r.cells.iter().map(cell).collect()),
        buttons: buttons(old.map(|o| &o.buttons), &r.buttons),
        part: r.part as i32,
        among: r.among.as_str().into(),
    }
}

fn side(s: &draw::Side) -> ui::Side {
    ui::Side {
        title: s.title.as_str().into(),
        detail: s.detail.as_str().into(),
        icon: s.icon.as_str().into(),
        header: s.header,
        colour: colour(s.colour),
        coloured: s.colour.is_some(),
        on: s.on,
        sign: s.sign.as_str().into(),
        tip: s.tip.as_str().into(),
        depth: s.depth,
        fold: match s.fold { Fold::None => 0, Fold::Closed => 1, Fold::Open => 2 },
        pinned: s.pinned,
    }
}

fn sheet(old: ui::Sheet, s: &draw::Sheet, picture: Option<Image>) -> ui::Sheet {
    let find = |f: &Option<draw::Find>| f.as_ref().map_or_else(Default::default, |f| (true, SharedString::from(&f.hint), SharedString::from(&f.text)));
    let (side_find, side_hint, side_search) = find(&s.side_find);
    let (has_find, find_hint, find_text) = find(&s.find);
    ui::Sheet {
        id: s.id.as_str().into(),
        title: s.title.as_str().into(),
        width: s.width,
        height: s.height,
        info: s.info.as_str().into(),
        has_side: s.side.is_some(),
        side: reuse(Some(&old.side), s.side.iter().flatten().map(side).collect()),
        side_width: s.side_width,
        side_tree: s.side_tree,
        side_search,
        side_buttons: buttons(Some(&old.side_buttons), &s.side_buttons),
        side_find,
        side_hint,
        heading: s.heading.as_str().into(),
        rows: reuse(Some(&old.rows), s.rows.iter().enumerate().map(|(n, r)| row(old.rows.row_data(n).as_ref(), r)).collect()),
        halves: s.halves,
        find: has_find,
        find_hint,
        find_text,
        columns: columns(&old.columns, &s.columns),
        lines: List::of(&old.lines, &s.lines, line),
        line_height: s.line_height,
        table: s.table,
        heads: s.heads,
        resets: s.resets,
        has_text: s.text.is_some(),
        text: s.text.as_deref().unwrap_or_default().into(),
        mono: s.mono,
        icon: s.icon.as_str().into(),
        has_picture: picture.is_some(),
        picture: picture.unwrap_or_default(),
        status: s.status.as_str().into(),
        bad: s.bad,
        busy: s.busy,
        left: buttons(Some(&old.left), &s.left),
        right: buttons(Some(&old.right), &s.right),
        scroll_tick: s.scroll_tick,
        scroll_line: s.scroll_line,
        focus_tick: s.focus_tick,
        focus: s.focus.as_str().into(),
    }
}

fn tool(t: &draw::Tool) -> ui::Tool {
    ui::Tool {
        id: t.id.as_str().into(),
        label: t.label.as_str().into(),
        icon: t.icon.as_str().into(),
        tip: t.tip.as_str().into(),
        shown: t.shown,
        on: t.on,
        enabled: t.enabled,
        kind: match t.kind { ToolKind::Button => "", ToolKind::Search => "search", ToolKind::Separator => "separator", ToolKind::Space => "space", ToolKind::Flexible => "flexible" }.into(),
        place: t.place.as_str().into(),
    }
}

fn place(p: &draw::Place) -> ui::Place {
    ui::Place {
        title: p.title.as_str().into(),
        detail: p.detail.as_str().into(),
        icon: p.icon.as_str().into(),
        header: p.header,
        colour: colour(p.colour.or(p.tint)),
        coloured: p.colour.is_some(),
        tinted: p.tint.is_some(),
        on: p.on,
        connected: p.connected,
    }
}

fn job(old: Option<&ui::Job>, j: &draw::Job) -> ui::Job {
    ui::Job {
        title: j.title.as_str().into(),
        route: j.route.as_str().into(),
        icon: j.icon.as_str().into(),
        status: j.status.as_str().into(),
        fraction: j.fraction,
        busy: j.busy,
        bar: j.bar,
        bad: j.bad,
        buttons: buttons(old.map(|o| &o.buttons), &j.buttons),
    }
}
