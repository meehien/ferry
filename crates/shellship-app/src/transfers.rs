//! The transfers panel (Ctrl+Shift+T) and the activity bar: every queued,
//! running, paused, finished and failed job, with start/pause/resume/stop/
//! retry per item. Both follow the job queue (jobs.rs).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;

use shellship_model::afterwards::{self, Then};
use shellship_model::settings::{self, Change};
use gtk::{gio, glib};

use crate::layout;
use crate::jobs::{self, Job, Op, State, fraction, status};

/// The transfers panel, docked above the activity bar across the full window
/// width; win.show-transfers slides it in and out.
pub fn dock() -> gtk::Revealer {
    gtk::Revealer::builder().transition_type(gtk::RevealerTransitionType::SlideUp).transition_duration(180).child(&panel()).build()
}

fn text_button(icon: &str, label: &str) -> gtk::Button {
    let b = gtk::Button::builder().css_classes(["flat"]).build();
    b.set_child(Some(&adw::ButtonContent::builder().icon_name(icon).label(label).build()));
    b
}

fn small_button(icon: &str, tooltip: &str) -> gtk::Button {
    gtk::Button::builder().icon_name(icon).tooltip_text(tooltip).valign(gtk::Align::Center).css_classes(["flat", "circular"]).build()
}


struct Row {
    row: gtk::ListBoxRow,
    progress: gtk::ProgressBar,
    status: gtk::Label,
    state: State,
    waits: bool,
}

fn state_class(s: &State) -> &'static str {
    match s {
        State::Running => "running",
        State::Paused => "paused",
        State::Queued => "queued",
        State::Done => "done",
        State::Failed(_) => "failed",
        State::Stopped => "stopped",
    }
}

fn build_row(job: &Rc<Job>) -> Row {
    let state = job.state.borrow().clone();
    let icon = match &state {
        State::Done => "shellship-done-symbolic",
        State::Failed(_) => "shellship-failed-symbolic",
        State::Stopped => "process-stop-symbolic",
        _ => job.icon(),
    };
    let top = layout::line(2);
    top.append(&gtk::Image::builder().icon_name(icon).pixel_size(16).valign(gtk::Align::Start).margin_top(layout::half()).css_classes(["state-icon"]).build());
    let text = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).spacing(layout::half()).build();
    text.append(&gtk::Label::builder().label(format!("{}{}", job.verb(), job.title())).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::Middle).css_classes(["name"]).build());
    text.append(&gtk::Label::builder().label(job.route()).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::Middle).css_classes(["meta"]).build());
    let progress = gtk::ProgressBar::builder().margin_top(layout::half()).build();
    let status = gtk::Label::builder().xalign(0.0).margin_top(layout::half()).wrap(true).css_classes(["meta", "status"]).build();
    status.set_selectable(matches!(state, State::Failed(_)));
    let waits = job.waits();
    if matches!(state, State::Running | State::Paused) && !waits {
        text.append(&progress);
    }
    text.append(&status);
    top.append(&text);

    let add = |icon: &str, tip: &str, f: fn(&Rc<Job>)| {
        let b = small_button(icon, tip);
        let j = job.clone();
        b.connect_clicked(move |_| f(&j));
        top.append(&b);
    };
    let more = || top.append(&more_button(job));
    match &state {
        State::Running => {
            if job.can_pause() {
                add("media-playback-pause-symbolic", "Pause", |j| jobs::pause(j));
            }
            if !jobs::menu(job).is_empty() {
                more();
            }
            add("process-stop-symbolic", "Stop", |j| jobs::stop(j));
        }
        State::Paused if !waits => {
            add("media-playback-start-symbolic", "Resume", |j| jobs::resume(j));
            more();
            add("process-stop-symbolic", "Stop", |j| jobs::stop(j));
        }
        State::Queued | State::Paused => {
            if state == State::Queued {
                add("media-playback-start-symbolic", "Start now", jobs::start_now);
                add("media-playback-pause-symbolic", "Pause", |j| jobs::pause(j));
            } else {
                add("media-playback-start-symbolic", "Resume", |j| jobs::resume(j));
            }
            more();
            add("window-close-symbolic", "Remove from the queue", |j| jobs::remove(j));
        }
        State::Done => add("window-close-symbolic", "Remove from the list", |j| jobs::remove(j)),
        State::Failed(_) | State::Stopped => {
            if job.errors.borrow().len() > 1 {
                let b = small_button("view-list-symbolic", "Show all errors");
                let j = job.clone();
                b.connect_clicked(move |b| crate::info::show_errors(&j.errors.borrow(), b.root().as_ref()));
                top.append(&b);
            }
            add("view-refresh-symbolic", "Retry", jobs::retry);
            add("window-close-symbolic", "Remove from the list", |j| jobs::remove(j));
        }
    }
    let row = gtk::ListBoxRow::builder().child(&top).activatable(false).css_classes([state_class(&state)]).build();
    let r = Row { row, progress, status, state, waits };
    update_row(&r, job);
    r
}

/// The order in the queue, and the speed limit.
fn more_button(job: &Rc<Job>) -> gtk::MenuButton {
    let b = gtk::MenuButton::builder().icon_name("view-more-symbolic").tooltip_text("Order and Speed").valign(gtk::Align::Center).css_classes(["flat", "circular"]).build();
    crate::layout::quiet(&b);
    let group = gio::SimpleActionGroup::new();
    b.insert_action_group("job", Some(&group));
    let j = job.clone();
    // What is possible depends on the queue at that moment.
    b.set_create_popup_func(move |b| {
        let (menu, limits) = (gio::Menu::new(), gio::Menu::new());
        let act = gio::SimpleAction::new("act", Some(glib::VariantTy::STRING));
        let k = j.clone();
        act.connect_activate(move |_, v| jobs::act(&k, v.and_then(|v| v.str()).unwrap_or_default()));
        group.add_action(&act);
        for e in jobs::menu(&j) {
            match e.chosen {
                None => {
                    let item = gio::MenuItem::new(Some(&e.label), None);
                    item.set_action_and_target_value(Some("job.act"), Some(&e.id.to_variant()));
                    menu.append_item(&item);
                }
                Some(chosen) => {
                    if chosen {
                        let limit = gio::SimpleAction::new_stateful("limit", Some(glib::VariantTy::STRING), &e.id.to_variant());
                        let k = j.clone();
                        limit.connect_activate(move |a, v| {
                            if let Some(v) = v {
                                a.set_state(v);
                                jobs::act(&k, v.str().unwrap_or_default());
                            }
                        });
                        group.add_action(&limit);
                    }
                    let item = gio::MenuItem::new(Some(&e.label), None);
                    item.set_action_and_target_value(Some("job.limit"), Some(&e.id.to_variant()));
                    limits.append_item(&item);
                }
            }
        }
        if limits.n_items() > 0 {
            menu.append_submenu(Some("Speed Limit"), &limits);
        }
        b.set_popover(Some(&gtk::PopoverMenu::from_model(Some(&menu))));
    });
    b
}

fn update_row(r: &Row, job: &Job) {
    r.status.set_label(&status(job));
    match fraction(job) {
        Some(f) => r.progress.set_fraction(f),
        None => r.progress.pulse(),
    }
}

fn toggle_all() {
    if jobs::jobs().iter().any(|j| *j.state.borrow() == State::Running) {
        jobs::pause_all();
    } else {
        jobs::resume_all();
    }
}

fn panel() -> gtk::Box {
    let head = gtk::Box::builder().spacing(layout::units(1)).css_classes(["transfers-head"]).build();
    let titles = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).build();
    titles.append(&gtk::Label::builder().label("Transfers").xalign(0.0).css_classes(["title"]).build());
    let summary = gtk::Label::builder().xalign(0.0).css_classes(["meta"]).build();
    titles.append(&summary);
    head.append(&titles);
    let pause_all = text_button("media-playback-pause-symbolic", "Pause All");
    pause_all.connect_clicked(|_| toggle_all());
    let clear = text_button("edit-clear-all-symbolic", "Clear Finished");
    clear.connect_clicked(|_| jobs::clear_finished());
    let log = text_button("shellship-log-symbolic", "Log");
    crate::actions::tooltip(&log, "Log", "show-log");
    log.set_action_name(Some("win.show-log"));
    head.append(&gtk::Label::builder().label("When all are done").css_classes(["meta"]).valign(gtk::Align::Center).build());
    let labels = || gtk::StringList::new(&Then::ALL.map(Then::label));
    let then = gtk::DropDown::builder().model(&labels()).valign(gtk::Align::Center).tooltip_text("For this time only").css_classes(["flat"]).build();
    then.connect_selected_notify(|d| {
        if let Some(t) = Then::ALL.get(d.selected() as usize) {
            afterwards::choose(*t);
        }
    });
    let weak = then.downgrade();
    crate::settings::listen(move |change| {
        let Some(d) = weak.upgrade() else { return false };
        if change == crate::settings::Change::Transfers {
            let at = d.selected();
            d.set_model(Some(&labels()));
            d.set_selected(at);
        }
        true
    });
    head.append(&then);
    head.append(&log);
    head.append(&pause_all);
    head.append(&clear);

    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["transfers"]).build();
    let foot = gtk::Label::builder().xalign(0.0).css_classes(["meta", "transfers-foot"]).build();

    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).css_classes(["shellship-transfers"]).build();
    b.append(&head);
    b.append(&gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).max_content_height(layout::lines(18)).build());
    b.append(&foot);

    // Rows by job id: rebuilt when the jobs or their states change, updated in place otherwise.
    let rows: Rc<RefCell<HashMap<u64, Row>>> = Rc::default();
    let order: RefCell<Vec<u64>> = RefCell::default();
    let then_w = then.downgrade();
    let (list_w, summary_w, foot_w, pause_w) = (list.downgrade(), summary.downgrade(), foot.downgrade(), pause_all.downgrade());
    let refresh = move || -> bool {
        let (Some(list), Some(summary), Some(foot), Some(pause_all)) = (list_w.upgrade(), summary_w.upgrade(), foot_w.upgrade(), pause_w.upgrade()) else { return false };
        // It is over after one time.
        if let (Some(d), Some(now)) = (then_w.upgrade(), Then::ALL.iter().position(|t| *t == afterwards::next()))
            && d.selected() != now as u32
        {
            d.set_selected(now as u32);
        }
        let all = jobs::shown();
        let mut rows = rows.borrow_mut();
        let ids: Vec<u64> = all.iter().map(|j| j.id).collect();
        let rebuild = *order.borrow() != ids || rows.is_empty() || all.iter().any(|j| rows.get(&j.id).is_none_or(|r| r.state != *j.state.borrow() || r.waits != j.waits()));
        if rebuild {
            *order.borrow_mut() = ids;
            while let Some(c) = list.first_child() {
                list.remove(&c);
            }
            rows.clear();
            if all.is_empty() {
                let empty = gtk::Label::builder()
                    .label("No transfers yet")
                    .wrap(true)
                    .css_classes(["meta"])
                    .margin_top(layout::units(3))
                    .margin_bottom(layout::units(3))
                    .build();
                list.append(&gtk::ListBoxRow::builder().child(&empty).activatable(false).build());
            }
            for j in &all {
                let r = build_row(j);
                list.append(&r.row);
                rows.insert(j.id, r);
            }
        } else {
            for j in &all {
                if let Some(r) = rows.get(&j.id) {
                    update_row(r, j);
                }
            }
        }
        let count = |f: fn(&State) -> bool| all.iter().filter(|j| f(&j.state.borrow())).count();
        let (running, paused, waiting, failed) = (
            count(|s| *s == State::Running),
            count(|s| *s == State::Paused),
            count(|s| *s == State::Queued),
            count(|s| matches!(s, State::Failed(_))),
        );
        summary.set_label(&if all.is_empty() { "Nothing running".into() } else { format!("{running} running · {paused} paused · {waiting} waiting · {failed} failed") });
        if let Some(c) = pause_all.child().and_downcast::<adw::ButtonContent>() {
            let resume = running == 0 && paused > 0;
            c.set_label(if resume { "Resume All" } else { "Pause All" });
            c.set_icon_name(if resume { "media-playback-start-symbolic" } else { "media-playback-pause-symbolic" });
        }
        let s = crate::settings::get();
        foot.set_label(&format!(
            "{} transfer{} at a time · retry dropped connections {} times · folders by {}",
            s.transfers_at_once,
            if s.transfers_at_once == 1 { "" } else { "s" },
            s.transfer_retries,
            if s.tar_folders { "tar stream" } else { "SFTP" }
        ));
        true
    };
    refresh();
    jobs::listen(refresh);
    b
}

/// The bar under the panes: the running transfer, or the last result.
pub fn activity_bar() -> gtk::Box {
    let b = gtk::Box::builder().spacing(layout::units(2)).css_classes(["activitybar"]).build();
    let icon = gtk::Image::builder().icon_name("shellship-done-symbolic").css_classes(["dim-label"]).build();
    let spinner = adw::Spinner::builder().width_request(layout::lines(1)).height_request(layout::lines(1)).visible(false).build();
    let what = gtk::Label::builder().label("No transfers").ellipsize(gtk::pango::EllipsizeMode::Middle).css_classes(["meta"]).build();
    let progress = gtk::ProgressBar::builder().valign(gtk::Align::Center).width_request(layout::chars(26)).visible(false).build();
    let meta = gtk::Label::builder().ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["meta"]).build();
    let queued = gtk::Label::builder().css_classes(["meta"]).build();
    let pause = gtk::Button::builder().icon_name("media-playback-pause-symbolic").tooltip_text("Pause or resume all transfers").css_classes(["flat"]).visible(false).build();
    pause.connect_clicked(|_| toggle_all());
    b.append(&icon);
    b.append(&spinner);
    b.append(&what);
    b.append(&progress);
    b.append(&meta);
    b.append(&gtk::Box::builder().hexpand(true).build());
    let kept = gtk::Button::builder().action_name("win.saved").css_classes(["flat", "meta"]).visible(false).build();
    b.append(&kept);
    b.append(&queued);
    b.append(&pause);
    let list = gtk::ToggleButton::builder().icon_name("shellship-activities-symbolic").action_name("win.show-transfers").css_classes(["flat"]).build();
    crate::actions::tooltip(&list, "Transfers", "show-transfers");
    b.append(&list);
    crate::menus::on_status_bar(&b);

    let weak = b.downgrade();
    let update = move || -> bool {
        let Some(b) = weak.upgrade() else { return false };
        let (text, wrong) = shellship_model::keeping::summary();
        kept.set_visible(!text.is_empty());
        kept.set_label(&text);
        if wrong { kept.add_css_class("error") } else { kept.remove_css_class("error") }
        let all = jobs::shown();
        let active: Vec<_> = all.iter().filter(|j| matches!(*j.state.borrow(), State::Running | State::Paused)).collect();
        let waiting = all.iter().filter(|j| *j.state.borrow() == State::Queued).count();
        let failed = all.iter().filter(|j| matches!(*j.state.borrow(), State::Failed(_))).count();
        queued.set_label(&match (waiting, failed) {
            (0, 0) => String::new(),
            (w, 0) => format!("{w} queued"),
            (0, f) => format!("{f} failed"),
            (w, f) => format!("{w} queued · {f} failed"),
        });
        pause.set_visible(!active.is_empty());
        // Hidden by the user it still shows what runs and what went wrong.
        b.set_visible(settings::get().status_bar || !active.is_empty() || waiting + failed > 0 || !text.is_empty());
        match active.first() {
            Some(j) => {
                let running = *j.state.borrow() == State::Running;
                icon.set_visible(false);
                spinner.set_visible(running);
                let verb = match j.op {
                    Op::Delete => "Deleting",
                    Op::Move => "Moving",
                    Op::Copy => "Copying",
                    Op::Properties => "Changing permissions of",
                    Op::Compress => "Compressing",
                    Op::Extract => "Extracting",
                };
                what.set_label(&format!("{verb} {}", j.title()));
                what.remove_css_class("meta");
                what.add_css_class("what");
                progress.set_visible(true);
                pause.set_icon_name(if active.iter().any(|j| *j.state.borrow() == State::Running) { "media-playback-pause-symbolic" } else { "media-playback-start-symbolic" });
                match fraction(j).or(j.waits().then_some(0.0)) {
                    Some(f) => progress.set_fraction(f),
                    None => progress.pulse(),
                }
                let more = if active.len() > 1 { format!("  ·  {} more", active.len() - 1) } else { String::new() };
                meta.set_label(&format!("{}{more}", status(j)));
            }
            None => {
                icon.set_visible(true);
                spinner.set_visible(false);
                progress.set_visible(false);
                what.remove_css_class("what");
                what.add_css_class("meta");
                let last = all.iter().find(|j| j.state.borrow().finished());
                let failed = last.is_some_and(|j| matches!(*j.state.borrow(), State::Failed(_)));
                icon.set_icon_name(Some(if failed { "shellship-failed-symbolic" } else { "shellship-done-symbolic" }));
                what.set_label(&match last {
                    Some(j) => format!("{} · {}", j.title(), status(j)),
                    None => "No transfers".into(),
                });
                meta.set_label("");
            }
        }
        true
    };
    update();
    let update = std::rc::Rc::new(update);
    let u = update.clone();
    jobs::listen(move || u());
    settings::listen(move |change| if change == Change::Layout { update() } else { true });
    b
}
