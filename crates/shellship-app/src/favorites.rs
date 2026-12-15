//! Star button: favorite folders and servers in a popover, plus adding the
//! current folder. Keeps favorites one click away while the sidebar is hidden.
//! Sample entries until favorites are stored (M5); servers come from
//! `~/.ssh/config` once browsing is real (M1).

use adw::prelude::*;

pub fn button(labelled: bool) -> gtk::MenuButton {
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["shellship-favlist"]).build();
    let heading = |title: &str| {
        let l = gtk::Label::builder().label(title).xalign(0.0).css_classes(["section-title"]).build();
        list.append(&gtk::ListBoxRow::builder().child(&l).activatable(false).selectable(false).css_classes(["section"]).build());
    };
    let row = |icon: &str, name: &str, detail: &str, status: Option<&str>| {
        let b = gtk::Box::builder().spacing(10).build();
        b.append(&gtk::Image::builder().icon_name(icon).css_classes(["item-icon"]).build());
        let text = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).build();
        text.append(&gtk::Label::builder().label(name).xalign(0.0).build());
        text.append(&gtk::Label::builder().label(detail).xalign(0.0).css_classes(["detail"]).ellipsize(gtk::pango::EllipsizeMode::Middle).build());
        b.append(&text);
        if let Some(s) = status {
            b.append(&gtk::Box::builder().css_classes(["status-dot", s]).valign(gtk::Align::Center).build());
        }
        list.append(&gtk::ListBoxRow::builder().child(&b).build());
    };
    heading("FOLDERS");
    row("folder-symbolic", "webapp", "~/Projects/webapp", None);
    row("folder-download-symbolic", "Downloads", "~/Downloads", None);
    row("folder-symbolic", "prod-web · app", "prod-web:/var/www/app", None);
    heading("SERVERS");
    row("network-server-symbolic", "prod-web", "deploy@203.0.113.10", Some("online"));
    row("network-server-symbolic", "staging", "deploy@staging.internal", Some("online"));
    row("network-server-symbolic", "build-01", "ci@build-01 via bastion", Some("connecting"));
    row("network-server-symbolic", "nas.local", "admin@nas.local", Some("offline"));

    let add = gtk::Button::builder().css_classes(["flat", "shellship-favadd"]).build();
    add.set_child(Some(&adw::ButtonContent::builder().icon_name("starred-symbolic").label("Add “app” to Favorites").build()));
    let manage = gtk::Button::builder().label("Edit Favorites…").css_classes(["flat"]).build();

    let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).width_request(300).css_classes(["shellship-favorites"]).build();
    content.append(&gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).max_content_height(460).build());
    content.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    content.append(&add);
    content.append(&manage);

    let b = gtk::MenuButton::builder().tooltip_text("Favorites").popover(&gtk::Popover::builder().child(&content).build()).css_classes(["flat"]).build();
    if labelled {
        b.set_child(Some(&adw::ButtonContent::builder().icon_name("starred-symbolic").label("Favorites").build()));
        b.add_css_class("shellship-action");
    } else {
        b.set_icon_name("starred-symbolic");
    }
    b
}
