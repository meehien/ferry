//! Get Info's permissions and owners: what a form with a chmod text, a grid
//! of tick boxes and two names means for the selected items. The text is what
//! counts; the grid shows what it makes of the items. Nothing filled in
//! means that nothing changes.

use std::path::PathBuf;
use std::sync::Arc;

use shellship_core::attributes::{self, Bit, Change, Modes, Names, Target, mode_text};
use shellship_core::transfer::Progress;

use crate::jobs;
use crate::vfs::{FileEntry, Location};

/// What the user has filled in.
#[derive(Clone, Debug, Default)]
pub struct Form {
    pub user: String,
    pub group: String,
    /// "755", "u+rwX,go-w".
    pub mode: String,
    pub enclosed: bool,
    /// For the content of folders; empty: as the hints say.
    pub files: String,
    pub folders: String,
}

/// A bit of the grid, for all items together.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cell {
    Off,
    On,
    Mixed,
}

/// What a form shows besides its fields.
#[derive(Debug, PartialEq)]
pub struct View {
    /// By the number of the bit.
    pub cells: [Cell; 12],
    /// "0644 rw-r--r-- → 0755 rwxr-xr-x".
    pub preview: String,
    pub files_hint: String,
    pub folders_hint: String,
    /// Why it cannot be applied.
    pub problem: Option<String>,
    pub warning: Option<&'static str>,
    pub changes: bool,
}

/// The rows of the grid: a title, the bits for read, write, execute and the
/// special one, whose name and meaning follow.
pub const ROWS: [(&str, [usize; 4], &str, &str); 3] = [
    ("Owner", [8, 7, 6, 11], "Set user ID", "A program runs as the owner of its file"),
    ("Group", [5, 4, 3, 10], "Set group ID", "A program runs with the group of its file; what is made in a folder gets the group of the folder"),
    ("Others", [2, 1, 0, 9], "Sticky", "In this folder only owners can delete or rename their items"),
];
pub const COLUMNS: [&str; 3] = ["Read", "Write", "Execute"];

/// How the text of a mode is written.
pub const MODE_HELP: &str = "For example 755 or u+rwX,go-w. X is Execute for folders, and for files that have it already";

/// The selected items, as they are.
pub struct Sheet {
    items: Vec<jobs::Item>,
    links: Vec<bool>,
    modes: Vec<Option<u32>>,
    names: Names,
    /// What the items have in common, or empty.
    pub user: String,
    pub group: String,
}

/// A change of some items, ready to run.
pub struct Properties {
    items: Vec<Target<Location>>,
    change: Change,
    names: Names,
}

impl Sheet {
    /// For `entries` of the folder `dir`, or for `dir` itself without any.
    pub async fn load(dir: &Location, entries: &[FileEntry]) -> Result<Sheet, String> {
        let mut items = crate::fileops::items_in(dir, entries);
        let mut links: Vec<bool> = entries.iter().map(|e| e.is_link).collect();
        if items.is_empty() {
            items.push(jobs::Item { src: dir.clone(), is_dir: true, size: 0, target_name: dir.name() });
            links.push(false);
        }
        let paths: Vec<String> = items.iter().map(|i| i.src.path_string()).collect();
        // (user, group, mode, is a folder) of what each leads to.
        type Found = Option<(Option<u32>, Option<u32>, Option<u32>, bool)>;
        let (found, names): (Vec<Found>, Names) = match dir.server() {
            None => {
                let local: Vec<PathBuf> = items.iter().filter_map(|i| match &i.src { Location::Local(p) => Some(p.clone()), _ => None }).collect();
                crate::rt::blocking(move || {
                    use shellship_core::os::MetadataExt;
                    let found = local.iter().map(|p| p.metadata().ok().map(|m| (Some(m.uid()), Some(m.gid()), Some(m.mode()), m.is_dir()))).collect();
                    (found, attributes::local_names())
                })
                .await
            }
            Some(server) => {
                let conn = crate::conn::get(server).await?;
                crate::rt::run(async move {
                    let (attrs, names) = tokio::join!(conn.session.stat_many(&paths), attributes::remote_names(&conn.master, &conn.session));
                    let found = attrs.map_err(|e| format!("{e:#}"))?.into_iter().map(|a| a.map(|a| (a.uid, a.gid, a.permissions, a.is_dir()))).collect();
                    Ok::<_, String>((found, names))
                })
                .await?
            }
        };
        for (i, f) in items.iter_mut().zip(&found) {
            i.is_dir = f.as_ref().map_or(i.is_dir, |f| f.3);
        }
        let common = |id: fn(&(Option<u32>, Option<u32>, Option<u32>, bool)) -> Option<u32>| {
            let mut all = found.iter().map(|f| f.as_ref().and_then(id));
            let first = all.next().flatten()?;
            all.all(|i| i == Some(first)).then_some(first)
        };
        let (user, group) = (common(|f| f.0).map(|i| names.user(i)), common(|f| f.1).map(|i| names.group(i)));
        let modes = found.iter().map(|f| f.as_ref()?.2.map(|m| m & 0o7777)).collect();
        Ok(Sheet { items, links, modes, names, user: user.unwrap_or_default(), group: group.unwrap_or_default() })
    }

    /// The names to choose from.
    pub fn users(&self) -> Vec<String> {
        self.names.users.keys().cloned().collect()
    }

    pub fn groups(&self) -> Vec<String> {
        self.names.groups.keys().cloned().collect()
    }

    /// Is there a folder, whose content can be changed too?
    pub fn has_folder(&self) -> bool {
        self.items.iter().zip(&self.links).any(|(i, link)| i.is_dir && !link)
    }

    /// The modes after a change.
    fn after(&self, (files, folders): &(Modes, Modes)) -> Vec<Option<u32>> {
        self.items.iter().zip(&self.modes).map(|(i, m)| m.map(|m| if i.is_dir { folders } else { files }.apply(m))).collect()
    }

    fn cell(&self, bit: usize, modes: &(Modes, Modes)) -> Cell {
        let mut all = self.items.iter().zip(self.after(modes)).map(|(i, m)| match (if i.is_dir { modes.1 } else { modes.0 }.0[bit], m) {
            (Bit::On, _) => Cell::On,
            (Bit::Off, _) => Cell::Off,
            (_, Some(m)) if m >> bit & 1 == 1 => Cell::On,
            (_, Some(_)) => Cell::Off,
            (_, None) => Cell::Mixed,
        });
        let first = all.next().unwrap_or(Cell::Mixed);
        if all.all(|c| c == first) { first } else { Cell::Mixed }
    }

    pub fn view(&self, form: &Form) -> View {
        let modes = Modes::parse(&form.mode).unwrap_or_default();
        let change = self.change(form);
        let after = self.after(&modes);
        let same = |all: &[Option<u32>]| all.first().copied().flatten().filter(|_| all.iter().all(|m| *m == all[0])).map(|m| format!("{m:04o} {}", mode_text(m)));
        let preview = match (same(&self.modes), same(&after)) {
            (Some(a), Some(b)) if a != b => format!("{a} → {b}"),
            (_, Some(b)) => b,
            _ if self.modes.iter().all(Option::is_none) => "The server does not tell the permissions".into(),
            _ => "The items have different permissions".into(),
        };
        let closed = |m: u32| [6, 3, 0].iter().any(|s| m >> s & 5 == 4);
        let mut warn = self.items.iter().zip(&after).zip(&self.modes).any(|((i, a), b)| i.is_dir && a != b && a.is_some_and(closed));
        if let Ok(Change { enclosed: Some((_, folders)), .. }) = &change {
            warn |= [6, 3, 0].iter().any(|s| folders.0[*s] == Bit::Off && folders.0[s + 2] != Bit::Off);
        }
        View {
            cells: std::array::from_fn(|bit| self.cell(bit, &modes)),
            preview,
            files_hint: files_inside(&modes.0),
            folders_hint: form.mode.trim().into(),
            changes: change.as_ref().is_ok_and(|c| !c.is_empty()),
            problem: change.err(),
            warning: warn.then_some("Who may read a folder can only open it with Execute."),
        }
    }

    /// The text of the mode after a click on a tick box of the grid. A box
    /// for items that differ goes from "leave it" to on, off and back.
    pub fn click(&self, mode: &str, bit: usize) -> String {
        let mut modes = Modes::parse(mode).unwrap_or_default();
        let before = self.cell(bit, &Default::default());
        let next = match self.cell(bit, &modes) {
            Cell::Mixed => Bit::On,
            Cell::On => Bit::Off,
            Cell::Off if before == Cell::Mixed => Bit::Keep,
            Cell::Off => Bit::On,
        };
        // A number names all of the nine bits, also the ones that stay.
        let number = modes.0.0[..9].iter().chain(&modes.1.0[..9]).all(|b| matches!(b, Bit::On | Bit::Off));
        let as_before = matches!((next, before), (Bit::On, Cell::On) | (Bit::Off, Cell::Off));
        let value = match next {
            Bit::Keep if number && bit < 9 => Bit::On,
            _ if as_before && !number => Bit::Keep,
            n => n,
        };
        modes.0.0[bit] = value;
        modes.1.0[bit] = value;
        describe(&modes).unwrap_or_else(|| mode.into())
    }

    /// What the form asks for, or what is wrong with it.
    pub fn change(&self, form: &Form) -> Result<Change, String> {
        for (name, what) in [(&form.user, "user"), (&form.group, "group")] {
            if !name.trim().is_empty() && !Change::is_name(name.trim()) {
                return Err(format!("“{}” is not the name of a {what}", name.trim()));
            }
        }
        let modes = Modes::parse(&form.mode)?;
        let enclosed = if form.enclosed && self.has_folder() {
            let or = |text: &str, other: String| Modes::parse(if text.trim().is_empty() { &other } else { text });
            let files = or(&form.files, files_inside(&modes.0)).map_err(|e| format!("Files inside: {e}"))?.0;
            let folders = or(&form.folders, form.mode.clone()).map_err(|e| format!("Folders inside: {e}"))?.1;
            Some((files, folders))
        } else {
            None
        };
        Ok(Change { user: form.user.trim().into(), group: form.group.trim().into(), modes, enclosed })
    }

    /// Do it: at once for the items themselves (the result lists what failed),
    /// in the queue (None) when the content of folders is part of it.
    pub async fn apply(&self, form: &Form) -> Result<Option<Vec<String>>, String> {
        let change = self.change(form)?;
        if change.is_empty() {
            return Ok(Some(Vec::new()));
        }
        let queue = change.enclosed.is_some();
        let items = self.items.iter().zip(&self.links).map(|(i, l)| Target { path: i.src.clone(), is_dir: i.is_dir, is_link: *l }).collect();
        let p = Properties { items, change, names: self.names.clone() };
        if queue {
            jobs::add_properties(self.items.clone(), p);
            return Ok(None);
        }
        p.run(&Arc::default()).await.map(Some).map_err(|e| format!("{e:#}"))
    }
}

/// The text of a mode for the files inside, from the one for the item itself:
/// Execute only for files that have it already.
fn files_inside(m: &Modes) -> String {
    let mut files = *m;
    for i in [0, 3, 6] {
        if files.0[i] == Bit::On {
            files.0[i] = Bit::OnIfExecutable;
        }
    }
    files.0[9..].fill(Bit::Keep);
    let folders = Modes(files.0.map(|b| if b == Bit::OnIfExecutable { Bit::On } else { b }));
    describe(&(files, folders)).unwrap_or_else(|| files.text())
}

/// A text that means this for files and for folders, a short one if possible.
fn describe(modes: &(Modes, Modes)) -> Option<String> {
    let (files, folders) = modes;
    let on = |bits: std::ops::Range<usize>| bits.filter(|i| files.0[*i] == Bit::On).fold(0, |m, i| m | 1 << i);
    // All that differs from plain letters is found out by reading it back.
    let mut sets: Vec<(String, String)> = Vec::new();
    let mut rest = *files;
    for (who, s) in [('u', 6), ('g', 3), ('o', 0)] {
        if files.0[s..s + 3].contains(&Bit::Keep) {
            continue;
        }
        let mut letters = String::new();
        for (i, c) in [(s + 2, 'r'), (s + 1, 'w'), (s, 'x')] {
            match files.0[i] {
                Bit::On => letters.push(c),
                Bit::OnIfExecutable => letters.push('X'),
                _ => {}
            }
        }
        rest.0[s..s + 3].fill(Bit::Keep);
        match sets.iter_mut().find(|(_, l)| *l == letters) {
            Some((w, _)) => w.push(who),
            None => sets.push((who.into(), letters)),
        }
    }
    let set: Vec<String> = sets.into_iter().map(|(w, l)| format!("{}={l}", if w == "ugo" { "a" } else { &w })).chain(Some(rest.text()).filter(|t| !t.is_empty())).collect();
    // Execute off for files, and on for folders.
    let open: String = [('u', 6), ('g', 3), ('o', 0)].iter().filter(|(_, i)| files.0[*i] == Bit::Off && folders.0[*i] == Bit::On).map(|(c, _)| *c).collect();
    let candidates = [format!("{:03o}", on(0..9)), format!("{:04o}", on(0..12)), set.join(","), files.text(), format!("{},{open}+X", files.text())];
    candidates.into_iter().find(|t| Modes::parse(t).as_ref() == Ok(modes))
}

impl Properties {
    /// The list of what failed; an error when nothing was possible.
    pub async fn run(&self, progress: &Arc<Progress>) -> anyhow::Result<Vec<String>> {
        let (c, names, progress) = (self.change.clone(), self.names.clone(), progress.clone());
        let server = self.items.first().and_then(|i| i.path.server()).cloned();
        let Some(server) = server else {
            let items: Vec<_> = self.items.iter().map(|t| Target { path: PathBuf::from(match &t.path { Location::Local(p) => p.as_os_str(), Location::Remote { path, .. } => path.as_ref() }), is_dir: t.is_dir, is_link: t.is_link }).collect();
            return crate::rt::blocking(move || attributes::change_local(&items, &c, &names, &progress, &|| jobs::gate(&progress))).await;
        };
        let items: Vec<_> = self.items.iter().map(|t| Target { path: t.path.path_string(), is_dir: t.is_dir, is_link: t.is_link }).collect();
        let conn = crate::conn::get(&server).await.map_err(|e| anyhow::anyhow!("{e}"))?;
        crate::rt::run(async move { attributes::change_remote(&conn.master, &conn.session, &items, &c, &names, &progress).await }).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet(items: &[(bool, u32)]) -> Sheet {
        let item = |d: bool| jobs::Item { src: Location::Local("/x".into()), is_dir: d, size: 0, target_name: "x".into() };
        Sheet {
            items: items.iter().map(|i| item(i.0)).collect(),
            links: vec![false; items.len()],
            modes: items.iter().map(|i| Some(i.1)).collect(),
            names: Names::default(),
            user: String::new(),
            group: String::new(),
        }
    }

    fn form(mode: &str) -> Form {
        Form { mode: mode.into(), ..Form::default() }
    }

    #[test]
    fn the_grid_writes_the_text() {
        let s = sheet(&[(false, 0o644)]);
        assert_eq!(s.click("", 4), "g+w");
        assert_eq!(s.click("g+w", 4), "", "as it was");
        assert_eq!(s.click("g+w", 0), "g+w,o+x");
        assert_eq!(s.click("640", 2), "644");
        assert_eq!(s.click("0640", 11), "4640");
        assert_eq!(s.click("640", 11), "u=rw,g=r,o=,u+s");
        assert_eq!(s.click("u=rwX,go=rX", 1), "uo=rwX,g=rX");
        // Items that differ: leave it, on, off, leave it.
        let s = sheet(&[(false, 0o644), (true, 0o755)]);
        assert_eq!(s.view(&form("")).cells[0], Cell::Mixed);
        assert_eq!([s.click("", 0), s.click("o+x", 0), s.click("o-x", 0)], ["o+x", "o-x", ""]);
        assert_eq!(s.click("755", 0), "754");
        assert_eq!(s.click("a-x+X", 1), "o+w,a-x,ugo+X");
    }

    #[test]
    fn what_a_form_shows() {
        let s = sheet(&[(true, 0o750)]);
        let v = s.view(&form(""));
        assert_eq!((v.preview.as_str(), v.changes, v.problem, v.warning), ("0750 rwxr-x---", false, None, None));
        let v = s.view(&form("755"));
        assert_eq!((v.preview.as_str(), v.changes), ("0750 rwxr-x--- → 0755 rwxr-xr-x", true));
        assert_eq!((v.files_hint.as_str(), v.folders_hint.as_str()), ("u=rwX,go=rX", "755"));
        assert_eq!(s.view(&form("g+wxs")).files_hint, "g+X,g+w");
        assert!(s.view(&form("644")).warning.is_some());
        assert!(s.view(&form("u+q")).problem.is_some());
        assert!(!s.view(&form("750")).preview.contains('→'));
        let mut f = Form { enclosed: true, folders: "644".into(), ..form("755") };
        assert!(s.view(&f).warning.is_some());
        f.folders.clear();
        f.files = "z".into();
        assert!(s.view(&f).problem.unwrap().starts_with("Files inside"));
        f.files.clear();
        f.user = "a b".into();
        assert!(s.change(&f).is_err());
        f.user = " www ".into();
        let c = s.change(&f).unwrap();
        assert_eq!(c.user, "www");
        assert_eq!(c.enclosed.unwrap().0.apply(0o600), 0o644);
        assert_eq!(c.enclosed.unwrap().1.apply(0o700), 0o755);
        assert_eq!(sheet(&[(false, 0o644)]).change(&f).unwrap().enclosed, None, "no folder");
        assert_eq!(sheet(&[(false, 0o644), (false, 0o600)]).view(&form("")).preview, "The items have different permissions");
    }
}
