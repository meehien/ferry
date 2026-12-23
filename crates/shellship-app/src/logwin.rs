//! The log window (Ctrl+Shift+L): the transfers and the connections, see
//! shellship_model::log.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use adw::prelude::*;
use shellship_model::log::{self, Kind};
use shellship_model::options::{self, Shape};
use gtk::glib;

use crate::layout;

thread_local! {
    static OPEN: glib::WeakRef<adw::Window> = glib::WeakRef::new();
}

/// The one log window.
pub fn show(parent: &impl IsA<gtk::Window>) {
    let window = OPEN.with(|o| o.upgrade()).unwrap_or_else(|| {
        let w = build();
        w.set_transient_for(Some(parent));
        OPEN.with(|o| o.set(Some(&w)));
        w
    });
    window.present();
}

fn build() -> adw::Window {
    let stack = adw::ViewStack::new();
    for (kind, title) in Kind::ALL {
        let page = stack.add_titled(&page(kind), Some(title), title);
        page.set_icon_name(Some(if kind == Kind::Transfers { "shellship-activities-symbolic" } else { "network-server-symbolic" }));
    }
    let shown = |s: &adw::ViewStack| Kind::ALL.iter().find(|k| s.visible_child_name().is_some_and(|n| n == k.1)).map_or(Kind::Transfers, |k| k.0);
    let button = |icon: &str, tip: &str| gtk::Button::builder().icon_name(icon).tooltip_text(tip).build();
    let (copy, save, clear) = (button("edit-copy-symbolic", "Copy All"), button("document-save-symbolic", "Save…"), button("edit-clear-all-symbolic", "Clear"));
    let header = adw::HeaderBar::builder().title_widget(&adw::ViewSwitcher::builder().stack(&stack).policy(adw::ViewSwitcherPolicy::Wide).build()).build();
    for b in [&copy, &save, &clear] {
        header.pack_start(b);
    }
    let view = adw::ToolbarView::builder().content(&stack).build();
    view.add_top_bar(&header);
    let window = adw::Window::builder().title("Log").content(&view).build();
    layout::size(&window, "log");
    let s = stack.clone();
    copy.connect_clicked(move |b| b.clipboard().set_text(&log::text(shown(&s))));
    let s = stack.clone();
    clear.connect_clicked(move |_| log::clear(shown(&s)));
    let (s, w) = (stack.clone(), window.downgrade());
    save.connect_clicked(move |_| {
        let (kind, w) = (shown(&s), w.upgrade());
        glib::spawn_future_local(async move {
            let name = if kind == Kind::Transfers { "shellship-transfers.log" } else { "shellship-connections.log" };
            let d = gtk::FileDialog::builder().title("Save the Log").initial_name(name).build();
            let Some(path) = d.save_future(w.as_ref()).await.ok().and_then(|f| f.path()) else { return };
            if let Err(e) = log::save(kind, &path) {
                let d = adw::AlertDialog::new(Some("The Log Was Not Saved"), Some(&e));
                d.add_response("close", "Close");
                d.present(w.as_ref());
            }
        });
    });
    let keys = gtk::EventControllerKey::new();
    let w = window.downgrade();
    keys.connect_key_pressed(move |_, key, _, _| {
        if key == gtk::gdk::Key::Escape {
            if let Some(w) = w.upgrade() {
                w.close();
            }
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    window.add_controller(keys);
    window
}

fn page(kind: Kind) -> gtk::Box {
    let text = gtk::TextView::builder().editable(false).cursor_visible(false).monospace(true).wrap_mode(gtk::WrapMode::WordChar).top_margin(layout::units(2)).bottom_margin(layout::units(2)).left_margin(layout::units(2)).right_margin(layout::units(2)).build();
    let buffer = text.buffer();
    let red = gtk::TextTag::builder().name("error").build();
    buffer.tag_table().add(&red);
    let empty = gtk::Label::builder().label(kind.empty()).wrap(true).justify(gtk::Justification::Center).halign(gtk::Align::Center).valign(gtk::Align::Center).margin_start(layout::units(4)).margin_end(layout::units(4)).css_classes(["dim-label"]).can_target(false).build();
    let overlay = gtk::Overlay::builder().child(&gtk::ScrolledWindow::builder().child(&text).vexpand(true).build()).build();
    overlay.add_overlay(&empty);
    let page = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
    page.append(&overlay);
    if kind == Kind::Connections {
        page.append(&level());
    }

    let last = Rc::new(Cell::new(0));
    // How many lines of the text each entry has.
    let heights: RefCell<VecDeque<i32>> = RefCell::default();
    let (view, note) = (text.downgrade(), empty.downgrade());
    let fill = move || {
        let (Some(view), Some(note)) = (view.upgrade(), note.upgrade()) else { return false };
        let b = view.buffer();
        // The theme's colour, which can change.
        #[allow(deprecated)]
        if let Some(c) = view.style_context().lookup_color("error_color") {
            red.set_foreground_rgba(Some(&c));
        }
        let new = log::lines(kind, last.get());
        let at_end = view.vadjustment().is_none_or(|a| a.value() + a.page_size() >= a.upper() - 40.0);
        for l in &new {
            let tags: &[&gtk::TextTag] = if l.error { &[&red] } else { &[] };
            b.insert_with_tags(&mut b.end_iter(), &format!("{}\n", l.text), tags);
            last.set(l.number);
            heights.borrow_mut().push_back(l.text.matches('\n').count() as i32 + 1);
        }
        let nothing = log::is_empty(kind);
        let mut heights = heights.borrow_mut();
        if nothing {
            heights.clear();
            b.set_text("");
        }
        // No more than the log itself keeps.
        let extra = heights.len().saturating_sub(log::KEPT);
        let lines = heights.drain(..extra).sum();
        if let Some(mut end) = b.iter_at_line(lines).filter(|_| lines > 0) {
            b.delete(&mut b.start_iter(), &mut end);
        }
        note.set_visible(nothing);
        if at_end && !new.is_empty() {
            let mark = b.create_mark(None, &b.end_iter(), false);
            view.scroll_to_mark(&mark, 0.0, false, 0.0, 0.0);
            b.delete_mark(&mark);
        }
        true
    };
    fill();
    log::follow(kind, fill);
    page
}

/// How much is written down: the option of the settings.
fn level() -> gtk::Box {
    let b = gtk::Box::builder().spacing(layout::units(2)).margin_top(layout::units(1)).margin_bottom(layout::units(1)).margin_start(layout::units(2)).margin_end(layout::units(2)).build();
    let Some(row) = options::row_of("log-level") else { return b };
    let Shape::Choice(all) = &row.kind else { return b };
    let ids: Vec<String> = all.iter().map(|c| c.0.clone()).collect();
    let names = gtk::StringList::new(&all.iter().map(|c| c.1.as_str()).collect::<Vec<_>>());
    let pick = gtk::DropDown::builder().model(&names).selected(ids.iter().position(|i| *i == row.value).unwrap_or(0) as u32).build();
    pick.connect_selected_notify(move |p| {
        let _ = options::set("log-level", &ids[p.selected() as usize]);
    });
    b.append(&gtk::Label::new(Some("Write down")));
    b.append(&pick);
    b
}
