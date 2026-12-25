//! Where the parts of the window are, for all front ends: each asks here and only draws them with the widgets of its
//! toolkit. The checks of docs/layout.md measure the result in all of them.

/// The bar that has ☰ at its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuButton {
    /// Wherever the toolbar is. A menu bar changes nothing: it can be in a panel of the desktop.
    Toolbar,
    Title,
    /// The menus are only in the menu bar.
    Nowhere,
}

/// `toolbar` and `menu_bar`: whether they are shown.
#[must_use]
pub fn menu_button(toolbar: bool, menu_bar: bool) -> MenuButton {
    match (toolbar, menu_bar) {
        (true, _) => MenuButton::Toolbar,
        (false, false) => MenuButton::Title,
        (false, true) => MenuButton::Nowhere,
    }
}

/// The size of the program's icon: that of the icons beside it in the toolbar, or of the text in the menu bar.
#[must_use]
pub fn program_icon(beside_tools: bool, tool: i32, text: i32) -> i32 {
    if beside_tools { tool } else { text }
}

/// The left edge of the "+" for a new tab: after the last tab, which ends at `tabs`. When they need more room than there
/// is, it stays at the end of the row, for which the front end keeps its width free. `None`: no tab yet.
#[must_use]
pub fn new_tab(tabs: Option<i32>, start: i32, end: i32, width: i32, gap: i32) -> i32 {
    tabs.map_or(start, |t| t + gap).min(end - width).max(start)
}

/// A column of a list is never narrower, except for the names, which need more.
pub const COLUMN_LEAST: i32 = 40;

/// The line between two columns is moved by `by` and stays below the pointer: it is the right edge of the column on its
/// left, as in the lists of all systems. The names take what is left of the width, so the column on the right gives the
/// room, and nothing else moves. Each column is its width and its least width.
#[must_use]
pub fn column_edge(left: (i32, i32), right: (i32, i32), by: i32) -> (i32, i32) {
    let by = by.clamp((left.1 - left.0).min(0), (right.0 - right.1).max(0));
    (left.0 + by, right.0 - by)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places() {
        assert_eq!(menu_button(true, true), MenuButton::Toolbar);
        assert_eq!(menu_button(true, false), MenuButton::Toolbar);
        assert_eq!(menu_button(false, false), MenuButton::Title);
        assert_eq!(menu_button(false, true), MenuButton::Nowhere);
        assert_eq!((program_icon(true, 22, 17), program_icon(false, 22, 17)), (22, 17));
        // Beside the tab, at the end when they fill the row or do not fit, and at the start without one.
        assert_eq!(new_tab(Some(100), 3, 400, 28, 3), 103);
        assert_eq!(new_tab(Some(369), 3, 400, 28, 3), 372);
        assert_eq!(new_tab(Some(900), 3, 400, 28, 3), 372);
        assert_eq!(new_tab(None, 3, 400, 28, 3), 3);
        assert_eq!(new_tab(Some(100), 3, 20, 28, 3), 3);
    }

    #[test]
    fn a_line_between_columns() {
        assert_eq!(column_edge((100, 40), (150, 40), 30), (130, 120));
        assert_eq!(column_edge((100, 40), (150, 40), -30), (70, 180));
        assert_eq!(column_edge((100, 40), (150, 40), 500), (210, 40));
        assert_eq!(column_edge((100, 40), (150, 40), -500), (40, 210));
        // Narrower than allowed already: it does not jump.
        assert_eq!(column_edge((30, 40), (20, 40), 5), (30, 20));
    }
}
