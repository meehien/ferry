//! ShellShip's icons as widgets: lines in the colour of the text around them, sharp at any size.

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gio, glib, graphene, gsk};
use shellship_ui::draw::Colour;
use shellship_ui::look;

use crate::theme;

/// The usual size of an icon on a button.
pub const SIZE: i32 = 18;

mod imp {
    use super::*;
    use std::cell::{Cell, RefCell};

    #[derive(Default)]
    pub struct LineIcon {
        pub path: RefCell<Option<gsk::Path>>,
        pub size: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for LineIcon {
        const NAME: &'static str = "ShellShipLineIcon";
        type Type = super::LineIcon;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for LineIcon {}

    impl WidgetImpl for LineIcon {
        fn measure(&self, _: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
            (self.size.get(), self.size.get(), -1, -1)
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let (me, size) = (self.obj(), self.size.get() as f32);
            let Some(path) = &*self.path.borrow() else { return };
            let stroke = gsk::Stroke::new(look::WIDTH);
            stroke.set_line_cap(gsk::LineCap::Round);
            stroke.set_line_join(gsk::LineJoin::Round);
            snapshot.save();
            snapshot.translate(&graphene::Point::new((me.width() as f32 - size) / 2.0, (me.height() as f32 - size) / 2.0));
            // They are drawn on a grid of 24.
            snapshot.scale(size / 24.0, size / 24.0);
            snapshot.append_stroke(path, &stroke, &me.color());
            snapshot.restore();
        }
    }
}

glib::wrapper! {
    pub struct LineIcon(ObjectSubclass<imp::LineIcon>) @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

/// ShellShip's own icon of another size.
pub fn small(name: &str, size: i32) -> gtk::Widget {
    let w: LineIcon = glib::Object::builder().property("halign", gtk::Align::Center).property("valign", gtk::Align::Center).build();
    w.imp().size.set(size);
    w.imp().path.replace(look::path(name).and_then(|d| gsk::Path::parse(d).ok()));
    w.upcast()
}

/// What a picture is called in the icon theme, if it is one of those there.
fn in_theme(name: &str) -> Option<&str> {
    (name.ends_with("-symbolic") || look::FILES.contains(&name)).then_some(name)
}

/// The desktop's picture for one of ShellShip's.
fn of_desktop(name: &str) -> Option<&'static str> {
    DESKTOP.iter().find(|d| d.0 == name).map(|d| d.1)
}

/// The picture of a file, a place, a tab or a job: one of the desktop where it has it.
pub fn image(name: &str, colour: Option<Colour>, size: i32) -> gtk::Widget {
    let w: gtk::Widget = if name == "folder" {
        gtk::Image::builder().icon_name(theme::folder_icon()).pixel_size(size).build().upcast()
    } else if let Some(own) = in_theme(name) {
        gtk::Image::builder().icon_name(own).pixel_size(size).build().upcast()
    } else {
        small(name, size)
    };
    if let Some(c) = colour {
        w.add_css_class(&theme::tint(c));
    }
    w
}

/// The picture of a button of a window, as the desktop draws it.
pub fn sign(name: &str) -> gtk::Image {
    gtk::Image::from_icon_name(in_theme(name).or_else(|| of_desktop(name)).unwrap_or(name))
}

/// The same as a file, for what only takes these (the tabs).
pub fn file(name: &str, colour: Colour) -> Option<gio::Icon> {
    if let Some(own) = in_theme(name) {
        return Some(gio::ThemedIcon::new(own).upcast());
    }
    let colour = format!("#{:02x}{:02x}{:02x}", colour.r, colour.g, colour.b);
    let dir = glib::user_cache_dir().join("shellship").join("icons");
    let path = dir.join(format!("sign-{name}-{}.svg", colour.trim_start_matches('#')));
    if !path.exists() {
        std::fs::create_dir_all(&dir).ok()?;
        std::fs::write(&path, look::svg(name, &colour)?).ok()?;
    }
    Some(gio::FileIcon::new(&gio::File::for_path(path)).upcast())
}

/// An icon of the toolbar: ShellShip's, or the desktop's one for it when the user prefers these.
pub fn icon(name: &str) -> gtk::Widget {
    match in_theme(name).or_else(|| of_desktop(name).filter(|_| look::desktop_icons())) {
        Some(d) => gtk::Image::from_icon_name(d).upcast(),
        None => small(name, SIZE),
    }
}

const DESKTOP: &[(&str, &str)] = &[
    ("sidebar", "sidebar-show-symbolic"),
    ("back", "go-previous-symbolic"),
    ("forward", "go-next-symbolic"),
    ("folder-up", "go-up-symbolic"),
    ("view-list", "view-list-symbolic"),
    ("view-icons", "view-grid-symbolic"),
    ("view-columns", "shellship-view-columns-symbolic"),
    ("search", "system-search-symbolic"),
    ("star", "starred-symbolic"),
    ("connect", "network-server-symbolic"),
    ("server", "network-server-symbolic"),
    ("disconnect", "media-eject-symbolic"),
    ("terminal", "utilities-terminal-symbolic"),
    ("edit-file", "document-edit-symbolic"),
    ("code", "shellship-code-symbolic"),
    ("sync", "shellship-sync-symbolic"),
    ("copy", "edit-copy-symbolic"),
    ("move", "edit-cut-symbolic"),
    ("new-folder", "folder-new-symbolic"),
    ("trash", "user-trash-symbolic"),
    ("info", "document-properties-symbolic"),
    ("eye", "view-reveal-symbolic"),
    ("link", "insert-link-symbolic"),
    ("differences", "view-dual-symbolic"),
    ("swap", "object-flip-horizontal-symbolic"),
    ("filter", "edit-find-symbolic"),
    ("reload", "view-refresh-symbolic"),
    ("add", "list-add-symbolic"),
    ("transfers", "shellship-activities-symbolic"),
    ("key", "shellship-key-symbolic"),
    ("settings", "emblem-system-symbolic"),
    ("run", "system-run-symbolic"),
    ("menu", "open-menu-symbolic"),
    ("play", "media-playback-start-symbolic"),
    ("pause", "media-playback-pause-symbolic"),
    ("stop", "process-stop-symbolic"),
    ("close", "window-close-symbolic"),
    ("check", "shellship-done-symbolic"),
    ("error", "shellship-failed-symbolic"),
    ("warning", "dialog-warning-symbolic"),
    ("save", "document-save-symbolic"),
    ("more", "view-more-symbolic"),
    ("list", "view-list-symbolic"),
    ("edit", "document-edit-symbolic"),
    ("minus", "list-remove-symbolic"),
    ("up", "go-up-symbolic"),
    ("down", "go-down-symbolic"),
    ("reset", "edit-undo-symbolic"),
    ("pin", "view-pin-symbolic"),
    ("question", "dialog-question-symbolic"),
];

#[cfg(test)]
mod tests {
    use shellship_ui::look;

    #[test]
    fn each_has_one_of_the_desktop() {
        let unknown: Vec<_> = super::DESKTOP.iter().filter(|(n, _)| look::path(n).is_none()).collect();
        assert!(unknown.is_empty(), "{unknown:?}");
    }

    #[test]
    fn all_can_be_drawn() {
        for (name, lines) in look::LINES {
            assert!(gtk::gsk::Path::parse(lines).is_ok(), "{name}");
        }
    }
}
