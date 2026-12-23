//! Keyboard Shortcuts (Ctrl+?), from the list that the menus and keys come from.

use std::rc::Rc;

use adw::prelude::*;
use gtk::glib::markup_escape_text;

use crate::layout;
use crate::pane::Ctx;

pub fn dialog(ctx: &Rc<Ctx>) -> adw::Dialog {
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
    let header = adw::HeaderBar::new();
    let change = gtk::Button::with_label("Change…");
    header.pack_start(&change);
    view.add_top_bar(&header);
    view.set_content(Some(&page));
    let d = adw::Dialog::builder().title("Keyboard Shortcuts").child(&view).build();
    layout::size(&d, "shortcuts");
    let (weak, ctx) = (d.downgrade(), ctx.clone());
    change.connect_clicked(move |b| {
        let window = b.root();
        if let Some(d) = weak.upgrade() {
            d.close();
        }
        crate::prefs::dialog(&ctx, Some("shortcuts")).present(window.as_ref());
    });
    d
}
