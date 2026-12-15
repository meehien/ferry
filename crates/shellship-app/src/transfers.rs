//! The transfers panel (Ctrl+Shift+T) and the activity bar: every queued,
//! running, paused, finished and failed job, with start/pause/resume/stop/
//! retry per item. Both follow the job queue (jobs.rs).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;

use crate::fmt;
use crate::jobs::{self, Job, Op, State};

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

fn duration(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// The status line of a job.
pub fn status(job: &Job) -> String {
    let bytes = job.bytes();
    let files = job.files();
    let amount = match job.total.get() {
        Some(t) if t > 0 => format!("{} of {}", fmt::human_size(bytes.min(t)), fmt::human_size(t)),
        _ if job.op == Op::Delete => format!("{files} deleted"),
        _ => fmt::human_size(bytes),
    };
    match &*job.state.borrow() {
        State::Queued if job.attempts.get() > 0 => format!("Waiting to retry (attempt {} failed)", job.attempts.get()),
        State::Queued => "Waiting".into(),
        State::Running => {
            if job.total.get().is_none() && bytes == 0 && job.op != Op::Delete {
                return "Preparing…".into();
            }
            let mut s = amount;
            let speed = job.speed.get();
            if speed > 1.0 && job.op != Op::Delete {
                s.push_str(&format!(" · {}/s", fmt::human_size(speed as u64)));
                if let Some(t) = job.total.get() {
                    s.push_str(&format!(" · {} left", duration(t.saturating_sub(bytes) as f64 / speed)));
                }
            }
            if files > 1 {
                s.push_str(&format!(" · {files} files"));
            }
            s
        }
        State::Paused => format!("Paused · {amount}"),
        State::Done => {
            let took = match (job.started.get(), job.finished.get()) {
                (Some(a), Some(b)) => format!(" in {}", duration(b.duration_since(a).as_secs_f64())),
                _ => String::new(),
            };
            let what = if job.op == Op::Delete { format!("{files} deleted") } else { fmt::human_size(bytes) };
            format!("Done · {what}{took}")
        }
        State::Failed(e) => format!("Failed: {e}"),
        State::Stopped => "Stopped".into(),
    }
}

fn fraction(job: &Job) -> Option<f64> {
    let t = job.total.get()?;
    (t > 0).then(|| (job.bytes() as f64 / t as f64).min(1.0))
}

struct Row {
    row: gtk::ListBoxRow,
    progress: gtk::ProgressBar,
    status: gtk::Label,
    state: State,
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
    let top = gtk::Box::builder().spacing(10).build();
    top.append(&gtk::Image::builder().icon_name(icon).pixel_size(16).valign(gtk::Align::Start).margin_top(2).css_classes(["state-icon"]).build());
    let text = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).spacing(1).build();
    let verb = match job.op {
        Op::Copy => "",
        Op::Move => "Move · ",
        Op::Delete => "Delete · ",
    };
    text.append(&gtk::Label::builder().label(format!("{verb}{}", job.title())).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::Middle).css_classes(["name"]).build());
    text.append(&gtk::Label::builder().label(job.route()).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::Middle).css_classes(["meta"]).build());
    let progress = gtk::ProgressBar::builder().margin_top(5).build();
    let status = gtk::Label::builder().xalign(0.0).margin_top(3).wrap(true).css_classes(["meta", "status"]).build();
    status.set_selectable(matches!(state, State::Failed(_)));
    if matches!(state, State::Running | State::Paused) {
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
    match &state {
        State::Running => {
            add("media-playback-pause-symbolic", "Pause", |j| jobs::pause(j));
            add("process-stop-symbolic", "Stop", |j| jobs::stop(j));
        }
        State::Paused => {
            add("media-playback-start-symbolic", "Resume", |j| jobs::resume(j));
            add("process-stop-symbolic", "Stop", |j| jobs::stop(j));
        }
        State::Queued => {
            add("media-playback-start-symbolic", "Start now", jobs::start_now);
            add("window-close-symbolic", "Remove from the queue", |j| {
                jobs::stop(j);
                jobs::remove(j);
            });
        }
        State::Done => add("window-close-symbolic", "Remove from the list", |j| jobs::remove(j)),
        State::Failed(_) | State::Stopped => {
            add("view-refresh-symbolic", "Retry", jobs::retry);
            add("window-close-symbolic", "Remove from the list", |j| jobs::remove(j));
        }
    }
    let row = gtk::ListBoxRow::builder().child(&top).activatable(false).css_classes([state_class(&state)]).build();
    let r = Row { row, progress, status, state };
    update_row(&r, job);
    r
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
    let head = gtk::Box::builder().spacing(8).css_classes(["transfers-head"]).build();
    let titles = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).build();
    titles.append(&gtk::Label::builder().label("Transfers").xalign(0.0).css_classes(["title"]).build());
    let summary = gtk::Label::builder().xalign(0.0).css_classes(["meta"]).build();
    titles.append(&summary);
    head.append(&titles);
    let pause_all = text_button("media-playback-pause-symbolic", "Pause All");
    pause_all.connect_clicked(|_| toggle_all());
    let clear = text_button("edit-clear-all-symbolic", "Clear Finished");
    clear.connect_clicked(|_| jobs::clear_finished());
    head.append(&pause_all);
    head.append(&clear);

    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["transfers"]).build();
    let foot = gtk::Label::builder().xalign(0.0).css_classes(["meta", "transfers-foot"]).build();

    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).css_classes(["shellship-transfers"]).build();
    b.append(&head);
    b.append(&gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).max_content_height(330).build());
    b.append(&foot);

    // Rows by job id: rebuilt when the jobs or their states change, updated in place otherwise.
    let rows: Rc<RefCell<HashMap<u64, Row>>> = Rc::default();
    let (list_w, summary_w, foot_w, pause_w) = (list.downgrade(), summary.downgrade(), foot.downgrade(), pause_all.downgrade());
    let refresh = move || -> bool {
        let (Some(list), Some(summary), Some(foot), Some(pause_all)) = (list_w.upgrade(), summary_w.upgrade(), foot_w.upgrade(), pause_w.upgrade()) else { return false };
        let all = jobs::jobs();
        let mut rows = rows.borrow_mut();
        let rebuild = rows.len() != all.len() || all.iter().any(|j| rows.get(&j.id).is_none_or(|r| r.state != *j.state.borrow()));
        if rebuild {
            while let Some(c) = list.first_child() {
                list.remove(&c);
            }
            rows.clear();
            if all.is_empty() {
                let empty = gtk::Label::builder()
                    .label("No transfers yet. Copy (F5) or move (F6) the selection to the other pane, or drag files between the panes.")
                    .wrap(true)
                    .css_classes(["meta"])
                    .margin_top(18)
                    .margin_bottom(18)
                    .build();
                list.append(&gtk::ListBoxRow::builder().child(&empty).activatable(false).build());
            }
            // Newest first.
            for j in all.iter().rev() {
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
    let b = gtk::Box::builder().spacing(10).css_classes(["activitybar"]).build();
    let icon = gtk::Image::builder().icon_name("shellship-done-symbolic").css_classes(["dim-label"]).build();
    let spinner = adw::Spinner::builder().width_request(16).height_request(16).visible(false).build();
    let what = gtk::Label::builder().label("No transfers").ellipsize(gtk::pango::EllipsizeMode::Middle).css_classes(["meta"]).build();
    let progress = gtk::ProgressBar::builder().valign(gtk::Align::Center).width_request(220).visible(false).build();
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
    b.append(&queued);
    b.append(&pause);
    b.append(&gtk::ToggleButton::builder().icon_name("shellship-activities-symbolic").tooltip_text("Transfers (Ctrl+Shift+T)").action_name("win.show-transfers").css_classes(["flat"]).build());

    let weak = b.downgrade();
    let update = move || -> bool {
        if weak.upgrade().is_none() {
            return false;
        }
        let all = jobs::jobs();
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
        match active.first() {
            Some(j) => {
                let running = *j.state.borrow() == State::Running;
                icon.set_visible(false);
                spinner.set_visible(running);
                let verb = match j.op {
                    Op::Delete => "Deleting",
                    Op::Move => "Moving",
                    Op::Copy => "Copying",
                };
                what.set_label(&format!("{verb} {}", j.title()));
                what.remove_css_class("meta");
                what.add_css_class("what");
                progress.set_visible(true);
                match fraction(j) {
                    Some(f) => progress.set_fraction(f),
                    None => progress.pulse(),
                }
                let more = if active.len() > 1 { format!("  ·  {} more running", active.len() - 1) } else { String::new() };
                meta.set_label(&format!("{}{more}", status(j)));
            }
            None => {
                icon.set_visible(true);
                spinner.set_visible(false);
                progress.set_visible(false);
                what.remove_css_class("what");
                what.add_css_class("meta");
                let last = all.iter().rev().find(|j| j.state.borrow().finished());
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
    jobs::listen(update);
    b
}
