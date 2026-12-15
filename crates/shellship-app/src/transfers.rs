//! Transfers panel: every queued, running, paused, finished and failed
//! transfer, with start/pause/resume/stop/retry per item.
//! M1 prototype: sample items; M2 connects it to shellship-core's transfer queue.

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;

#[derive(Clone, Copy)]
enum State {
    Running,
    Paused,
    Queued,
    Done,
    Failed,
}

struct Item {
    upload: bool,
    name: &'static str,
    route: &'static str,
    state: State,
    fraction: f64,
    status: &'static str,
}

/// Demo items (SHELLSHIP_DEMO=1) for screenshots until M2 brings real transfers.
pub fn demo() -> bool {
    std::env::var_os("SHELLSHIP_DEMO").is_some()
}

fn samples() -> Vec<Item> {
    if !demo() {
        return Vec::new();
    }
    vec![
        Item { upload: true, name: "release-2026-12-14.tar.gz", route: "to prod-web:/var/www/app/releases", state: State::Running, fraction: 0.62, status: "30.2 of 48.8 MB · 112 MB/s · 4 connections · 0:00 left" },
        Item { upload: false, name: "db-dump-2026-12-15.sql.gz", route: "from staging:/srv/backups", state: State::Paused, fraction: 0.35, status: "Paused · 257 of 734 MB" },
        Item { upload: true, name: "assets (412 files)", route: "to staging:/srv/app/public", state: State::Queued, fraction: 0.0, status: "Waiting · 18.4 MB" },
        Item { upload: false, name: "deploy.log", route: "from prod-web:/var/www/app", state: State::Queued, fraction: 0.0, status: "Waiting · 1.8 MB" },
        Item { upload: true, name: "config (sync)", route: "to prod-web:/var/www/app/config", state: State::Done, fraction: 1.0, status: "Done · 3 updated, 0 deleted · 09:21" },
        Item { upload: true, name: "logo.png", route: "to build-01:/srv/www", state: State::Failed, fraction: 0.0, status: "Failed: connection refused (retried 3 times)" },
    ]
}

/// The transfers panel, docked above the activity bar across the full window
/// width; win.show-transfers slides it in and out.
pub fn dock() -> gtk::Revealer {
    gtk::Revealer::builder()
        .transition_type(gtk::RevealerTransitionType::SlideUp)
        .transition_duration(180)
        .child(&panel())
        .build()
}

fn panel() -> gtk::Box {
    let items = samples();
    let count = |f: fn(State) -> bool| items.iter().filter(|i| f(i.state)).count();
    let summary = if items.is_empty() { "Nothing running".to_string() } else { format!(
        "{} running · {} paused · {} waiting · {} failed",
        count(|s| matches!(s, State::Running)),
        count(|s| matches!(s, State::Paused)),
        count(|s| matches!(s, State::Queued)),
        count(|s| matches!(s, State::Failed)),
    ) };

    let head = gtk::Box::builder().spacing(8).css_classes(["transfers-head"]).build();
    let titles = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).build();
    titles.append(&gtk::Label::builder().label("Transfers").xalign(0.0).css_classes(["title"]).build());
    titles.append(&gtk::Label::builder().label(&summary).xalign(0.0).css_classes(["meta"]).build());
    head.append(&titles);
    head.append(&text_button("media-playback-pause-symbolic", "Pause All"));
    head.append(&text_button("edit-clear-all-symbolic", "Clear Finished"));

    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["transfers"]).build();
    if items.is_empty() {
        let empty = gtk::Label::builder()
            .label("No transfers. Copies and moves between the panes (F5, F6) will be listed here; they arrive in M2.")
            .wrap(true)
            .css_classes(["meta"])
            .margin_top(18)
            .margin_bottom(18)
            .build();
        list.append(&gtk::ListBoxRow::builder().child(&empty).activatable(false).build());
    }
    for item in &items {
        list.append(&row(item));
    }

    let foot = gtk::Label::builder()
        .label("3 transfers at a time · no speed limit · retry failed transfers 3 times")
        .xalign(0.0)
        .css_classes(["meta", "transfers-foot"])
        .build();

    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).css_classes(["shellship-transfers"]).build();
    b.append(&head);
    b.append(&gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).max_content_height(330).build());
    b.append(&foot);
    b
}

fn text_button(icon: &str, label: &str) -> gtk::Button {
    let b = gtk::Button::builder().css_classes(["flat"]).build();
    b.set_child(Some(&adw::ButtonContent::builder().icon_name(icon).label(label).build()));
    b
}

fn small_button(icon: &str, tooltip: &str) -> gtk::Button {
    gtk::Button::builder().icon_name(icon).tooltip_text(tooltip).valign(gtk::Align::Center).css_classes(["flat", "circular"]).build()
}

fn row(item: &Item) -> gtk::ListBoxRow {
    let state_class = match item.state {
        State::Running => "running",
        State::Paused => "paused",
        State::Queued => "queued",
        State::Done => "done",
        State::Failed => "failed",
    };
    let icon = match item.state {
        State::Done => "shellship-done-symbolic",
        State::Failed => "shellship-failed-symbolic",
        _ if item.upload => "shellship-upload-symbolic",
        _ => "shellship-download-symbolic",
    };

    let top = gtk::Box::builder().spacing(10).build();
    top.append(&gtk::Image::builder().icon_name(icon).pixel_size(16).valign(gtk::Align::Start).margin_top(2).css_classes(["state-icon"]).build());
    let text = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).spacing(1).build();
    text.append(&gtk::Label::builder().label(item.name).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::Middle).css_classes(["name"]).build());
    text.append(&gtk::Label::builder().label(item.route).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::Middle).css_classes(["meta"]).build());
    let progress = gtk::ProgressBar::builder().fraction(item.fraction).margin_top(5).build();
    let status = gtk::Label::builder().label(item.status).xalign(0.0).margin_top(3).css_classes(["meta", "status"]).build();
    if matches!(item.state, State::Running | State::Paused) {
        text.append(&progress);
    }
    text.append(&status);
    top.append(&text);

    // Per-item controls; in the prototype pause/resume only change the row's look.
    match item.state {
        State::Running | State::Paused => {
            let paused = Rc::new(Cell::new(matches!(item.state, State::Paused)));
            let toggle = small_button("media-playback-pause-symbolic", "Pause");
            let row_status = status.clone();
            let running_text = item.status;
            let apply = {
                let toggle = toggle.clone();
                let paused = paused.clone();
                move || {
                    if paused.get() {
                        toggle.set_icon_name("media-playback-start-symbolic");
                        toggle.set_tooltip_text(Some("Resume"));
                    } else {
                        toggle.set_icon_name("media-playback-pause-symbolic");
                        toggle.set_tooltip_text(Some("Pause"));
                    }
                }
            };
            apply();
            toggle.connect_clicked(move |b| {
                paused.set(!paused.get());
                apply();
                let row = b.ancestor(gtk::ListBoxRow::static_type()).unwrap();
                if paused.get() {
                    row.remove_css_class("running");
                    row.add_css_class("paused");
                    row_status.set_label("Paused");
                } else {
                    row.remove_css_class("paused");
                    row.add_css_class("running");
                    row_status.set_label(if running_text.starts_with("Paused") { "Resuming…" } else { running_text });
                }
            });
            top.append(&toggle);
            top.append(&small_button("process-stop-symbolic", "Stop"));
        }
        State::Queued => {
            top.append(&small_button("media-playback-start-symbolic", "Start now"));
            top.append(&small_button("window-close-symbolic", "Remove from queue"));
        }
        State::Done => top.append(&small_button("window-close-symbolic", "Remove from list")),
        State::Failed => {
            top.append(&small_button("view-refresh-symbolic", "Retry"));
            top.append(&small_button("window-close-symbolic", "Remove from list"));
        }
    }

    gtk::ListBoxRow::builder().child(&top).activatable(false).css_classes([state_class]).build()
}
