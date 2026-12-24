//! The measures of all windows, from the font and the screen (layout.rs of
//! shellship-model). No window has numbers of its own.

use std::cell::Cell;

use adw::prelude::*;
use shellship_model::layout;
use gtk::{gdk, pango};

thread_local! {
    /// Width of a character and height of a line of the present font.
    static FONT: Cell<Option<(i32, i32)>> = const { Cell::new(None) };
}

fn font() -> (i32, i32) {
    if let Some(f) = FONT.get() {
        return f;
    }
    let label = gtk::Label::new(None);
    let m = label.pango_context().metrics(None, None);
    let px = |n: i32| (n + pango::SCALE - 1) / pango::SCALE;
    let f = (px(m.approximate_char_width().max(m.approximate_digit_width())), px((m.ascent() + m.descent()).max(m.height())));
    FONT.set(Some(f));
    f
}

/// Measure again when the desktop's font changes.
pub fn follow_font() {
    if let Some(s) = gtk::Settings::default() {
        s.connect_gtk_font_name_notify(|_| FONT.set(None));
        s.connect_gtk_xft_dpi_notify(|_| FONT.set(None));
    }
}

/// The space between things that belong together, times `n`; groups are two apart.
pub fn units(n: i32) -> i32 {
    n * layout::unit(font().1)
}

/// Between the parts of one thing, as a name and the line below it.
pub fn half() -> i32 {
    units(1) / 2
}

/// Escape in the search field of a window: what is typed goes first, then the window.
pub fn escape(search: &gtk::SearchEntry, dialog: &adw::Dialog) {
    let dialog = dialog.downgrade();
    search.connect_stop_search(move |s| {
        if !s.text().is_empty() {
            s.set_text("");
        } else if let Some(d) = dialog.upgrade() {
            d.close();
        }
    });
}

/// The width of this many characters.
pub fn chars(n: i32) -> i32 {
    n * font().0
}

/// The height of this many lines.
pub fn lines(n: i32) -> i32 {
    n * font().1
}

pub trait Window {
    fn set_size(&self, width: i32, height: Option<i32>);
}

impl Window for adw::Dialog {
    fn set_size(&self, width: i32, height: Option<i32>) {
        self.set_content_width(width);
        self.set_content_height(height.unwrap_or(-1));
    }
}

impl Window for adw::Window {
    fn set_size(&self, width: i32, height: Option<i32>) {
        self.set_default_size(width, height.unwrap_or(-1));
    }
}

/// The size of a window by its name in layout.rs of shellship-model.
pub fn size(window: &impl Window, name: &str) {
    let monitors = gdk::Display::default().map(|d| d.monitors());
    let room = monitors.iter().flat_map(|m| m.iter::<gdk::Monitor>()).flatten().map(|m| (m.geometry().width(), m.geometry().height())).max().unwrap_or((1280, 800));
    let (w, h) = layout::window(name, font().0, font().1, room);
    window.set_size(w, (h > 0).then_some(h));
}

/// Things one below the other, `gap` units apart.
pub fn column(gap: i32) -> gtk::Box {
    gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(units(gap)).build()
}

/// Things side by side, `gap` units apart.
pub fn line(gap: i32) -> gtk::Box {
    gtk::Box::builder().spacing(units(gap)).build()
}

/// The text of a button that opens a menu is not above its menu.
pub fn quiet(b: &gtk::MenuButton) {
    b.connect_active_notify(|b| b.set_has_tooltip(!b.is_active() && b.tooltip_text().is_some()));
}

/// The rare thing to know that nobody can guess: a small sign, the text appears
/// when the pointer is on it. No window explains what its names already say.
pub fn hint(text: &str) -> gtk::Image {
    gtk::Image::builder().icon_name("shellship-hint-symbolic").tooltip_text(text).valign(gtk::Align::Center).css_classes(["shellship-hint"]).build()
}

/// The content of a window without a page of its own; the bar at the top has its space.
pub fn body() -> gtk::Box {
    let b = column(2);
    b.set_margin_top(units(1));
    b.set_margin_bottom(units(2));
    b.set_margin_start(units(2));
    b.set_margin_end(units(2));
    b
}

/// The bar at the bottom of a window: buttons for what is in it at the left,
/// `end` at the right.
pub fn bottom(left: &[&gtk::Widget], end: &[&gtk::Widget]) -> gtk::Box {
    let b = line(1);
    b.set_margin_top(units(1));
    b.set_margin_bottom(units(1));
    b.set_margin_start(units(2));
    b.set_margin_end(units(2));
    left.iter().for_each(|w| b.append(*w));
    if !left.iter().any(|w| w.hexpands()) {
        b.append(&gtk::Box::builder().hexpand(true).build());
    }
    end.iter().for_each(|w| b.append(*w));
    b
}
