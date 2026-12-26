//! What the user did, from C++: `shellship_ui::user`, one function for each.

use shellship_ui::user;

use crate::bridge::{At, List, Text};

/// A row that may not be there: below 0.
fn some(row: isize) -> Option<usize> {
    usize::try_from(row).ok()
}

#[unsafe(no_mangle)]
pub extern "C" fn user_run(id: Text) {
    user::run(&id.str());
}
#[unsafe(no_mangle)]
pub extern "C" fn user_touch(p: usize) {
    user::touch(p);
}
#[unsafe(no_mangle)]
pub extern "C" fn user_focused(p: usize) {
    user::focused(p);
}
#[unsafe(no_mangle)]
pub extern "C" fn user_tab(p: usize, i: usize) {
    user::tab(p, i);
}
#[unsafe(no_mangle)]
pub extern "C" fn user_tab_close(p: usize, i: usize) {
    user::tab_close(p, i);
}
#[unsafe(no_mangle)]
pub extern "C" fn user_tab_menu(p: usize, i: usize, at: At) {
    user::tab_menu(p, i, at.into());
}
#[unsafe(no_mangle)]
pub extern "C" fn user_tab_moved(p: usize, from: usize, to: usize) {
    user::tab_moved(p, from, to);
}
#[unsafe(no_mangle)]
pub extern "C" fn user_tab_drop(p: usize, i: usize, at: At) -> bool {
    user::tab_drop(p, i, at.into())
}
#[unsafe(no_mangle)]
pub extern "C" fn user_tab_add(p: usize, at: At) {
    user::tab_add(p, at.into());
}
#[unsafe(no_mangle)]
pub extern "C" fn user_crumb(p: usize, i: usize) {
    user::crumb(p, i);
}
#[unsafe(no_mangle)]
pub extern "C" fn user_filter(p: usize, text: Text) {
    user::filter(p, &text.str());
}
#[unsafe(no_mangle)]
pub extern "C" fn user_filter_close(p: usize, keep: bool) {
    user::filter_close(p, keep);
}
#[unsafe(no_mangle)]
pub extern "C" fn user_retry(p: usize) {
    user::retry(p);
}
#[unsafe(no_mangle)]
pub extern "C" fn user_head(p: usize, id: Text) {
    user::head(p, &id.str());
}
#[unsafe(no_mangle)]
pub extern "C" fn user_head_menu(p: usize, id: Text, at: At) {
    user::head_menu(p, &id.str(), at.into());
}
#[unsafe(no_mangle)]
pub extern "C" fn user_head_width(p: usize, column: usize, by: f32, end: bool) {
    user::head_width(p, column, by, end);
}
#[unsafe(no_mangle)]
pub extern "C" fn user_head_fit(p: usize, column: usize) {
    user::head_fit(p, column);
}
#[unsafe(no_mangle)]
pub extern "C" fn user_head_moved(p: usize, id: Text, x: f32) {
    user::head_moved(p, &id.str(), x);
}
#[unsafe(no_mangle)]
pub extern "C" fn user_pane_size(p: usize, width: f32, height: f32) {
    user::pane_size(p, width, height);
}
#[unsafe(no_mangle)]
pub extern "C" fn user_press(p: usize, row: isize, ctrl: bool, shift: bool) {
    user::press(p, some(row), ctrl, shift);
}
#[unsafe(no_mangle)]
pub extern "C" fn user_choose(p: usize, rows: List<usize>) {
    user::choose(p, rows.all());
}
#[unsafe(no_mangle)]
pub extern "C" fn user_release(p: usize, row: usize, ctrl: bool, shift: bool) {
    user::release(p, row, ctrl, shift);
}
#[unsafe(no_mangle)]
pub extern "C" fn user_open(p: usize, row: usize) {
    user::open(p, row);
}
#[unsafe(no_mangle)]
pub extern "C" fn user_menu(p: usize, row: isize, at: At) {
    user::menu(p, some(row), at.into());
}
#[unsafe(no_mangle)]
pub extern "C" fn user_side_row(p: usize, after: bool, row: usize, twice: bool) {
    user::side_row(p, (!after).then_some(0), row, twice);
}
#[unsafe(no_mangle)]
pub extern "C" fn user_lift(p: usize, row: usize) {
    user::lift(p, row);
}
#[unsafe(no_mangle)]
pub extern "C" fn user_drop(at: At, shift: bool) {
    user::drop(at.into(), shift);
}
#[unsafe(no_mangle)]
pub extern "C" fn user_drop_files(files: List<Text>, at: At, shift: bool) {
    let all: Vec<_> = files.all().iter().map(Text::path).collect();
    user::drop_files(&all, at.into(), shift);
}
#[unsafe(no_mangle)]
pub extern "C" fn user_back(p: usize) {
    user::back(p);
}
#[unsafe(no_mangle)]
pub extern "C" fn user_forward(p: usize) {
    user::forward(p);
}
#[unsafe(no_mangle)]
pub extern "C" fn user_tool(id: Text, at: At) {
    user::tool(&id.str(), at.into());
}
#[unsafe(no_mangle)]
pub extern "C" fn user_narrow(text: Text) {
    user::narrow(&text.str());
}
#[unsafe(no_mangle)]
pub extern "C" fn user_search(text: Text) {
    user::search(&text.str());
}
#[unsafe(no_mangle)]
pub extern "C" fn user_search_leave() {
    user::search_leave();
}
#[unsafe(no_mangle)]
pub extern "C" fn user_bar_menu(place: Text, at: At) {
    user::bar_menu(&place.str(), at.into());
}
#[unsafe(no_mangle)]
pub extern "C" fn user_status_menu(at: At) {
    user::status_menu(at.into());
}
#[unsafe(no_mangle)]
pub extern "C" fn user_place(i: usize, new_tab: bool) {
    user::place(i, new_tab);
}
#[unsafe(no_mangle)]
pub extern "C" fn user_place_menu(i: usize, at: At) {
    user::place_menu(i, at.into());
}
#[unsafe(no_mangle)]
pub extern "C" fn user_sidebar_width(by: f32, begin: bool) {
    user::sidebar_width(by, begin);
}
#[unsafe(no_mangle)]
pub extern "C" fn user_split(by: f32, begin: bool) {
    user::split(by, begin);
}
#[unsafe(no_mangle)]
pub extern "C" fn user_split_reset() {
    user::split_reset();
}
#[unsafe(no_mangle)]
pub extern "C" fn user_panel_height(by: f32, begin: bool) {
    user::panel_height(by, begin);
}
#[unsafe(no_mangle)]
pub extern "C" fn user_panel_button(id: Text, at: At) {
    user::panel_button(&id.str(), at.into());
}
#[unsafe(no_mangle)]
pub extern "C" fn user_job(i: usize, id: Text, at: At) {
    user::job(i, &id.str(), at.into());
}
#[unsafe(no_mangle)]
pub extern "C" fn user_quit() {
    user::quit();
}
#[unsafe(no_mangle)]
pub extern "C" fn user_row(sheet: Text, id: Text, value: Text) {
    user::row(&sheet.str(), &id.str(), &value.str());
}
#[unsafe(no_mangle)]
pub extern "C" fn user_row_typed(id: Text, value: Text) {
    user::row_typed(&id.str(), &value.str());
}
#[unsafe(no_mangle)]
pub extern "C" fn user_row_pick(id: Text, n: usize) {
    user::row_pick(&id.str(), n);
}
#[unsafe(no_mangle)]
pub extern "C" fn user_front(sheet: Text) {
    user::front(&sheet.str());
}
#[unsafe(no_mangle)]
pub extern "C" fn user_row_default(id: Text) {
    user::row_default(&id.str());
}
#[unsafe(no_mangle)]
pub extern "C" fn user_row_button(id: Text, button: Text, at: At) {
    user::row_button(&id.str(), &button.str(), at.into());
}
#[unsafe(no_mangle)]
pub extern "C" fn user_row_moved(row: Text, to: Text, behind: bool) {
    user::row_moved(&row.str(), &to.str(), behind);
}
#[unsafe(no_mangle)]
pub extern "C" fn user_side(i: usize) {
    user::side(i);
}
#[unsafe(no_mangle)]
pub extern "C" fn user_side_open(i: usize) {
    user::side_open(i);
}
#[unsafe(no_mangle)]
pub extern "C" fn user_side_find(text: Text) {
    user::side_find(&text.str());
}
#[unsafe(no_mangle)]
pub extern "C" fn user_side_menu(i: usize, at: At) {
    user::side_menu(i, at.into());
}
#[unsafe(no_mangle)]
pub extern "C" fn user_find(text: Text) {
    user::find(&text.str());
}
#[unsafe(no_mangle)]
pub extern "C" fn user_line(i: usize, ctrl: bool, shift: bool) {
    user::line(i, ctrl, shift);
}
#[unsafe(no_mangle)]
pub extern "C" fn user_line_open(i: usize) {
    user::line_open(i);
}
#[unsafe(no_mangle)]
pub extern "C" fn user_line_check(i: usize) {
    user::line_check(i);
}
#[unsafe(no_mangle)]
pub extern "C" fn user_line_menu(i: isize, at: At) {
    user::line_menu(some(i), at.into());
}
#[unsafe(no_mangle)]
pub extern "C" fn user_button(id: Text, at: At) {
    user::button(&id.str(), at.into());
}
#[unsafe(no_mangle)]
pub extern "C" fn user_close() {
    user::close();
}

/// What is held while a key is pressed.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Held {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
}

impl From<Held> for user::Held {
    fn from(h: Held) -> user::Held {
        user::Held { ctrl: h.ctrl, alt: h.alt, shift: h.shift, meta: h.meta }
    }
}

/// `key` is as `user::key_first` says, or null.
#[unsafe(no_mangle)]
pub extern "C" fn user_key_first(key: Text, held: Held) -> bool {
    user::key_first(key.some().as_deref(), held.into())
}
#[unsafe(no_mangle)]
pub extern "C" fn user_key(key: Text, held: Held) -> bool {
    user::key(key.some().as_deref(), held.into())
}
