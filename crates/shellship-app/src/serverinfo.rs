//! Server Information: what the tab's server can do, its ciphers and its key.

use adw::prelude::*;
use shellship_model::serverinfo::{self, Row};
use shellship_model::vfs::Server;
use gtk::glib;

use crate::layout;

pub fn dialog(server: Server) -> adw::Dialog {
    let title = shellship_model::sites::title(&server);
    let toasts = adw::ToastOverlay::new();
    let view = adw::ToolbarView::builder().content(&adw::Spinner::builder().height_request(layout::lines(2)).build()).build();
    let header = adw::HeaderBar::new();
    let copy = gtk::Button::builder().icon_name("edit-copy-symbolic").tooltip_text("Copy All").sensitive(false).build();
    header.pack_start(&copy);
    view.add_top_bar(&header);
    toasts.set_child(Some(&view));
    let dialog = adw::Dialog::builder().title(format!("Information about {title}")).child(&toasts).build();
    layout::size(&dialog, "server");
    glib::spawn_future_local(async move {
        match serverinfo::gather(&server).await {
            Ok(rows) => {
                view.set_content(Some(&page(&rows)));
                copy.set_sensitive(true);
                copy.connect_clicked(move |b| {
                    b.clipboard().set_text(&serverinfo::as_text(&rows));
                    toasts.add_toast(adw::Toast::new("Copied"));
                });
            }
            Err(e) => {
                let (title, detail) = ("Can’t Connect", glib::markup_escape_text(&e));
                view.set_content(Some(&adw::StatusPage::builder().icon_name("network-offline-symbolic").title(title).description(detail).build()));
            }
        }
    });
    dialog
}

fn page(rows: &[Row]) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::new();
    let mut group: Option<(&str, adw::PreferencesGroup)> = None;
    for r in rows {
        if group.as_ref().is_none_or(|(s, _)| *s != r.section) {
            let g = adw::PreferencesGroup::builder().title(r.section).build();
            page.add(&g);
            group = Some((r.section, g));
        }
        if let Some((_, g)) = &group {
            // Texts from the server are not markup.
            g.add(&adw::ActionRow::builder().css_classes(["property"]).title(r.title).subtitle(glib::markup_escape_text(&r.value)).subtitle_selectable(true).build());
        }
    }
    page
}
