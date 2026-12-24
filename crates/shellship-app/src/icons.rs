//! ShellShip's icons (icons.rs of shellship-model) as widgets: lines in the colour of the text around them, sharp at any size.

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gio, glib, graphene, gsk};
use shellship_model::signs::Sign;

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
            let stroke = gsk::Stroke::new(shellship_model::icons::WIDTH as f32);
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
    w.imp().path.replace(shellship_model::icons::path(name).and_then(|d| gsk::Path::parse(d).ok()));
    w.upcast()
}

/// The icon of a connection or favorite, in its colour. `usual`: the one of the desktop when it has none.
pub fn sign(sign: &Sign, usual: &str, size: i32) -> gtk::Widget {
    let w: gtk::Widget = if sign.icon.is_empty() { gtk::Image::from_icon_name(usual).upcast() } else { small(&sign.icon, size) };
    if !sign.colour.is_empty() {
        w.add_css_class(&format!("tint-{}", sign.colour));
    }
    w
}

/// The same as a file, for what only takes these (the tabs). `text`: the colour of an icon that has none.
pub fn file(sign: &Sign, text: &str) -> Option<gio::Icon> {
    let colour = sign.rgb().unwrap_or(text);
    let dir = glib::user_cache_dir().join("shellship").join("icons");
    let path = dir.join(format!("sign-{}-{}.svg", sign.icon, colour.trim_start_matches('#')));
    if !path.exists() {
        std::fs::create_dir_all(&dir).ok()?;
        std::fs::write(&path, shellship_model::icons::svg(&sign.icon, colour)?).ok()?;
    }
    Some(gio::FileIcon::new(&gio::File::for_path(path)).upcast())
}

/// An icon by its name in icons.rs: ShellShip's, or the desktop's one for it when the user prefers these.
pub fn icon(name: &str) -> gtk::Widget {
    let of_desktop = shellship_model::settings::peek(|s| s.toolbar.desktop_icons).then(|| DESKTOP.iter().find(|d| d.0 == name)).flatten();
    if let Some((_, desktop)) = of_desktop {
        return gtk::Image::from_icon_name(desktop).upcast();
    }
    small(name, SIZE)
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
    ("server", "network-workgroup-symbolic"),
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
    ("add", "tab-new-symbolic"),
    ("transfers", "shellship-activities-symbolic"),
    ("key", "shellship-key-symbolic"),
    ("settings", "emblem-system-symbolic"),
    ("run", "system-run-symbolic"),
    ("menu", "open-menu-symbolic"),
];

#[cfg(test)]
mod tests {
    #[test]
    fn each_has_one_of_the_desktop() {
        let unknown: Vec<_> = super::DESKTOP.iter().filter(|(n, _)| shellship_model::icons::path(n).is_none()).collect();
        assert!(unknown.is_empty(), "{unknown:?}");
        for i in shellship_model::toolbar::items() {
            let drawn = ["space", "flex-space", "separator"].contains(&i.icon);
            assert!(drawn || super::DESKTOP.iter().any(|(n, _)| *n == i.icon), "{}", i.icon);
        }
    }

    #[test]
    fn all_can_be_drawn() {
        for (name, lines) in shellship_model::icons::LINES {
            assert!(gtk::gsk::Path::parse(lines).is_ok(), "{name}");
        }
    }
}
