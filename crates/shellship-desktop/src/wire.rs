//! What the user does, given to [`shellship_ui::user`]: the interface has one callback for each thing (`ui/act.slint`).
//! Only the title bar and the open menus are the business of this version.

use shellship_ui::user::{self, Held};
use shellship_ui::words;
use slint::{ComponentHandle, Global};
use slint::platform::Key;

use crate::screen::window;
use crate::{icons, top, ui};

/// What stays here. The tests want to know that all of it is used.
fn note(name: &str) {
    #[cfg(feature = "shots")]
    shellship_ui::inside::heard::note(|| name.into());
    #[cfg(not(feature = "shots"))]
    let _ = name;
}

/// The main window or one beside it.
pub fn connect<'a, U: ComponentHandle>(ui: &'a U)
where
    ui::Icons<'a>: Global<'a, U>,
    ui::W<'a>: Global<'a, U>,
    ui::Act<'a>: Global<'a, U>,
{
    let icons = ui.global::<ui::Icons>();
    icons.on_get(|name, folder, side| icons::get(&name, folder, side));
    icons.on_plain(|name| icons::plain(&name));

    let w = ui.global::<ui::W>();
    w.set_close_window(words::CLOSE_WINDOW.into());
    w.set_minimize(words::MINIMIZE.into());
    w.set_menu(words::MENU.into());
    w.set_more_buttons(words::MORE_BUTTONS.into());
    w.set_transfers(words::TRANSFERS.into());
    w.set_saved(words::SAVED.into());
    w.set_new_tab(words::NEW_TAB.into());
    w.set_folders_above(words::FOLDERS_ABOVE.into());
    w.set_edit_path(words::EDIT_PATH.into());
    w.set_path(words::PATH.into());
    w.set_try_again(words::TRY_AGAIN.into());
    w.set_filter_names(words::FILTER_NAMES.into());
    w.set_close(words::CLOSE.into());
    w.set_close_with_key(words::CLOSE_WITH_KEY.into());
    w.set_about_this(words::ABOUT_THIS.into());
    w.set_clear(words::CLEAR.into());
    w.set_back_to_default(words::BACK_TO_DEFAULT.into());
    w.set_less(words::LESS.into());
    w.set_more(words::MORE.into());
    w.set_choose(words::CHOOSE.into());
    w.set_choose_what(words::CHOOSE_WHAT.into());
    w.set_choices(words::CHOICES.into());
    w.set_choose_color(words::CHOOSE_COLOR.into());
    w.set_press_keys(words::PRESS_KEYS.into());
    w.set_no_keys(words::NO_KEYS.into());
    w.set_none(words::NONE.into());

    let a = ui.global::<ui::Act>();
    a.on_run(|id| user::run(&id));
    a.on_toast(user::toast);
    a.on_key_first(|text, ctrl, alt, shift, meta| key_first(&text, Held { ctrl, alt, shift, meta }));
    a.on_key(|text, ctrl, alt, shift, meta| user::key(name(&text).as_deref(), Held { ctrl, alt, shift, meta }));
    panes(&a);
    around(&a);
    menus(&a);
    sheets(&a);
}

fn n(i: i32) -> usize {
    usize::try_from(i).unwrap_or(0)
}

/// The interface says -1 beside the rows.
fn at(row: i32) -> Option<usize> {
    usize::try_from(row).ok()
}

fn panes(a: &ui::Act) {
    a.on_touch(|p| user::touch(n(p)));
    a.on_tab(|p, i| user::tab(n(p), n(i)));
    a.on_tab_close(|p, i| user::tab_close(n(p), n(i)));
    a.on_tab_menu(|p, i, x, y| user::tab_menu(n(p), n(i), (x, y)));
    a.on_tab_moved(|p, from, to| user::tab_moved(n(p), n(from), n(to)));
    a.on_tab_drag(|p, i, x, y| user::tab_drag(n(p), n(i), (x, y)));
    a.on_tab_drop(|p, i, x, y| user::tab_drop(n(p), n(i), (x, y)));
    a.on_tab_add(|p, x, y| user::tab_add(n(p), (x, y)));
    a.on_crumb(|p, i| user::crumb(n(p), n(i)));
    a.on_path_edit(|p, on| user::path_edit(n(p), on));
    a.on_path_go(|p, text| user::path_go(n(p), &text));
    a.on_filter(|p, text| user::filter(n(p), &text));
    a.on_filter_close(|p, keep| user::filter_close(n(p), keep));
    a.on_retry(|p| user::retry(n(p)));
    a.on_head(|p, id| user::head(n(p), &id));
    a.on_head_menu(|p, id, x, y| user::head_menu(n(p), &id, (x, y)));
    a.on_head_width(|p, at, by, end| user::head_width(n(p), n(at), by, end));
    a.on_head_fit(|p, at| user::head_fit(n(p), n(at)));
    a.on_head_moved(|p, id, x| user::head_moved(n(p), &id, x));
    a.on_pane_size(|p, w, h| user::pane_size(n(p), w, h));
    a.on_press(|p, row, ctrl, shift| user::press(n(p), at(row), ctrl, shift));
    a.on_release(|p, row, ctrl, shift| user::release(n(p), n(row), ctrl, shift));
    a.on_open(|p, row| user::open(n(p), n(row)));
    a.on_menu(|p, row, x, y| user::menu(n(p), at(row), (x, y)));
    a.on_side_row(|p, after, i, twice| user::side_row(n(p), (!after).then_some(0), n(i), twice));
    a.on_drag(|p, row, x, y, shift| user::drag(n(p), at(row), (x, y), shift));
    a.on_drop(|x, y, shift| user::drop((x, y), shift));
    a.on_back(|p| user::back(n(p)));
    a.on_forward(|p| user::forward(n(p)));
}

fn around(a: &ui::Act) {
    a.on_tool(|id, x, y| user::tool(&id, (x, y)));
    a.on_narrow(|text| user::narrow(&text));
    a.on_search(|text| user::search(&text));
    a.on_search_leave(user::search_leave);
    a.on_bar_menu(|on, x, y| user::bar_menu(&on, (x, y)));
    a.on_status_menu(|x, y| user::status_menu((x, y)));
    a.on_tools_rest(|from, x, y| user::tools_rest(n(from), (x, y)));
    a.on_crumbs(|p, x, y| user::crumbs(n(p), (x, y)));
    a.on_place(|i, new_tab| user::place(n(i), new_tab));
    a.on_place_menu(|i, x, y| user::place_menu(n(i), (x, y)));
    a.on_sidebar_width(user::sidebar_width);
    a.on_split(user::split);
    a.on_split_reset(user::split_reset);
    a.on_panel_height(user::panel_height);
    a.on_panel(|i| user::panel(n(i)));
    a.on_panel_close(|i| user::panel_close(n(i)));
    a.on_panel_button(|id, x, y| user::panel_button(&id, (x, y)));
    a.on_job(|i, id, x, y| user::job(n(i), &id, (x, y)));
    a.on_window_drag(|| {
        note("window-drag");
        top::drag();
    });
    a.on_window_zoom(|| {
        note("window-zoom");
        top::zoom();
    });
    a.on_window_button(|n| {
        note("window-button");
        top::button(n);
    });
}

fn menus(a: &ui::Act) {
    a.on_menu_title(|n, x, y, again| {
        note("menu-title");
        window().menus.title(n, x, y, again);
    });
    a.on_menu_hover(|level, i, x, y| {
        note("menu-hover");
        window().menus.hover(n(level), n(i), (x, y));
    });
    a.on_menu_pick(|level, i| {
        note("menu-pick");
        window().menus.pick(n(level), n(i));
    });
    a.on_menu_button(|level, i, what| {
        note("menu-button");
        window().menus.press(n(level), n(i), &what);
    });
    a.on_menu_close(|| {
        note("menu-close");
        window().menus.close();
    });
    a.on_menu_place(|level, x, y, w| {
        note("menu-place");
        window().menus.placed(n(level), x, y, w);
    });
}

fn sheets(a: &ui::Act) {
    a.on_row(|sheet, id, value| user::row(&sheet, &id, &value));
    a.on_row_typed(|id, value| user::row_typed(&id, &value));
    a.on_row_default(|id| user::row_default(&id));
    a.on_row_choose(|id, x, y, w| user::row_choose(&id, (x, y), w));
    a.on_row_button(|id, button, x, y| user::row_button(&id, &button, (x, y)));
    a.on_row_moved(|row, to, behind| user::row_moved(&row, &to, behind));
    a.on_side(|i| user::side(n(i)));
    a.on_side_open(|i| user::side_open(n(i)));
    a.on_side_find(|text| user::side_find(&text));
    a.on_side_menu(|i, x, y| user::side_menu(n(i), (x, y)));
    a.on_field(user::field);
    a.on_find(|text| user::find(&text));
    a.on_line(|i, ctrl, shift| user::line(n(i), ctrl, shift));
    a.on_line_open(|i| user::line_open(n(i)));
    a.on_line_check(|i| user::line_check(n(i)));
    a.on_line_menu(|i, x, y| user::line_menu(at(i), (x, y)));
    a.on_button(|id, x, y| user::button(&id, (x, y)));
    a.on_close(user::close);
    a.on_enter(user::enter);
}

/// An open menu has the keyboard.
fn key_first(text: &str, held: Held) -> bool {
    let name = name(text);
    let w = window();
    if !w.menus.is_open() {
        return user::key_first(name.as_deref(), held);
    }
    note("key-first");
    if let Some(k) = name {
        w.menus.key(&k);
    }
    true
}

/// The names that the shortcuts have. None: only a modifier, or nothing that is known.
fn name(text: &str) -> Option<String> {
    const NAMES: &[(Key, &str)] = &[
        (Key::Escape, "Escape"),
        (Key::Return, "Return"),
        (Key::Tab, "Tab"),
        (Key::Backtab, "Backtab"),
        (Key::Backspace, "Backspace"),
        (Key::Delete, "Del"),
        (Key::Insert, "Insert"),
        (Key::Home, "Home"),
        (Key::End, "End"),
        (Key::PageUp, "PgUp"),
        (Key::PageDown, "PgDown"),
        (Key::UpArrow, "Up"),
        (Key::DownArrow, "Down"),
        (Key::LeftArrow, "Left"),
        (Key::RightArrow, "Right"),
        (Key::Space, "Space"),
        (Key::Menu, "Menu"),
        (Key::Pause, "Pause"),
    ];
    let mut chars = text.chars();
    let c = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    if let Some((_, name)) = NAMES.iter().find(|(k, _)| char::from(*k) == c) {
        return Some((*name).into());
    }
    let f = u32::from(c).wrapping_sub(u32::from(char::from(Key::F1)));
    if f < 24 {
        return Some(format!("F{}", f + 1));
    }
    // What is left of the keys without a character is in a private range.
    (!c.is_control() && !('\u{e000}'..='\u{f8ff}').contains(&c)).then(|| c.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_have_the_names_of_the_model() {
        let of = |k: Key| name(&slint::SharedString::from(k));
        assert_eq!(of(Key::F1).as_deref(), Some("F1"));
        assert_eq!(of(Key::F24).as_deref(), Some("F24"));
        assert_eq!(of(Key::Space).as_deref(), Some("Space"));
        assert_eq!(of(Key::Control), None);
        assert_eq!(of(Key::Shift), None);
        assert_eq!(name("a").as_deref(), Some("a"));
    }
}
