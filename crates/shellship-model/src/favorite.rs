//! Add to Favorites and Edit Favorite: a name, and a folder or one for each pane.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::options::{Row, Shape};
use crate::places;
use crate::tool::{self, News, Tell, Tool};
use crate::vfs::Location;

pub struct Favorite {
    /// The one that is edited; None: a new one.
    old: Option<String>,
    name: RefCell<String>,
    /// One of its own, or "".
    icon: RefCell<String>,
    /// The folders of the left and the right pane as they are typed.
    sides: [RefCell<String>; 2],
    /// Of a new one: the pane that is used.
    active: Cell<usize>,
}

impl Favorite {
    /// For the folders that the panes show.
    pub fn add(panes: [&Location; 2], active: usize) -> Rc<dyn Tool> {
        Rc::new(Favorite { old: None, name: RefCell::default(), icon: RefCell::default(), sides: panes.map(|l| RefCell::new(places::written(l))), active: Cell::new(active.min(1)) })
    }

    pub fn edit(id: &str) -> Option<Rc<dyn Tool>> {
        let (loc, right) = places::decode(id)?;
        let name = places::places().into_iter().find(|p| p.id() == id).map(|p| p.name).unwrap_or_default();
        let icon = crate::settings::peek(|s| s.favorite_icons.get(id).cloned()).unwrap_or_default();
        let sides = [RefCell::new(places::written(&loc)), RefCell::new(right.as_ref().map(places::written).unwrap_or_default())];
        Some(Rc::new(Favorite { old: Some(id.into()), name: RefCell::new(name), icon: RefCell::new(icon), sides, active: Cell::new(0) }))
    }

    /// What the form says.
    fn read(&self) -> Result<(Location, Option<Location>), &'static str> {
        let all: Vec<String> = self.sides.iter().map(|s| s.borrow().clone()).filter(|t| !t.trim().is_empty()).collect();
        match all.as_slice() {
            [] => Err("Enter a folder."),
            [one] => Ok((places::read(one)?, None)),
            [left, right, ..] => Ok((places::read(left)?, Some(places::read(right)?))),
        }
    }
}

impl Tool for Favorite {
    fn title(&self) -> String {
        if self.old.is_some() { "Edit Favorite" } else { "Add to Favorites" }.into()
    }

    fn rows(&self) -> Vec<Row> {
        let usual = self.read().map(|(l, r)| places::default_name(&l, r.as_ref())).unwrap_or_default();
        // Of a folder on a server it is the one of the connection.
        let icon = match self.read() {
            Ok((_, Some(_))) => "panes".into(),
            Ok((l, None)) => l.server().map_or("folder-line".into(), |s| Some(crate::sites::value(&s.label(), "icon")).filter(|i| !i.is_empty()).unwrap_or_else(|| "folder-remote".into())),
            Err(_) => "folder-line".into(),
        };
        let folder = |id: &str, title: &str, value: &RefCell<String>| {
            tool::row(id, title, "", Shape::File { hint: "Empty: only the other folder".into(), folder: true, keys: false }, value.borrow().clone())
        };
        vec![tool::text("name", "Name", "", &usual, &self.name.borrow()), tool::row("icon", "Icon", "", Shape::Icon { usual: icon }, self.icon.borrow().clone()), folder("left", "Left pane", &self.sides[0]), folder("right", "Right pane", &self.sides[1])]
    }

    fn set(&self, id: &str, value: &str) {
        let field = match id {
            "left" => &self.sides[0],
            "right" => &self.sides[1],
            "icon" => &self.icon,
            _ => &self.name,
        };
        *field.borrow_mut() = value.into();
    }

    fn buttons(&self) -> Vec<(&'static str, &'static str, bool)> {
        match &self.old {
            Some(id) => vec![("up", "Move Up", places::can_move(id, -1)), ("down", "Move Down", places::can_move(id, 1)), ("remove", "Remove", true)],
            None => vec![("one", "Only This Folder", self.sides.iter().all(|s| !s.borrow().trim().is_empty()))],
        }
    }

    fn act(self: Rc<Self>, id: &str, _lines: &[usize], tell: &Tell) {
        match (id, &self.old) {
            ("one", _) => {
                self.sides[1 - self.active.get()].borrow_mut().clear();
                tell(News::Options);
            }
            ("up", Some(old)) => places::shift(old, -1),
            ("down", Some(old)) => places::shift(old, 1),
            ("remove", Some(old)) => {
                places::remove(old);
                return tell(News::Close);
            }
            _ => {}
        }
        tell(News::Changed);
    }

    fn status(&self) -> String {
        self.read().err().unwrap_or_default().into()
    }

    fn button(&self) -> (String, bool) {
        (if self.old.is_some() { "Save" } else { "Add" }.into(), self.read().is_ok())
    }

    fn press(self: Rc<Self>, tell: Tell) {
        let Ok((loc, right)) = self.read() else { return };
        places::save(self.old.as_deref(), &places::encode(&loc, right.as_ref()), &self.name.borrow(), &self.icon.borrow());
        tell(News::Close);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings;

    #[test]
    fn a_pair_and_one_folder() {
        crate::sites::tests::alone("", |_| {
            let at = |s: &str| Location::decode(s).unwrap();
            let nothing: Tell = Rc::new(|_| {});
            let stored = || settings::peek(|s| (s.favorites.clone(), s.favorite_names.values().cloned().collect::<Vec<_>>()));
            let (here, there) = (at(if cfg!(windows) { r"local|C:\srv" } else { "local|/srv" }), at("sftp|web||/www"));
            let f = Favorite::add([&here, &there], 1);
            // Whatever the folders are, the usual icon is there to be drawn.
            let usual = |f: &Rc<dyn Tool>| match f.row_of("icon").unwrap().kind {
                Shape::Icon { usual } => usual,
                _ => String::new(),
            };
            assert!([Favorite::add([&here, &there], 0), Favorite::edit(&here.encode()).unwrap(), Favorite::edit(&there.encode()).unwrap()].iter().all(|f| crate::icons::path(&usual(f)).is_some()));
            f.set("name", "Website");
            f.set("icon", "nvr");
            f.clone().press(nothing.clone());
            let id = places::encode(&here, Some(&there));
            assert_eq!(stored(), (vec![id.clone()], vec!["Website".to_string()]));
            let f = Favorite::add([&here, &there], 1);
            f.clone().act("one", &[], &nothing);
            assert!(!f.buttons()[0].2 && f.row_of("left").unwrap().value.is_empty());
            f.press(nothing.clone());
            assert_eq!(stored().0, [id.clone(), there.encode()]);

            let f = Favorite::edit(&id).unwrap();
            assert_eq!((f.row_of("name").unwrap().value, f.row_of("icon").unwrap().value), ("Website".into(), "nvr".into()));
            assert_eq!(places::places().into_iter().find(|p| p.id() == id).unwrap().sign.icon, "nvr");
            f.clone().act("down", &[], &nothing);
            assert_eq!(stored().0, [there.encode(), id.clone()]);
            f.set("right", "www");
            assert!(!f.button().1 && !f.status().is_empty());
            f.set("right", "");
            f.press(nothing.clone());
            assert_eq!(stored(), (vec![there.encode(), here.encode()], vec!["Website".to_string()]));
            Favorite::edit(&here.encode()).unwrap().act("remove", &[], &nothing);
            assert_eq!(stored().0, [there.encode()]);
        });
    }
}
