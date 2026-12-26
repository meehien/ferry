//! What is below the panes: the panel with the transfers, and the line that is always there.

use std::cell::RefCell;

use adw::prelude::*;
use shellship_ui::draw::{self, Btn, Job, Stage, Summary};
use shellship_ui::{user, words};

use crate::{icons, layout};

/// A flat button with a picture, with words, or with both. It has less space at its sides than those of a window.
pub fn button(b: &Btn, press: impl Fn(&str, (f32, f32)) + 'static) -> gtk::Button {
    let w = gtk::Button::builder().valign(gtk::Align::Center).build();
    let mut classes = vec!["flat"];
    match (b.label.as_str(), b.icon.as_str()) {
        ("", icon) => {
            w.set_icon_name(&icons::sign(icon).icon_name().unwrap_or_default());
            classes.push("circular");
        }
        (label, "") => w.set_label(label),
        (label, icon) => w.set_child(Some(&adw::ButtonContent::builder().icon_name(icons::sign(icon).icon_name().unwrap_or_default()).label(label).build())),
    }
    // In place of those that GTK gives it.
    w.set_css_classes(&classes);
    w.set_tooltip_text(Some(b.tip.as_str()).filter(|t| !t.is_empty()));
    w.set_sensitive(b.enabled);
    let id = b.id.clone();
    w.connect_clicked(move |w| press(&id, layout::below(w)));
    w
}

/// Put these in place of what is there.
pub fn fill<W: IsA<gtk::Widget>>(b: &gtk::Box, all: impl Iterator<Item = W>) {
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
    all.for_each(|w| b.append(&w));
}

/// A line of the transfers with the parts that change while it runs.
struct Row {
    widget: gtk::ListBoxRow,
    status: gtk::Label,
    bar: gtk::ProgressBar,
    job: Job,
}

pub struct Panel {
    pub widget: gtk::Revealer,
    title: gtk::Label,
    then: (gtk::Label, gtk::DropDown),
    buttons: gtk::Box,
    pages: gtk::Stack,
    list: gtk::ListBox,
    rows: RefCell<Vec<Row>>,
    about: gtk::Label,
    foot: gtk::Label,
    empty: gtk::Label,
    shown: RefCell<Option<draw::Bottom>>,
}

impl Panel {
    pub fn new() -> Panel {
        let head = gtk::Box::builder().spacing(layout::units(1)).css_classes(["transfers-head"]).build();
        let (title, buttons) = (gtk::Label::builder().xalign(0.0).css_classes(["title"]).build(), layout::line(1));
        let about = gtk::Label::builder().xalign(0.0).css_classes(["meta"]).build();
        let left = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).build();
        left.append(&title);
        left.append(&about);
        head.append(&left);
        let then = (gtk::Label::builder().css_classes(["meta"]).valign(gtk::Align::Center).build(), gtk::DropDown::builder().valign(gtk::Align::Center).css_classes(["flat"]).build());
        then.1.connect_selected_notify(|d| user::then(d.selected() as usize));
        head.append(&then.0);
        head.append(&then.1);
        head.append(&buttons);
        let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["transfers"]).build();
        let jobs = gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).max_content_height(layout::lines(18)).build();
        let space = layout::units(3);
        let empty = gtk::Label::builder().wrap(true).css_classes(["meta"]).margin_top(space).margin_bottom(space).build();
        let pages = gtk::Stack::builder().vhomogeneous(false).build();
        pages.add_named(&jobs, Some("jobs"));
        pages.add_named(&empty, Some("empty"));
        let all = gtk::Box::builder().orientation(gtk::Orientation::Vertical).css_classes(["shellship-transfers"]).build();
        all.append(&head);
        all.append(&pages);
        let foot = gtk::Label::builder().xalign(0.0).css_classes(["meta", "transfers-foot"]).build();
        all.append(&foot);
        let widget = gtk::Revealer::builder().transition_type(gtk::RevealerTransitionType::SlideUp).transition_duration(180).child(&all).build();
        Panel { widget, title, then, buttons, pages, list, rows: RefCell::default(), about, foot, empty, shown: RefCell::default() }
    }

    pub fn show(&self, b: &draw::Bottom) {
        let was = self.shown.replace(Some(b.clone()));
        let was = was.as_ref();
        self.title.set_label(b.panels.first().map_or("", |p| &p.title));
        if was.is_none_or(|w| w.then != b.then) {
            self.then(b.then.as_ref(), was.and_then(|w| w.then.as_ref()));
        }
        if was.is_none_or(|w| w.panel_buttons != b.panel_buttons) {
            fill(&self.buttons, b.panel_buttons.iter().map(|b| button(b, user::panel_button)));
        }
        self.jobs(&b.jobs);
        for (w, text) in [(&self.about, &b.about), (&self.foot, &b.foot)] {
            w.set_label(text);
            w.set_visible(!text.is_empty());
        }
        self.empty.set_label(&b.panel_empty);
        self.pages.set_visible_child_name(if b.panel_empty.is_empty() { "jobs" } else { "empty" });
    }

    fn then(&self, now: Option<&draw::Then>, was: Option<&draw::Then>) {
        let (label, choice) = &self.then;
        label.set_visible(now.is_some());
        choice.set_visible(now.is_some());
        let Some(now) = now else { return };
        label.set_label(&now.label);
        choice.set_tooltip_text(Some(&now.tip));
        if was.is_none_or(|w| w.choices != now.choices) {
            let all: Vec<&str> = now.choices.iter().map(String::as_str).collect();
            choice.set_model(Some(&gtk::StringList::new(&all)));
        }
        choice.set_selected(now.chosen as u32);
    }

    fn jobs(&self, all: &[Job]) {
        let mut rows = self.rows.borrow_mut();
        for (n, j) in all.iter().enumerate() {
            match rows.get_mut(n) {
                Some(r) if form(&r.job) == form(j) => {
                    if r.job != *j {
                        progress(r, j);
                    }
                    r.job = j.clone();
                }
                was => {
                    let new = row(n, j);
                    if let Some(r) = was {
                        self.list.remove(&r.widget);
                        self.list.insert(&new.widget, n as i32);
                        *r = new;
                    } else {
                        self.list.append(&new.widget);
                        rows.push(new);
                    }
                }
            }
        }
        rows.drain(all.len()..).for_each(|r| self.list.remove(&r.widget));
    }
}

/// The parts of a row that do not change while its transfer runs.
fn form(j: &Job) -> impl PartialEq + '_ {
    (&j.title, &j.route, j.stage, j.bar, &j.buttons)
}

fn row(n: usize, j: &Job) -> Row {
    let all = layout::line(2);
    let icon = icons::sign(&j.icon);
    icon.set_valign(gtk::Align::Start);
    icon.set_margin_top(layout::half());
    icon.add_css_class("state-icon");
    all.append(&icon);
    let column = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).spacing(layout::half()).build();
    column.append(&gtk::Label::builder().label(&j.title).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::Middle).css_classes(["name"]).build());
    column.append(&gtk::Label::builder().label(&j.route).visible(!j.route.is_empty()).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::Middle).css_classes(["meta"]).build());
    let bar = gtk::ProgressBar::builder().margin_top(layout::half()).visible(j.bar).build();
    column.append(&bar);
    let status = gtk::Label::builder().xalign(0.0).margin_top(layout::half()).wrap(true).selectable(j.bad).css_classes(["meta", "status"]).build();
    column.append(&status);
    all.append(&column);
    for b in &j.buttons {
        all.append(&button(b, move |id, at| user::job(n, id, at)));
    }
    let stage = match j.stage {
        Stage::Waiting => "waiting",
        Stage::Running => "running",
        Stage::Paused => "paused",
        Stage::Done => "done",
        Stage::Failed => "failed",
        Stage::Stopped => "stopped",
    };
    let widget = gtk::ListBoxRow::builder().child(&all).activatable(false).css_classes([stage]).build();
    let r = Row { widget, status, bar, job: j.clone() };
    progress(&r, j);
    r
}

fn progress(r: &Row, j: &Job) {
    r.status.set_label(&j.status);
    if j.busy { r.bar.pulse() } else { r.bar.set_fraction(f64::from(j.fraction)) }
}

/// The line under the panes: what runs, or that nothing does.
pub struct Summed {
    pub widget: gtk::Box,
    icon: gtk::Image,
    spinner: adw::Spinner,
    what: gtk::Label,
    bar: gtk::ProgressBar,
    status: gtk::Label,
    queue: gtk::Label,
    pause: gtk::Button,
    kept: gtk::Button,
}

impl Summed {
    pub fn new() -> Summed {
        let widget = gtk::Box::builder().spacing(layout::units(2)).css_classes(["activitybar"]).build();
        let icon = gtk::Image::builder().css_classes(["dim-label"]).build();
        let spinner = adw::Spinner::builder().width_request(layout::lines(1)).height_request(layout::lines(1)).visible(false).build();
        let what = gtk::Label::builder().ellipsize(gtk::pango::EllipsizeMode::Middle).css_classes(["meta"]).build();
        let bar = gtk::ProgressBar::builder().valign(gtk::Align::Center).width_request(layout::chars(26)).visible(false).build();
        let status = gtk::Label::builder().ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["meta"]).build();
        let queue = gtk::Label::builder().css_classes(["meta"]).build();
        let pause = gtk::Button::builder().css_classes(["flat"]).visible(false).build();
        pause.connect_clicked(|b| user::panel_button("pause", layout::below(b)));
        let kept = gtk::Button::builder().visible(false).tooltip_text(words::SAVED).css_classes(["flat", "meta"]).build();
        kept.connect_clicked(|_| user::run("saved"));
        let list = gtk::ToggleButton::builder().icon_name("shellship-activities-symbolic").action_name("win.show-transfers").tooltip_text(shellship_ui::menu::tip(words::TRANSFERS, "show-transfers")).css_classes(["flat"]).build();
        for w in [icon.upcast_ref::<gtk::Widget>(), spinner.upcast_ref(), what.upcast_ref(), bar.upcast_ref(), status.upcast_ref()] {
            widget.append(w);
        }
        widget.append(&gtk::Box::builder().hexpand(true).build());
        widget.append(&kept);
        widget.append(&queue);
        widget.append(&pause);
        widget.append(&list);
        let click = gtk::GestureClick::builder().button(gtk::gdk::BUTTON_SECONDARY).build();
        click.connect_pressed(|g, _, x, y| {
            g.set_state(gtk::EventSequenceState::Claimed);
            if let Some(w) = g.widget() {
                user::status_menu(layout::at(&w, x, y));
            }
        });
        widget.add_controller(click);
        Summed { widget, icon, spinner, what, bar, status, queue, pause, kept }
    }

    pub fn show(&self, s: &Summary) {
        self.what.set_label(&s.summary);
        let active = s.pause.is_some();
        layout::class(&self.what, "what", active);
        layout::class(&self.what, "meta", !active);
        self.icon.set_visible(!active);
        self.icon.set_icon_name(icons::sign(&s.icon).icon_name().as_deref());
        self.spinner.set_visible(s.busy);
        self.bar.set_visible(active);
        match s.summary_part {
            Some(part) => self.bar.set_fraction(f64::from(part)),
            None => self.bar.pulse(),
        }
        self.status.set_label(&s.status);
        self.queue.set_label(&s.queue);
        self.pause.set_visible(active);
        if let Some(b) = &s.pause {
            self.pause.set_icon_name(&icons::sign(&b.icon).icon_name().unwrap_or_default());
            self.pause.set_tooltip_text(Some(&b.tip));
        }
        self.kept.set_visible(!s.keeping.is_empty());
        self.kept.set_label(&s.keeping);
        layout::class(&self.kept, "error", s.keeping_bad);
        self.widget.set_visible(s.shown);
    }
}
