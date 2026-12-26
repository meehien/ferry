//! A window inside the window, or beside it: libadwaita's dialog or window with the parts that a sheet of shellship-ui has. Where its buttons and
//! its title are follows from what it is for (`Stand`).

use std::cell::{Cell, OnceCell, RefCell};
use std::ops::Range;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{glib, pango};
use shellship_ui::draw::{self, Btn, BtnKind, Fold, Line, Mark, RowKind, Stand};
use shellship_ui::{look, user};

use crate::form::Form;
use crate::list::{Hits, Keeper, List};
use crate::menu::{self, Menus};
use crate::rows::{Ctx, some};
use crate::{icons, layout, theme};

/// All that are open, the last one on top.
pub struct Sheets {
    win: adw::ApplicationWindow,
    menus: Rc<Menus>,
    open: RefCell<Vec<Rc<Shown>>>,
}

impl Sheets {
    pub fn new(win: &adw::ApplicationWindow, menus: &Rc<Menus>) -> Rc<Sheets> {
        Rc::new(Sheets { win: win.clone(), menus: menus.clone(), open: RefCell::default() })
    }

    /// The window of its own that has the keyboard, or what is in front in the active window.
    fn front(&self) -> Option<Rc<Shown>> {
        let open = self.open.borrow();
        let on = open.iter().find(|o| o.dialog.is_active());
        let over = on.map_or("", |o| &o.id);
        open.iter().rev().find(|o| o.over == over && !matches!(o.dialog, Frame::Window(_))).or(on).cloned()
    }

    pub fn show(&self, all: &[Rc<draw::Sheet>]) {
        let gone: Vec<_> = self.open.borrow_mut().extract_if(.., |o| !all.iter().any(|s| s.id == o.id)).collect();
        for o in gone {
            o.gone.set(true);
            o.dialog.close();
        }
        for s in all {
            let there = self.open.borrow().iter().find(|o| o.id == s.id).cloned();
            match there {
                Some(o) => {
                    o.show(s);
                    if s.beside {
                        o.fit(s);
                    }
                }
                None => {
                    let o = Shown::new(s, &self.menus);
                    self.open.borrow_mut().push(o.clone());
                    o.show(s);
                    o.fit(s);
                    let open = self.open.borrow();
                    let own = open.iter().find(|w| w.id == s.over).map(|w| w.toasts.clone().upcast::<gtk::Widget>());
                    o.dialog.present(&self.win, own.as_ref());
                }
            }
        }
    }

    /// Where a menu of the window in front opens.
    pub fn top(&self) -> Option<gtk::Widget> {
        self.toasts().map(Cast::upcast)
    }

    pub fn toasts(&self) -> Option<adw::ToastOverlay> {
        self.front().filter(|o| o.parts.is_some()).map(|o| o.toasts.clone())
    }

    /// What is typed counts before anything else is done.
    pub fn flush(&self) {
        if let Some(o) = self.front() {
            o.ctx.flush();
        }
    }
}

/// What it is drawn in: inside the main window, or beside it.
enum Frame {
    Dialog(adw::Dialog),
    Window(adw::Window),
    Popover(gtk::Popover),
}

impl Frame {
    fn new(s: &draw::Sheet, child: &adw::ToastOverlay, menus: &Menus) -> Frame {
        if s.stand == Stand::Popover
            && let Some(b) = menus.asked()
        {
            let p = gtk::Popover::builder().child(child).css_classes(["shellship-signs"]).build();
            b.set_popover(Some(&p));
            return Frame::Popover(p);
        }
        if s.beside {
            let w = adw::Window::builder().title(&s.title).content(child).default_width(s.width as i32).default_height(s.height as i32).build();
            let id = s.id.clone();
            w.connect_is_active_notify(move |w| if w.is_active() { user::front(&id) });
            crate::window::hear_keys(&w);
            return Frame::Window(w);
        }
        let asks = s.stand == Stand::Question;
        Frame::Dialog(adw::Dialog::builder().title(&s.title).child(child).content_width(if asks { -1 } else { s.width as i32 }).content_height(if s.height > 0.0 { s.height as i32 } else { -1 }).follows_content_size(asks).can_close(false).build())
    }

    /// `over`: something of the window of its own that it belongs to.
    fn present(&self, main: &adw::ApplicationWindow, over: Option<&gtk::Widget>) {
        match self {
            Frame::Dialog(d) => d.present(Some(over.unwrap_or(main.upcast_ref()))),
            Frame::Window(w) => {
                w.set_transient_for(Some(main));
                w.present();
            }
            Frame::Popover(p) => p.popup(),
        }
    }

    fn is_active(&self) -> bool {
        matches!(self, Frame::Window(w) if w.is_active())
    }

    fn close(&self) {
        match self {
            Frame::Dialog(d) => d.force_close(),
            Frame::Window(w) => w.destroy(),
            Frame::Popover(p) => p.popdown(),
        }
    }

    fn title(&self) -> glib::GString {
        match self {
            Frame::Dialog(d) => d.title(),
            Frame::Window(w) => w.title().unwrap_or_default(),
            Frame::Popover(_) => glib::GString::default(),
        }
    }

    fn set_title(&self, title: &str) {
        match self {
            Frame::Dialog(d) => d.set_title(title),
            Frame::Window(w) => w.set_title(Some(title)),
            Frame::Popover(_) => {}
        }
    }

    /// The field where the keyboard is, or will be when it is on the screen.
    fn focus(&self, field: Option<&gtk::Widget>) {
        match (self, field) {
            (Frame::Dialog(d), Some(f)) if !d.is_mapped() => d.set_focus(Some(f)),
            (Frame::Window(w), None) => w.present(),
            _ => {}
        }
    }
}

/// Its buttons are in the title bar.
fn is_read(s: &draw::Sheet) -> bool {
    s.beside && is_text(s) || s.stand == Stand::Reader
}

/// It has one long text.
fn is_text(s: &draw::Sheet) -> bool {
    s.log || s.text.is_some()
}

struct Shown {
    id: String,
    /// The window of its own that it is inside.
    over: String,
    stand: Stand,
    dialog: Frame,
    /// Closed by shellship-ui, not by the user.
    gone: Cell<bool>,
    /// The height that its content has asked for.
    fitted: Cell<i32>,
    toasts: adw::ToastOverlay,
    ctx: Rc<Ctx>,
    parts: Option<Parts>,
}

/// Those of a sheet, from the top down. What a sheet does not have is not made.
struct Parts {
    title: adw::WindowTitle,
    text: OnceCell<Text>,
    find: gtk::SearchEntry,
    form: Form,
    /// The choice in the title bar.
    head: Form,
    /// The choice at the bottom, with its name beside it.
    foot: (gtk::Box, gtk::Label, Form),
    /// Above the table.
    above: gtk::Label,
    rows: gtk::ScrolledWindow,
    middle: gtk::Box,
    table: OnceCell<Table>,
    status: gtk::Label,
    spinner: adw::Spinner,
    wait: adw::Spinner,
    /// Before the title, and at the bottom.
    start: Buttons,
    first: Buttons,
    below: Buttons,
    side: Option<Side>,
    focus: Cell<i32>,
}

enum Text {
    Words(gtk::Label),
    Page(Page),
    Picture(gtk::Picture),
    /// A picture, a title and a few words in the middle.
    Status(adw::StatusPage),
}

fn show_if(l: &gtk::Label, text: &str) {
    l.set_label(text);
    l.set_visible(!text.is_empty());
}

impl Shown {
    fn new(s: &draw::Sheet, menus: &Rc<Menus>) -> Rc<Shown> {
        let ctx = Ctx::new(&s.id, &s.title, matches!(s.stand, Stand::Question | Stand::Popover), s.resets, s.stand == Stand::Reader, menus);
        let toasts = adw::ToastOverlay::new();
        let (dialog, parts) = if s.stand == Stand::About {
            (Frame::Dialog(about().upcast()), None)
        } else {
            let dialog = Frame::new(s, &toasts, menus);
            let parts = Parts::new(s, &ctx, &dialog);
            toasts.set_child(Some(&parts.arranged(s, &dialog)));
            (dialog, Some(parts))
        };
        let me = Rc::new(Shown { id: s.id.clone(), over: s.over.clone(), stand: s.stand, dialog, gone: Cell::default(), fitted: Cell::default(), toasts, ctx, parts });
        let c = me.ctx.clone();
        let close = move || {
            c.flush();
            user::close();
        };
        match &me.dialog {
            Frame::Dialog(d) => {
                d.connect_close_attempt(move |_| close());
                let ended = me.ended();
                d.connect_closed(move |_| ended());
            }
            Frame::Window(w) => {
                w.connect_close_request(move |_| {
                    close();
                    glib::Propagation::Stop
                });
                let ended = me.ended();
                w.connect_unrealize(move |_| ended());
            }
            Frame::Popover(p) => {
                let ended = me.ended();
                p.connect_closed(move |p| {
                    ended();
                    // The next one is another.
                    let b = p.parent().and_downcast::<gtk::MenuButton>();
                    glib::idle_add_local_once(move || {
                        let Some(b) = b else { return };
                        b.set_popover(gtk::Popover::NONE);
                        b.grab_focus();
                    });
                });
            }
        }
        me
    }

    /// What to do when it is gone from the screen: shellship-ui does not know it yet, if it was not its own doing.
    fn ended(self: &Rc<Self>) -> impl Fn() + use<> {
        let me = Rc::downgrade(self);
        move || {
            let Some(me) = me.upgrade().filter(|me| !me.gone.replace(true)) else { return };
            if matches!(me.dialog, Frame::Window(_)) {
                user::front(&me.id);
            }
            user::close();
        }
    }

    /// What scrolls begins as high as what is in it: a scrolled window asks for less where a text can wrap.
    fn fit(&self, s: &draw::Sheet) {
        if let Frame::Dialog(d) = &self.dialog
            && s.stand == Stand::Reader
            && s.height == 0.0
        {
            d.set_content_height(self.toasts.measure(gtk::Orientation::Vertical, s.width as i32).1);
        }
        // A window goes on to grow with it, e.g. when the facts about a file have come.
        if let Frame::Window(w) = &self.dialog
            && s.height == 0.0
        {
            let screen = w.surface().and_then(|s| s.display().monitor_at_surface(&s)).map_or(800, |m| m.geometry().height());
            let need = self.toasts.measure(gtk::Orientation::Vertical, s.width as i32).1.min(look::highest(screen));
            if need > self.fitted.replace(need) {
                w.set_default_size(w.width().max(s.width as i32), need);
            }
        }
    }

    fn show(&self, s: &Rc<draw::Sheet>) {
        if let Some(p) = &self.parts {
            if self.dialog.title() != s.title {
                self.dialog.set_title(&s.title);
            }
            p.show(s, self.stand);
            if s.focus_tick != p.focus.replace(s.focus_tick) {
                let field = match (s.focus.as_str(), &p.side) {
                    ("find", _) => Some(p.find.clone().upcast()).filter(gtk::Widget::grab_focus),
                    ("side", Some(side)) => Some(side.find.clone().upcast()).filter(gtk::Widget::grab_focus),
                    (row, _) => p.form.focus(row),
                };
                // Before it is on the screen: it begins there.
                self.dialog.focus(field.as_ref());
            }
        }
    }
}

/// libadwaita's own.
fn about() -> adw::AboutDialog {
    adw::AboutDialog::builder()
        .application_name(look::about::NAME)
        .application_icon(gtk::gio::Application::default().and_then(|a| a.application_id()).unwrap_or_default())
        .version(look::about::VERSION)
        .comments(look::about::WHAT)
        .developer_name(look::about::AUTHOR)
        .copyright(look::about::COPYRIGHT)
        .license_type(gtk::License::Gpl30)
        .website(look::about::HOME)
        .build()
}

fn search(tell: impl Fn(&str) + 'static) -> gtk::SearchEntry {
    let w = gtk::SearchEntry::new();
    w.connect_search_changed(move |w| tell(&w.text()));
    w.connect_activate(|_| user::enter());
    w.connect_stop_search(|_| user::close());
    w
}

fn show_search(w: &gtk::SearchEntry, f: Option<&draw::Find>) {
    w.set_visible(f.is_some());
    if let Some(f) = f {
        w.set_placeholder_text(Some(&f.hint));
        // The text comes back after a moment: what was typed in it stays.
        if f.text.is_empty() && !w.has_focus() && !w.text().is_empty() {
            w.set_text("");
        }
    }
}

fn closes(b: &Btn) -> bool {
    ["close", "cancel"].contains(&b.id.as_str())
}

impl Parts {
    fn new(s: &draw::Sheet, ctx: &Rc<Ctx>, dialog: &Frame) -> Parts {
        let form = Form::new(ctx, s.halves);
        let rows = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).build();
        let middle = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(layout::units(2)).vexpand(true).build();
        let wait = adw::Spinner::builder().height_request(layout::lines(2)).vexpand(true).visible(false).build();
        middle.append(&wait);
        let plain = || Form::new(&Ctx::new(&s.id, &s.title, true, false, false, &ctx.menus), false);
        let foot = (layout::line(2), gtk::Label::new(None), plain());
        foot.0.append(&foot.1);
        foot.0.append(&foot.2.widget);
        foot.0.set_visible(false);
        // Where the main button is as narrow as one with a picture.
        let narrow = matches!(s.stand, Stand::Form | Stand::Reader) || matches!(s.stand, Stand::Page | Stand::Choice) && s.height == 0.0 && !s.table;
        Parts {
            title: adw::WindowTitle::new(&s.title, ""),
            text: OnceCell::new(),
            find: search(user::find),
            form,
            head: plain(),
            foot,
            above: gtk::Label::builder().xalign(0.0).wrap(true).wrap_mode(pango::WrapMode::WordChar).css_classes(["dim-label"]).visible(false).build(),
            rows,
            middle,
            wait,
            table: OnceCell::new(),
            status: gtk::Label::builder().xalign(0.0).wrap(true).hexpand(true).selectable(s.beside).visible(false).build(),
            spinner: adw::Spinner::builder().width_request(layout::lines(1)).height_request(layout::lines(1)).visible(false).build(),
            start: Buttons::new(ctx, narrow),
            first: Buttons::new(ctx, narrow),
            below: Buttons::new(ctx, narrow),
            side: s.side.is_some().then(|| Side::new(s, dialog)),
            focus: Cell::default(),
        }
    }

    /// Each in its place.
    fn arranged(&self, s: &draw::Sheet, dialog: &Frame) -> gtk::Widget {
        match s.stand {
            Stand::Question => self.question(s),
            Stand::Palette => {
                let all = layout::column(1);
                for side in [gtk::Widget::set_margin_top, gtk::Widget::set_margin_bottom, gtk::Widget::set_margin_start, gtk::Widget::set_margin_end] {
                    side(all.upcast_ref(), layout::units(2));
                }
                all.append(&self.find);
                all.append(&self.middle);
                all.upcast()
            }
            Stand::Popover => {
                let all = layout::column(1);
                all.append(&self.find);
                self.status.set_xalign(0.5);
                self.status.set_valign(gtk::Align::Start);
                self.status.add_css_class("dim-label");
                let found = layout::column(0);
                found.append(&self.form.widget);
                found.append(&self.status);
                self.rows.set_child(Some(&found));
                self.rows.set_max_content_height(layout::lines(20));
                all.append(&self.rows);
                self.below.widget.set_homogeneous(true);
                all.append(&self.below.widget);
                all.upcast()
            }
            Stand::Page | Stand::Choice | Stand::Reader | Stand::Task | Stand::Form | Stand::About => self.window(s, dialog),
        }
    }

    /// A few words in the middle, and the answers below them.
    fn question(&self, s: &draw::Sheet) -> gtk::Widget {
        let all = layout::column(0);
        all.add_css_class("shellship-question");
        all.append(&gtk::Label::builder().label(&s.title).wrap(true).max_width_chars(40).natural_wrap_mode(gtk::NaturalWrapMode::None).justify(gtk::Justification::Center).css_classes(["title-2"]).build());
        self.middle.set_margin_top(layout::units(4));
        self.middle.set_visible(false);
        all.append(&self.middle);
        let fields = layout::column(1);
        self.form.widget.set_margin_top(layout::units(4));
        fields.append(&self.form.widget);
        fields.append(&self.status);
        self.status.add_css_class("caption");
        all.append(&fields);
        let answers = &self.below.widget;
        answers.set_spacing(layout::units(2));
        answers.set_homogeneous(true);
        answers.set_margin_top(layout::units(3) + layout::half());
        all.append(answers);
        all.upcast()
    }

    fn window(&self, s: &draw::Sheet, dialog: &Frame) -> gtk::Widget {
        let bar = adw::HeaderBar::builder().title_widget(&self.title).build();
        bar.pack_start(&self.start.widget);
        bar.pack_start(&self.head.widget);
        if !s.info.is_empty() {
            bar.pack_end(&layout::hint(&s.info));
        }
        // As high as what is in it: a scrolled window would cut it off beside a text that can wrap.
        let whole = s.height == 0.0 && !s.table && !is_read(s);
        let view = adw::ToolbarView::new();
        view.add_top_bar(&bar);
        if self.side.is_some() {
            view.set_bottom_bar_style(adw::ToolbarStyle::RaisedBorder);
        }
        // A page of settings is as wide as those of libadwaita, and scrolls; one that is as high as its rows has their width. Above a table the rows are as wide as that.
        let page = s.stand != Stand::Task && !s.table && !s.halves && !is_text(s);
        let pages = self.side.as_ref().and_then(|side| side.pages.as_ref());
        // The search over the rows is as wide as they are.
        let form = layout::column(4);
        let body = if page && !s.rows.is_empty() {
            self.find.set_margin_bottom(layout::units(2));
            form.append(&self.find);
            let edge = layout::units(if whole { 3 } else { 2 });
            form.set_margin_top(if whole { edge } else { layout::units(4) });
            form.set_margin_bottom(if whole { 0 } else { layout::units(4) });
            form.set_margin_start(edge);
            form.set_margin_end(edge);
            self.rows.set_vexpand(true);
            layout::column(0)
        } else {
            // What is only read has the whole window.
            let read = is_read(s) && is_text(s) && s.rows.is_empty();
            let body = if pages.is_some() || read { layout::column(0) } else { layout::body() };
            body.append(&self.find);
            body
        };
        form.append(&self.form.widget);
        let form: gtk::Widget = if page && !whole { adw::Clamp::builder().child(&form).build().upcast() } else { form.upcast() };
        if let Some(pages) = pages {
            bar.set_title_widget(Some(&adw::ViewSwitcher::builder().stack(pages).policy(adw::ViewSwitcherPolicy::Wide).build()));
            body.append(pages);
        }
        body.append(&self.above);
        // What is read has its fields below it.
        let below = is_read(s) && s.table;
        let form = if whole || below {
            &form
        } else {
            self.rows.set_child(Some(&form));
            self.rows.upcast_ref()
        };
        body.append(if below { self.middle.upcast_ref() } else { form });
        body.append(if below { form } else { self.middle.upcast_ref() });
        self.middle.set_visible(false);
        view.set_content(Some(&body));
        // The space beside the last buttons is there without a text as well.
        let space = gtk::Box::builder().hexpand(true).build();
        space.append(&self.spinner);
        space.append(&self.status);
        let (first, below) = (self.first.widget.upcast_ref::<gtk::Widget>(), self.below.widget.upcast_ref());
        // Beside a list the buttons are all for what is shown.
        let beside = self.side.as_ref().is_some_and(|side| side.pages.is_none());
        let line = if beside { layout::bottom(&[space.upcast_ref()], &[first, below]) } else { layout::bottom(&[self.foot.0.upcast_ref(), first, space.upcast_ref()], &[below]) };
        if whole {
            line.set_margin_top(layout::units(2));
            [gtk::Box::set_margin_bottom, gtk::Box::set_margin_start, gtk::Box::set_margin_end].iter().for_each(|side| side(&line, layout::units(3)));
        }
        view.add_bottom_bar(&line);
        // It is there when it has something in it.
        let seen = {
            let (line, parts) = (line.downgrade(), [self.foot.0.clone().upcast::<gtk::Widget>(), self.status.clone().upcast::<gtk::Widget>(), self.spinner.clone().upcast(), self.first.widget.clone().upcast(), self.below.widget.clone().upcast()].map(|w| w.downgrade()));
            move || {
                if let Some(l) = line.upgrade() {
                    l.set_visible(parts.iter().filter_map(glib::WeakRef::upgrade).any(|w| w.get_visible()));
                }
            }
        };
        seen();
        for w in [self.foot.0.upcast_ref::<gtk::Widget>(), self.status.upcast_ref(), self.spinner.upcast_ref(), self.first.widget.upcast_ref(), self.below.widget.upcast_ref()] {
            let seen = seen.clone();
            w.connect_visible_notify(move |_| seen());
        }
        match self.side.as_ref().filter(|side| side.pages.is_none()) {
            Some(side) => side.beside(&view, s, dialog),
            None => view.upcast(),
        }
    }

    fn show(&self, s: &Rc<draw::Sheet>, stand: Stand) {
        self.title.set_title(if self.side.is_some() && !s.heading.is_empty() { &s.heading } else { &s.title });
        let (head, rows): (Vec<_>, Vec<_>) = s.rows.iter().cloned().partition(|r| s.table && r.kind == RowKind::Choice && r.title.is_empty());
        self.head.show(&head);
        let (mut foot, rows): (Vec<_>, Vec<_>) = rows.into_iter().partition(|r| is_text(s) && r.kind == RowKind::Choice);
        if let Some(r) = foot.first_mut() {
            self.foot.1.set_label(&std::mem::take(&mut r.title));
        }
        self.foot.2.show(&foot);
        self.foot.0.set_visible(!foot.is_empty());
        self.form.show(&rows);
        self.rows.set_visible(!rows.is_empty() || s.stand == Stand::Popover);
        show_if(&self.above, if self.side.is_none() && s.icon.is_empty() { &s.heading } else { "" });
        show_search(&self.find, s.find.as_ref());
        if let Some(side) = &self.side {
            side.show(s);
        }
        self.text(s, stand);
        if s.table {
            self.table.get_or_init(|| {
                let t = Table::new(s, stand);
                // The field above sums is for one of them.
                layout::class(&self.form.widget, "shellship-sum", t.widget.has_css_class("shellship-sums"));
                self.middle.append(&t.widget);
                self.middle.set_visible(true);
                t
            }).show(s);
        }
        // What is shown says itself what it is, below its name.
        let sub = stand == Stand::Reader && s.rows.is_empty() && !s.table && !s.bad;
        self.title.set_subtitle(if sub { &s.status } else { "" });
        show_if(&self.status, if sub { "" } else { &s.status });
        layout::class(&self.status, "error", s.bad);
        // While there is nothing else, it is in the middle.
        let alone = s.busy && is_read(s) && s.rows.is_empty() && !s.table && self.text.get().is_none();
        self.wait.set_visible(alone);
        if self.text.get().is_none() && self.table.get().is_none() {
            self.middle.set_visible(alone);
        }
        self.spinner.set_visible(s.busy && !alone);
        self.buttons(s, stand);
    }

    fn text(&self, s: &draw::Sheet, stand: Stand) {
        // The empty text of a table is in its status.
        if s.text.as_ref().is_none_or(String::is_empty) && !s.log && (s.table || s.empty.is_empty()) && s.picture.is_none() && self.text.get().is_none() {
            return;
        }
        let made = self.text.get_or_init(|| {
            let made = if s.picture.is_some() {
                Text::Picture(gtk::Picture::builder().content_fit(gtk::ContentFit::ScaleDown).vexpand(true).build())
            } else if stand == Stand::Question {
                Text::Words(gtk::Label::builder().wrap(true).wrap_mode(pango::WrapMode::WordChar).justify(gtk::Justification::Center).build())
            } else if !s.icon.is_empty() {
                Text::Status(adw::StatusPage::builder().icon_name(icons::sign(&s.icon).icon_name().unwrap_or_default()).vexpand(true).build())
            } else {
                Text::Page(Page::new(s))
            };
            match &made {
                Text::Words(w) => self.middle.append(w),
                Text::Page(p) => self.middle.append(&p.widget),
                Text::Picture(w) => self.middle.append(w),
                Text::Status(w) => self.middle.append(w),
            }
            self.middle.set_visible(true);
            made
        });
        let text = s.text.as_deref().unwrap_or_default();
        match made {
            Text::Words(w) => w.set_label(text),
            Text::Page(p) if s.log => {
                let (mut all, mut wrong) = (String::new(), Vec::new());
                for (n, l) in (0..s.lines.len()).filter_map(|n| s.lines.get(n)).enumerate() {
                    if n > 0 {
                        all.push('\n');
                    }
                    if l.mark == Mark::Problem {
                        wrong.push(all.len()..all.len() + l.detail.len());
                    }
                    all.push_str(&l.detail);
                }
                p.show(&all, &s.empty, &wrong);
            }
            Text::Page(p) => p.show(text, &s.empty, &[]),
            Text::Status(w) => {
                w.set_title(&glib::markup_escape_text(&s.heading));
                w.set_description(Some(&glib::markup_escape_text(text)));
            }
            Text::Picture(w) => {
                if w.file().and_then(|f| f.path()) != s.picture {
                    w.set_filename(s.picture.as_ref());
                }
            }
        }
    }

    fn buttons(&self, s: &draw::Sheet, stand: Stand) {
        let of = |all: &[Btn], f: &dyn Fn(&Btn) -> bool| all.iter().filter(|b| f(b)).cloned().collect::<Vec<_>>();
        let (start, first, below) = match stand {
            // Above a long text there are only signs.
            _ if s.beside && is_text(s) => (s.left.clone(), Vec::new(), of(&s.right, &|b| !closes(b))),
            // What is done stands at the bottom right, as in the other versions. The title bar has the button that closes it.
            Stand::Page | Stand::Choice | Stand::Reader | Stand::Task | Stand::Form => (Vec::new(), s.left.clone(), of(&s.right, &|b| !closes(b))),
            Stand::Question => (Vec::new(), Vec::new(), s.right.clone()),
            Stand::Popover => (Vec::new(), Vec::new(), s.left.clone()),
            Stand::Palette | Stand::About => return,
        };
        self.start.show(&start);
        self.first.show(&first.iter().map(worded).collect::<Vec<_>>());
        self.below.show(&below.iter().map(worded).collect::<Vec<_>>());
        if stand == Stand::Question {
            self.answers(&s.title);
        }
    }

    /// Side by side as wide as each other, or below each other, with what is done on top.
    fn answers(&self, title: &str) {
        let w = &self.below.widget;
        let wide = |w: &gtk::Widget| w.measure(gtk::Orientation::Horizontal, -1).1;
        let label = gtk::Label::builder().label(title).css_classes(["title-2"]).build();
        let room = wide(label.upcast_ref()).max(layout::chars(31));
        let mut all = Vec::new();
        let mut next = w.first_child();
        while let Some(b) = next {
            b.add_css_class("shellship-answer");
            next = b.next_sibling();
            all.push(b);
        }
        let need = all.iter().map(wide).max().unwrap_or(0) * all.len() as i32 + w.spacing() * (all.len() as i32 - 1);
        let below = need > room;
        if below && w.orientation() == gtk::Orientation::Horizontal {
            w.set_orientation(gtk::Orientation::Vertical);
        }
        if below {
            all.iter().for_each(|b| w.reorder_child_after(b, gtk::Widget::NONE));
        }
    }
}

/// A long text.
struct Page {
    widget: gtk::Overlay,
    view: gtk::TextView,
    empty: gtk::Label,
    was: RefCell<String>,
    /// It grows at its end, which is what one wants to see.
    grows: bool,
}

impl Page {
    fn new(s: &draw::Sheet) -> Page {
        let read = is_read(s);
        let edge = layout::units(1 + i32::from(read));
        let view = gtk::TextView::builder().editable(false).cursor_visible(read && !s.log).monospace(s.mono || s.log).left_margin(edge).right_margin(edge).top_margin(edge).build();
        if read {
            view.set_wrap_mode(gtk::WrapMode::WordChar);
            view.set_bottom_margin(edge);
        }
        if s.log {
            // Its lines have their places only when it has its size.
            view.connect_map(|v| {
                let v = v.clone();
                glib::idle_add_local_once(move || to_end(&v));
            });
        }
        view.buffer().tag_table().add(&gtk::TextTag::builder().name("error").build());
        let empty = gtk::Label::builder().wrap(true).justify(gtk::Justification::Center).halign(gtk::Align::Center).valign(gtk::Align::Center).css_classes(["dim-label"]).can_target(false).build();
        let widget = gtk::Overlay::builder().child(&gtk::ScrolledWindow::builder().child(&view).vexpand(true).build()).build();
        widget.add_overlay(&empty);
        Page { widget, view, empty, was: RefCell::default(), grows: s.log }
    }

    /// `wrong`: the parts of it that tell of an error.
    fn show(&self, text: &str, empty: &str, wrong: &[Range<usize>]) {
        self.empty.set_label(empty);
        self.empty.set_visible(text.is_empty());
        let was = self.was.replace(text.into());
        if was == text {
            return;
        }
        let b = self.view.buffer();
        let at_end = self.view.vadjustment().is_none_or(|a| a.value() + a.page_size() >= a.upper() - f64::from(layout::lines(2)));
        // Lines can be gone at the beginning and new at the end: the others stay, with what is selected in them.
        let first = text.split_inclusive('\n').next().and_then(|l| was.find(l)).filter(|n| text.starts_with(&was[*n..]));
        match first {
            Some(gone) => {
                b.delete(&mut b.start_iter(), &mut b.iter_at_offset(was[..gone].chars().count() as i32));
                b.insert(&mut b.end_iter(), &text[was.len() - gone..]);
            }
            None => b.set_text(text),
        }
        if let Some(tag) = b.tag_table().lookup("error").filter(|_| !wrong.is_empty()) {
            // The theme's colour, which can change.
            #[allow(deprecated)]
            let red = self.view.style_context().lookup_color("error_color");
            tag.set_foreground_rgba(red.as_ref());
            let (mut at, mut chars) = (0, 0);
            let mut to = |byte: usize| {
                chars += text[at..byte].chars().count() as i32;
                at = byte;
                b.iter_at_offset(chars)
            };
            for r in wrong {
                b.apply_tag(&tag, &to(r.start), &to(r.end));
            }
        }
        if self.grows && at_end {
            to_end(&self.view);
        }
    }
}

fn to_end(view: &gtk::TextView) {
    let b = view.buffer();
    let mark = b.create_mark(None, &b.end_iter(), false);
    view.scroll_to_mark(&mark, 0.0, false, 0.0, 0.0);
    b.delete_mark(&mark);
}

// ---- buttons ---------------------------------------------------------------------------------------------------

/// A few of them side by side.
struct Buttons {
    ctx: Rc<Ctx>,
    narrow: bool,
    widget: gtk::Box,
    shown: RefCell<Vec<Btn>>,
}

impl Buttons {
    fn new(ctx: &Rc<Ctx>, narrow: bool) -> Buttons {
        Buttons { ctx: ctx.clone(), narrow, widget: gtk::Box::builder().spacing(layout::units(1)).visible(false).build(), shown: RefCell::default() }
    }

    /// Those that only can or cannot be pressed now stay, and keep the keyboard.
    fn show(&self, all: &[Btn]) {
        let was = self.shown.replace(all.to_vec());
        if was == all {
            return;
        }
        let same = was.len() == all.len() && was.iter().zip(all).all(|(a, b)| {
            let mut a = a.clone();
            a.enabled = b.enabled;
            a == *b
        });
        if !same {
            while let Some(c) = self.widget.first_child() {
                self.widget.remove(&c);
            }
        }
        let mut next = self.widget.first_child();
        for b in all {
            let w = next.take().unwrap_or_else(|| {
                let ctx = self.ctx.clone();
                let press = move |id: &str, at| {
                    ctx.flush();
                    user::button(id, at);
                };
                if b.opens {
                    let w = self.ctx.menus.worded(b, press);
                    self.widget.append(&w);
                    return w.upcast();
                }
                let w = crate::bottom::button(b, press);
                w.set_css_classes(if b.label.is_empty() { &["image-button"] } else if self.narrow && b.kind == BtnKind::Primary { &[] } else { &["text-button"] });
                match b.kind {
                    BtnKind::Plain => {}
                    BtnKind::Primary => w.add_css_class("suggested-action"),
                    BtnKind::Danger => w.add_css_class("destructive-action"),
                }
                self.widget.append(&w);
                w.upcast()
            });
            w.set_sensitive(b.enabled);
            next = w.next_sibling().filter(|_| same);
        }
        self.widget.set_visible(!all.is_empty());
    }
}

/// Buttons in the line at the bottom of a dialog have words.
fn worded(b: &Btn) -> Btn {
    let mut b = b.clone();
    if b.label.is_empty() {
        b.label = std::mem::take(&mut b.tip);
    }
    b.icon.clear();
    b
}

// ---- the list at the side ------------------------------------------------------------------------------------------

struct Side {
    /// Two or three pages are chosen in the title bar.
    pages: Option<adw::ViewStack>,
    find: gtk::SearchEntry,
    list: gtk::ListBox,
    split: adw::NavigationSplitView,
    shown: RefCell<Vec<draw::Side>>,
    busy: Rc<Cell<bool>>,
}

impl Side {
    fn new(s: &draw::Sheet, dialog: &Frame) -> Side {
        let busy: Rc<Cell<bool>> = Rc::default();
        let all = s.side.as_deref().unwrap_or_default();
        let pages = (all.len() < 4 && s.side_find.is_none()).then(|| {
            let stack = adw::ViewStack::new();
            for (n, p) in all.iter().enumerate() {
                let icon = icons::sign(&p.icon).icon_name().unwrap_or_default();
                stack.add_titled_with_icon(&gtk::Box::default(), Some(&n.to_string()), &p.title, &icon);
            }
            let b = busy.clone();
            stack.connect_visible_child_name_notify(move |s| {
                if let Some(n) = s.visible_child_name().and_then(|n| n.parse().ok()).filter(|_| !b.get()) {
                    user::side(n);
                }
            });
            stack
        });
        let list = gtk::ListBox::builder().css_classes(["navigation-sidebar"]).activate_on_single_click(false).build();
        layout::class(&list, "shellship-tree", s.side_tree);
        let split = adw::NavigationSplitView::builder().sidebar_width_unit(adw::LengthUnit::Px).min_sidebar_width(f64::from(layout::chars(26))).max_sidebar_width(f64::from(s.side_width.max(layout::chars(32) as f32))).build();
        if let (None, Frame::Dialog(dialog)) = (&pages, dialog) {
            dialog.set_size_request(layout::chars(40), layout::lines(15));
            // The rows of a connection need a little more than those of the settings.
            let width = if s.side_tree { "max-width: 640sp" } else { "max-width: 620sp" };
            let narrow = adw::Breakpoint::new(adw::BreakpointCondition::parse(width).expect("a condition"));
            narrow.add_setter(&split, "collapsed", Some(&true.to_value()));
            dialog.add_breakpoint(narrow);
        }
        let (b, v) = (busy.clone(), split.downgrade());
        let go = move |n: i32| {
            if !b.get() {
                user::side(n as usize);
                if let Some(v) = v.upgrade() {
                    v.set_show_content(true);
                }
            }
        };
        list.connect_row_selected(move |_, r| r.into_iter().for_each(|r| go(r.index())));
        list.connect_row_activated(|_, r| if r.is_selectable() { user::side_open(r.index() as usize) } else { user::side(r.index() as usize) });
        let click = gtk::GestureClick::builder().button(0).build();
        click.connect_pressed(|g, _, x, y| {
            let Some(list) = g.widget().and_downcast::<gtk::ListBox>() else { return };
            let Some(row) = list.row_at_y(y as i32) else { return };
            match g.current_button() {
                gtk::gdk::BUTTON_SECONDARY => user::side_menu(row.index() as usize, layout::at(&list, x, y)),
                // A group: it is folded.
                gtk::gdk::BUTTON_PRIMARY if !row.is_selectable() => {
                    g.set_state(gtk::EventSequenceState::Claimed);
                    user::side(row.index() as usize);
                }
                _ => {}
            }
        });
        list.add_controller(click);
        Side { pages, find: search(user::side_find), list, split, shown: RefCell::default(), busy }
    }

    fn beside(&self, view: &adw::ToolbarView, s: &draw::Sheet, dialog: &Frame) -> gtk::Widget {
        let bar = adw::HeaderBar::builder().show_end_title_buttons(false).build();
        for (n, b) in s.side_buttons.iter().enumerate() {
            let w = gtk::Button::builder().icon_name(icons::sign(&b.icon).icon_name().unwrap_or_default()).tooltip_text(&b.tip).build();
            let id = b.id.clone();
            w.connect_clicked(move |w| user::button(&id, layout::below(w)));
            if n == 0 { bar.pack_start(&w) } else { bar.pack_end(&w) }
        }
        self.find.set_margin_start(layout::units(2));
        self.find.set_margin_end(layout::units(2));
        self.find.set_margin_top(layout::units(1));
        self.find.set_margin_bottom(layout::units(1));
        let rows = gtk::ScrolledWindow::builder().child(&self.list).hscrollbar_policy(gtk::PolicyType::Never).build();
        let list = adw::ToolbarView::builder().content(&rows).build();
        list.add_top_bar(&bar);
        list.add_top_bar(&self.find);
        self.split.set_sidebar(Some(&adw::NavigationPage::new(&list, &dialog.title())));
        self.split.set_content(Some(&adw::NavigationPage::new(view, &s.heading)));
        self.split.clone().upcast()
    }

    fn show(&self, s: &draw::Sheet) {
        let Some(all) = &s.side else { return };
        show_search(&self.find, s.side_find.as_ref());
        self.busy.set(true);
        if let Some(pages) = &self.pages {
            if let Some(n) = all.iter().position(|p| p.on) {
                pages.set_visible_child_name(&n.to_string());
            }
        } else {
            if let Some(p) = self.split.content() {
                p.set_title(&s.heading);
            }
            // Nothing is there: this says so.
            let none = matches!(&all[..], [one] if one.header && one.fold == Fold::None);
            if none {
                self.list.set_placeholder(Some(&gtk::Label::builder().label(&all[0].title).wrap(true).justify(gtk::Justification::Center).css_classes(["dim-label"]).margin_start(layout::units(2)).margin_end(layout::units(2)).margin_top(layout::units(4)).build()));
            }
            let all = if none { &[][..] } else { all };
            let was = self.shown.replace(all.to_vec());
            for (n, p) in all.iter().enumerate() {
                let same = was.get(n).cloned().is_some_and(|mut w| {
                    w.on = p.on;
                    w == *p
                });
                if !same {
                    if let Some(old) = self.list.row_at_index(n as i32) {
                        self.list.remove(&old);
                    }
                    self.list.insert(&side_row(p, s.side_tree), n as i32);
                }
            }
            while let Some(more) = self.list.row_at_index(all.len() as i32) {
                self.list.remove(&more);
            }
            let on = all.iter().position(|p| p.on).and_then(|n| self.list.row_at_index(n as i32));
            self.list.select_row(on.as_ref());
        }
        self.busy.set(false);
    }
}

fn side_row(p: &draw::Side, tree: bool) -> gtk::ListBoxRow {
    let b = layout::line(if tree { 1 } else { 2 });
    let title = gtk::Label::builder().label(&p.title).xalign(0.0).hexpand(tree).ellipsize(pango::EllipsizeMode::End).build();
    if tree {
        b.set_margin_start(layout::chars(2) * p.depth);
        layout::class(&b, "group", p.header || p.fold != Fold::None);
        match p.fold {
            Fold::None => b.append(&icons::image(&p.icon, p.colour, 16)),
            Fold::Closed => b.append(&gtk::Image::from_icon_name("pan-end-symbolic")),
            Fold::Open => b.append(&gtk::Image::from_icon_name("pan-down-symbolic")),
        }
    } else {
        b.set_margin_top(layout::units(1));
        b.set_margin_bottom(layout::units(1));
        if let Some(c) = p.colour {
            b.append(&menu::dot(c));
        }
        if !p.icon.is_empty() {
            b.append(&icons::sign(&p.icon));
        }
    }
    if p.detail.is_empty() {
        b.append(&title);
    } else {
        let text = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).valign(gtk::Align::Center).build();
        text.append(&title);
        text.append(&gtk::Label::builder().label(&p.detail).xalign(0.0).ellipsize(pango::EllipsizeMode::End).css_classes(["caption", "dim-label"]).build());
        b.append(&text);
    }
    if tree && p.fold == Fold::None && !p.header {
        let state = if !p.sign.is_empty() { "online" } else if p.connecting { "connecting" } else { "offline" };
        b.append(&gtk::Box::builder().css_classes(["status-dot", state]).valign(gtk::Align::Center).build());
        // Always there, so that the signs before it stay in line.
        let pin = icons::small("pin", 13);
        pin.add_css_class("pin");
        pin.set_opacity(if p.pinned { 1.0 } else { 0.0 });
        b.append(&pin);
    }
    let row = gtk::ListBoxRow::builder().child(&b).selectable(!p.header && p.fold == Fold::None).activatable(!p.header).build();
    row.set_tooltip_text(some(&p.tip));
    row
}

// ---- the table -----------------------------------------------------------------------------------------------------------

struct Table {
    widget: gtk::Box,
    list: Rc<List<Line>>,
    keyboard: Rc<Keeper>,
    scroll: Cell<i32>,
}

impl Table {
    /// The table looks like the list of a pane.
    fn new(s: &draw::Sheet, stand: Stand) -> Table {
        let list = List::new(|l: &Line| l.selected);
        let view = gtk::ColumnView::builder().reorderable(false).build();
        let look = if stand == Stand::Palette { Look::Found } else if s.columns.first().is_some_and(|c| c.mono) { Look::Sums } else { Look::Files };
        layout::class(&view, "large", look != Look::Files);
        for (n, c) in s.columns.iter().enumerate() {
            let (right, mono, v) = (c.right, c.mono, view.downgrade());
            let l = Rc::downgrade(&list);
            let factory = list.factory(move || cell(n, look, right, &v, &l), move |w: &gtk::Box, line, _| show_cell(w, line, n, mono));
            view.append_column(&gtk::ColumnViewColumn::builder().title(&c.title).factory(&factory).fixed_width(c.width as i32).expand(true).resizable(true).build());
        }
        if !s.heads
            && let Some(heads) = view.first_child()
        {
            heads.set_visible(false);
        }
        let class = match look {
            Look::Files => "card",
            Look::Found => "shellship-found",
            Look::Sums => "shellship-sums",
        };
        let widget = gtk::Box::builder().css_classes([class]).overflow(gtk::Overflow::Hidden).focusable(true).build();
        // The field above what is found keeps the keyboard.
        view.set_can_focus(look != Look::Found);
        let (v, to) = (view.clone(), view.clone());
        let keyboard = Keeper::new(&widget, &list.model, move || Some(v.clone().upcast()), move |at, how| to.scroll_to(at, None, how, None));
        view.set_model(Some(&list.model));
        let pressed = Rc::downgrade(&keyboard);
        list.hits(view.upcast_ref(), Hits {
            press: Box::new(move |n, ctrl, shift| {
                if let Some(k) = pressed.upgrade().filter(|k| k.view().is_some_and(|v| v.can_focus())) {
                    k.take();
                }
                n.into_iter().for_each(|n| user::line(n, ctrl, shift));
            }),
            release: Box::new(|_, _, _| {}),
            open: Box::new(user::line_open),
            menu: Box::new(user::line_menu),
            drag: None,
        });
        widget.append(&gtk::ScrolledWindow::builder().child(&view).hexpand(true).vexpand(true).min_content_height(layout::lines(8)).build());
        Table { widget, list, keyboard, scroll: Cell::default() }
    }

    fn show(&self, s: &draw::Sheet) {
        self.list.show(&s.lines);
        self.keyboard.follow(s.scroll_line as u32, s.scroll_tick != self.scroll.replace(s.scroll_tick));
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Look {
    Files,
    /// A name and where it is.
    Found,
    /// A name and what was counted from its content.
    Sums,
}

/// A box to tick and a picture in the first column, and the text, in all of them with a line for details below it.
fn cell(n: usize, look: Look, right: bool, view: &glib::WeakRef<gtk::ColumnView>, list: &std::rc::Weak<List<Line>>) -> gtk::Box {
    let (all, sums) = (layout::line(if look == Look::Files { 1 } else { 2 }), look == Look::Sums);
    if sums {
        all.set_margin_top(layout::chars(1));
        all.set_margin_bottom(layout::chars(1));
    }
    if n == 0 {
        let check = gtk::CheckButton::builder().focusable(false).valign(gtk::Align::Center).build();
        let (v, l) = (view.clone(), list.clone());
        check.connect_toggled(move |c| {
            let (Some(v), Some(l)) = (v.upgrade(), l.upgrade()) else { return };
            let middle = gtk::graphene::Point::new(c.width() as f32 / 2.0, c.height() as f32 / 2.0);
            let Some(n) = c.compute_point(&v, &middle).and_then(|p| l.at(v.upcast_ref(), p.x().into(), p.y().into())) else { return };
            // Showing another line changes the box as well.
            if l.get(n).and_then(|l| l.check).is_some_and(|on| on != c.is_active()) {
                user::line_check(n);
            }
        });
        all.append(&check);
        all.append(&gtk::Box::builder().valign(if sums { gtk::Align::Start } else { gtk::Align::Fill }).margin_top(if sums { layout::half() } else { 0 }).build());
    }
    let text = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(look != Look::Found).spacing(if sums { layout::half() } else { 0 }).build();
    let label = gtk::Label::builder().xalign(if right { 1.0 } else { 0.0 }).vexpand(true).ellipsize(pango::EllipsizeMode::Middle).build();
    text.append(&label);
    if n == 0 {
        text.append(&gtk::Label::builder().xalign(0.0).ellipsize(pango::EllipsizeMode::Middle).css_classes(["caption", "dim-label"]).build());
    }
    all.append(&text);
    all
}

fn show_cell(all: &gtk::Box, l: &Line, n: usize, mono: bool) {
    let text = all.last_child();
    let label = text.as_ref().and_then(|t| t.first_child()).and_downcast::<gtk::Label>();
    if n == 0 {
        if let Some(c) = all.first_child().and_downcast::<gtk::CheckButton>() {
            c.set_active(l.check == Some(true));
            c.set_visible(l.check.is_some());
        }
        if let Some(icon) = all.first_child().and_then(|c| c.next_sibling()).and_downcast::<gtk::Box>() {
            icon.first_child().iter().for_each(|w| icon.remove(w));
            icon.set_visible(!l.icon.is_empty());
            if !l.icon.is_empty() {
                let sums = icon.valign() == gtk::Align::Start;
                let picture = icons::image(&l.icon, l.colour, if sums { 16 } else { icons::SIZE });
                layout::class(&picture, "dim-label", sums && l.colour.is_none());
                icon.append(&picture);
            }
        }
        if let Some(d) = text.and_then(|t| t.last_child()).and_downcast::<gtk::Label>() {
            show_if(&d, &l.detail);
            layout::class(&d, "monospace", mono);
        }
    }
    if let Some(w) = label {
        w.set_label(l.cells.get(n).map_or("", String::as_str));
        w.set_tooltip_text(some(&l.tip));
        layout::class(&w, "meta", l.mark == Mark::Dim || n > 0 && l.mark == Mark::Usual);
        layout::class(&w, "error", l.mark == Mark::Problem);
        layout::class(&w, "heading", l.header);
        // Below its name is what matters.
        layout::class(&w, "monospace", mono && l.detail.is_empty());
        theme::plain(&w);
        if let Some(c) = l.colour.filter(|_| l.icon.is_empty()) {
            w.add_css_class(&theme::tint(c));
        }
    }
}
