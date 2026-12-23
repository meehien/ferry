//! Keyboard Shortcuts (Ctrl+?), from the list that the menus and keys come from.

use adw::prelude::*;
use gtk::glib::markup_escape_text;

use crate::layout;

pub fn dialog() -> adw::Dialog {
    let page = adw::PreferencesPage::new();
    for (title, all) in shellship_model::actions::shortcuts() {
        let group = adw::PreferencesGroup::builder().title(title).build();
        for (label, keys) in all {
            let row = adw::ActionRow::builder().title(markup_escape_text(&label)).build();
            row.add_suffix(&gtk::Label::builder().label(&keys).css_classes(["dim-label"]).build());
            group.add(&row);
        }
        page.add(&group);
    }
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&page));
    let d = adw::Dialog::builder().title("Keyboard Shortcuts").child(&view).build();
    layout::size(&d, "shortcuts");
    d
}
