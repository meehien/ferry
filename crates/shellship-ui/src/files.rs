//! What is done with files: copy, move, delete, create, rename, the clipboard
//! and dragging. shellship-model does the work; here are the questions.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::rc::Rc;

use shellship_model::clipboard::{self, Pasted};
use shellship_model::copying::Form;
use shellship_model::edit::{self, With};
use shellship_model::exec::{self, spawn_local};
use shellship_model::fileops::{self, Resolve, Start};
use shellship_model::jobs::{self, Item, Op};
use shellship_model::secrets::LocalFuture;
use shellship_model::vfs::Location;

use crate::app::{PANES, app};
use crate::draw::{self, Panes};
use crate::{Front, for_gtk, front};
use crate::list::Tab;
use crate::sheet::btn;
use crate::sheets::ask::{self, Ask, Field, ask};
use crate::sheets::tool;
use crate::system::{Offer, system};

fn toast(text: &str) {
    app().toast(text);
}

/// Copy or move to the other pane.
pub fn to_other(is_move: bool) {
    let (src, dst) = (app().tab(), app().other().tab());
    let items = src.items();
    if items.is_empty() {
        // GTK says the same for both.
        return toast(if is_move && front() != Front::Gtk { "Select files or folders to move first" } else { "Select files or folders to copy first" });
    }
    transfer(items, &dst.loc(), dst.all_names(), is_move, None);
}

/// The same with options for this copy alone.
pub fn with_options() {
    let (src, dst) = (app().tab(), app().other().tab());
    let items = src.items();
    if items.is_empty() {
        return toast("Select files or folders to copy first");
    }
    let (dest, taken) = (dst.loc(), dst.all_names());
    crate::sheets::small::copying(Form::new(&items, &dest), move |form| transfer(items.clone(), &dest, taken.clone(), false, Some(form)));
}

/// Into a folder that is typed or chosen.
pub fn to_folder(is_move: bool) {
    let t = app().tab();
    let items = t.items();
    if items.is_empty() {
        return toast("Select files or folders first");
    }
    let tabs = std::iter::once(app().other().tab()).chain(app().tabs()).map(|t| t.loc()).collect();
    tool::open(shellship_model::copyto::CopyTo::open(&t.loc(), items, tabs, is_move));
}

pub fn transfer(items: Vec<Item>, dest: &Location, taken: HashSet<String>, is_move: bool, form: Option<&Form>) {
    started(fileops::transfer(items, dest, taken, is_move, form));
}

/// Say why nothing started, or ask about names that are taken.
fn started(start: Start) {
    let q = match start {
        Start::Refuse(why) => return toast(&why),
        Start::Nothing | Start::Queued => return,
        Start::Ask(q) => q,
    };
    spawn_local(async move {
        let older = q.older().then(|| btn("older", "Replace Older"));
        let mut buttons = vec![btn("cancel", "Cancel"), btn("skip", "Skip")];
        if front() == Front::Gtk {
            // What cannot be undone has the colour, and comes last.
            buttons.push(btn("keep", "Keep Both").usual());
            buttons.extend(older);
            buttons.push(btn("replace", "Replace").danger());
        } else {
            buttons.push(btn("replace", "Replace"));
            buttons.extend(older);
            buttons.push(btn("keep", "Keep Both").primary());
        }
        let answer = ask(Ask::new(&q.heading, &q.text, buttons).within("Names Already Taken", "question")).await.map(|a| a.button);
        q.answer(match answer.as_deref() {
            Some("skip") => Resolve::Skip,
            Some("keep") => Resolve::KeepBoth,
            Some("older") => Resolve::Older,
            Some("replace") => Resolve::Replace,
            _ => return,
        });
    });
}

pub fn duplicate() {
    let t = app().tab();
    if let Start::Refuse(why) = fileops::duplicate(t.items(), &t.loc(), t.all_names()) {
        toast(&why);
    }
}

pub fn delete(permanent: bool) {
    let t = app().tab();
    let entries = t.chosen();
    if entries.is_empty() {
        return;
    }
    let (items, names) = (t.items(), entries.into_iter().map(|e| e.name).collect::<Vec<_>>());
    let (trash, question) = fileops::delete_plan(&names, &t.loc(), permanent);
    let Some((title, text, button)) = question else {
        jobs::add(Op::Delete, items, None, trash);
        return;
    };
    spawn_local(async move {
        let yes = btn("delete", button).danger().pictured(if trash { "user-trash" } else { "edit-delete" });
        if ask(Ask::sure(&title, &text, yes).within("Delete", "warning")).await.is_some_and(|a| a.button == "delete") {
            jobs::add(Op::Delete, items, None, trash);
        }
    });
}

/// `stem`: the part before the extension is selected. `rename`: it must be another name.
async fn ask_name(dir: Location, title: &str, button: &str, initial: String, rename: bool, stem: bool, taken: HashSet<String>) -> Option<String> {
    let part = if stem { initial.rfind('.').filter(|i| *i > 0).unwrap_or(0) } else { 0 };
    let mut q = Ask::new(title, "", vec![btn("cancel", "Cancel"), btn("ok", button).primary()]);
    let first = initial.clone();
    let check = move |t: &str| {
        let problem = fileops::name_problem(&dir, t, &first, rename, &taken);
        (problem.filter(|_| !t.is_empty()).map(str::to_string), problem.is_none() && !(rename && t == first))
    };
    q.field = Some(Field { value: initial, part, secret: false, check: Some(Box::new(check)) });
    ask(q).await.filter(|a| a.button == "ok").map(|a| a.text.trim().to_string()).filter(|t| !t.is_empty())
}

type Made = Pin<Box<dyn Future<Output = Result<(), String>>>>;

/// Ask for a name in the folder that is shown, and make what has it.
fn create(title: &'static str, suggest: fn(&Location, &HashSet<String>) -> String, make: impl FnOnce(Location, String) -> Made + 'static) {
    let t = app().tab();
    spawn_local(async move {
        let (dir, taken) = (t.loc(), t.all_names());
        let first = suggest(&dir, &taken);
        let Some(name) = ask_name(dir.clone(), title, "Create", first, false, false, taken).await else { return };
        match make(dir, name.clone()).await {
            Ok(()) => t.browser.reload_selecting(&name),
            Err(e) => toast(&format!("Can't create “{name}”: {e}")),
        }
    });
}

pub fn new_folder() {
    create("New Folder", fileops::new_folder_name, |dir, name| Box::pin(async move { fileops::make_folder(&dir.join(&name)).await }));
}
pub fn new_file() {
    create("New File", fileops::new_file_name, |dir, name| Box::pin(async move { fileops::make_file(&dir.join(&name)).await }));
}
pub fn new_folder_with() {
    let items = app().tab().items();
    if items.is_empty() {
        return toast("Select files or folders first");
    }
    create("New Folder With Selection", fileops::new_folder_name, move |dir, name| Box::pin(async move { fileops::make_folder_with(&dir, &name, items).await }));
}

pub fn new_link() {
    let t = app().tab();
    let to = match t.chosen().as_slice() {
        [one] => Some(t.loc().join(&one.name)),
        _ => None,
    };
    tool::open(shellship_model::links::Link::new(&t.loc(), to.as_ref(), t.all_names()));
}

/// The link that is selected alone.
fn link() -> Option<(Rc<Tab>, String)> {
    let t = app().tab();
    match t.chosen().as_slice() {
        [one] if one.is_link => Some((t.clone(), one.name.clone())),
        _ => {
            toast("Select a symbolic link first");
            None
        }
    }
}

pub fn change_link() {
    let Some((t, name)) = link() else { return };
    spawn_local(async move {
        let dir = t.loc();
        match fileops::link_target(&dir.join(&name)).await {
            Ok(target) => tool::open(shellship_model::links::Link::change(&dir, &name, target)),
            Err(e) => toast(&format!("Can't read “{name}”: {e}")),
        }
    });
}

pub fn show_original() {
    let Some((t, name)) = link() else { return };
    spawn_local(async move {
        match fileops::original(&t.loc().join(&name)).await {
            Ok((dir, name)) => t.browser.navigate_selecting(dir, &name),
            Err(e) => toast(&e),
        }
    });
}

pub fn rename() {
    let t = app().tab();
    let all = t.chosen();
    let [one] = all.as_slice() else {
        if all.is_empty() {
            toast("Select a file or folder to rename");
        } else {
            tool::open(shellship_model::renames::Renames::open(&t.loc(), all, t.all_names()));
        }
        return;
    };
    let (old, is_dir) = (one.name.clone(), one.is_dir);
    spawn_local(async move {
        let dir = t.loc();
        let Some(new) = ask_name(dir.clone(), &format!("Rename “{old}”"), "Rename", old.clone(), true, !is_dir, t.all_names()).await else { return };
        match fileops::rename(&dir, &old, &new).await {
            Ok(()) => t.browser.reload_selecting(&new),
            Err(e) => toast(&format!("Can't rename “{old}”: {e}")),
        }
    });
}

pub fn compress() {
    let t = app().tab();
    let all = t.chosen();
    if all.is_empty() {
        return toast("Select files or folders first");
    }
    tool::open(shellship_model::archives::Compress::open(&t.loc(), all, t.all_names()));
}

pub fn extract() {
    let t = app().tab();
    if !shellship_model::archives::extract(&t.loc(), &t.chosen()) {
        toast("Select an archive first");
    }
}

/// The selected files, without folders.
fn files(t: &Tab) -> Vec<Location> {
    t.chosen().iter().filter(|e| !e.is_dir).map(|e| t.loc().join(&e.name)).collect()
}

pub fn compare() {
    let (a, b) = (app().tab(), app().other().tab());
    let same = |name: &str| b.browser.entries().iter().any(|e| !e.is_dir && e.name == name).then(|| b.loc().join(name));
    match edit::pair(&files(&a), &files(&b), same) {
        Ok(two) => open_with(two, With::Compare),
        Err(why) => toast(why),
    }
}

pub fn open_with(files: Vec<Location>, with: With) {
    let ui: Rc<dyn edit::EditUi> = crate::host::hands();
    edit::open(&ui, files, with);
}

pub fn open_in_default() {
    let all = files(&app().tab());
    if all.is_empty() {
        // GTK says the same wherever a file is missing, also below.
        return toast(for_gtk("Select a file to open", "Select a file first"));
    }
    open_with(all, With::DefaultApp);
}

pub fn edit_selected() {
    let all = files(&app().tab());
    if all.is_empty() {
        return toast(for_gtk("Select a file to open", "Select a file to edit"));
    }
    open_with(all, With::Editor);
}

pub fn choose_program() {
    let all = files(&app().tab());
    if all.is_empty() {
        return toast("Select a file first");
    }
    tool::open(shellship_model::programs::OpenWith::open(all));
}

/// Go into a folder, or open files as the settings say.
pub fn open_selected() {
    let t = app().tab();
    if t.toggle_current() {
        return;
    }
    let all = t.chosen();
    match all.as_slice() {
        [] if t.entry(t.current()).is_some_and(|e| e.is_parent_row()) => t.browser.up(),
        [] => {}
        [one] if one.is_dir => t.browser.navigate(t.loc().join(&one.name)),
        _ => {
            let edit = shellship_model::settings::peek(|s| s.double_click == "edit");
            let dir = t.loc();
            let files = files(&t);
            if !files.is_empty() {
                open_with(files, if edit { With::Editor } else { With::DefaultApp });
            }
            for e in all.iter().filter(|e| e.is_dir) {
                app().pane().open(dir.join(&e.name));
            }
        }
    }
}

pub fn open_row(n: usize) {
    let t = app().tab();
    let Some(e) = t.entry(n) else { return };
    if e.is_parent_row() {
        t.browser.up();
    } else {
        t.set_chosen([e.name]);
        open_selected();
    }
}

/// The selected folders of the active tab, or its own.
#[must_use]
pub fn folders() -> Vec<Location> {
    let t = app().tab();
    let all: Vec<Location> = t.chosen().iter().filter(|e| e.is_dir).map(|e| t.loc().join(&e.name)).collect();
    if all.is_empty() { vec![t.loc()] } else { all }
}

/// Run a command of the user on what is selected.
pub fn command(id: &str) {
    let t = app().tab();
    let dir = t.loc();
    let items = t.chosen().iter().map(|e| shellship_model::commands::Item { place: dir.join(&e.name), is_dir: e.is_dir }).collect();
    let ui: Rc<dyn shellship_model::commands::CommandUi> = crate::host::hands();
    shellship_model::commands::run(&ui, id, &dir, items);
}

// ---- the clipboard ------------------------------------------------------------------------------

pub fn copy_text(text: &str) {
    system().copy_text(text);
}

fn local(items: &[Item]) -> Vec<PathBuf> {
    items.iter().filter_map(|i| if let Location::Local(p) = &i.src { Some(p.clone()) } else { None }).collect()
}

/// The selected files, for other programs too.
pub fn to_clipboard(cut: bool) {
    let items = app().tab().items();
    if items.is_empty() {
        return toast("Select files or folders first");
    }
    let files = Some(local(&items)).filter(|l| l.len() == items.len()).unwrap_or_default();
    let text = items.iter().map(|i| i.src.uri()).collect::<Vec<_>>().join("\n");
    if !system().offer(Offer { forms: clipboard::offer(&items, cut), files, text, cut }) {
        return toast("The clipboard is in use by another program");
    }
    let what = if let [one] = items.as_slice() { format!("“{}”", one.target_name) } else { format!("{} items", items.len()) };
    toast(&format!("{} {what}. Paste with {}", if cut { "Cut" } else { "Copied" }, crate::menu::keys("Ctrl+V")));
}

/// Files into the folder that is shown, or go to a path or URL.
pub fn paste() {
    let t = app().tab();
    system().read_clipboard(Box::new(move |form| pasted(&t, clipboard::paste(form, &t.loc()))));
}

fn pasted(t: &Rc<Tab>, what: Pasted) {
    match what {
        Pasted::Items(items, cut) => {
            let start = clipboard::insert(items, cut, &t.loc(), t.all_names());
            // What was cut is moved once.
            if cut && matches!(start, Start::Queued | Start::Ask(_)) {
                system().clear_clipboard();
            }
            started(start);
        }
        Pasted::Place(place) => {
            let t = t.clone();
            spawn_local(async move {
                match clipboard::resolve(place).await {
                    Ok((dir, Some(name))) => t.browser.navigate_selecting(dir, &name),
                    Ok((dir, None)) => t.browser.navigate(dir),
                    Err(e) => toast(&e),
                }
            });
        }
        Pasted::Nothing => toast("The clipboard has no files, path or URL"),
    }
}

/// "name", "path" or "url" of what is selected, or of the folder.
pub fn copy_as(what: &str) {
    let t = app().tab();
    let (dir, all) = (t.loc(), t.chosen());
    let one = |l: &Location| match what {
        "name" => l.name(),
        "url" => l.uri(),
        _ => l.display(),
    };
    let texts: Vec<String> = if all.is_empty() { vec![one(&dir)] } else { all.iter().map(|e| one(&dir.join(&e.name))).collect() };
    copy_text(&texts.join("\n"));
    let word = match what {
        "name" => "Name",
        "url" => "URL",
        _ => "Path",
    };
    // Qt says what was copied, not how many.
    toast(&format!("{word}{} copied", if texts.len() > 1 && !crate::qt() { "s" } else { "" }));
}

// ---- dragging -------------------------------------------------------------------------------------

/// What is being dragged: from which pane.
#[derive(Clone)]
struct Drag {
    from: usize,
    items: Vec<Item>,
}

thread_local! {
    static DRAG: RefCell<Option<Drag>> = const { RefCell::new(None) };
}

/// The pane at a place of the window.
#[must_use]
pub fn pane_at(x: f32, y: f32) -> Option<usize> {
    let a = app();
    let (ax, ay, w, h) = a.screen().area();
    let (dx, dy) = (x - ax, y - ay);
    if dx < 0.0 || dy < 0.0 || dx > w || dy > h {
        return None;
    }
    Some(match Panes::now() {
        Panes::One => a.active(),
        Panes::Stacked => usize::from(dy > h * a.share()),
        Panes::Side => usize::from(dx > w * a.share()),
    })
}

fn picked(from: usize, row: Option<usize>) -> Option<Drag> {
    let t = app().panes()[from].tab();
    t.entry(row?).filter(|e| !e.is_parent_row())?;
    Some(Drag { from, items: t.items() })
}

/// The desktop drags the files itself, onto the panes as well: until this returns.
pub fn lift(from: usize, row: usize) {
    let Some(d) = picked(from, Some(row)) else { return };
    let files = local(&d.items);
    DRAG.set(Some(d));
    if let Err(e) = system().drag(files) {
        toast(&e);
    }
    end_drag();
}

/// The pointer moves with the button held.
pub fn dragged(from: usize, row: Option<usize>, x: f32, y: f32, shift: bool) {
    let a = app();
    if DRAG.with_borrow(Option::is_none) {
        DRAG.set(picked(from, row));
    }
    let Some(d) = DRAG.with_borrow(Clone::clone) else { return };
    let room = a.screen().room();
    let outside = x < 0.0 || y < 0.0 || x > room.0 || y > room.1;
    if outside {
        let files = local(&d.items);
        end_drag();
        if files.len() == d.items.len() {
            give_away(files);
        }
        return;
    }
    let over = pane_at(x, y).filter(|p| *p != d.from);
    if a.over.replace(over) != over {
        a.change(PANES);
    }
    let what = if let [one] = d.items.as_slice() { one.target_name.clone() } else { format!("{} items", d.items.len()) };
    a.drag(Some(draw::Drag { drag_text: if shift { format!("Move {what}") } else { what }, drag_x: x, drag_y: y }));
}

fn end_drag() {
    let a = app();
    DRAG.set(None);
    a.drag(None);
    if a.over.take().is_some() {
        a.change(PANES);
    }
}

/// Qt's window goes on with the pane that got files.
fn used(p: usize) {
    if crate::qt() {
        app().activate(p);
    }
}

pub fn dropped(x: f32, y: f32, shift: bool) {
    let Some(d) = DRAG.with_borrow(Clone::clone) else { return };
    let to = pane_at(x, y).filter(|p| *p != d.from);
    end_drag();
    if let Some(p) = to {
        used(p);
        let t = app().panes()[p].tab();
        transfer(d.items, &t.loc(), t.all_names(), shift, None);
    }
}

/// A tab is on its way to the other pane.
pub fn tab_dragged(from: usize, n: usize, x: f32, y: f32) {
    let a = app();
    let Some(t) = a.panes()[from].tabs.borrow().get(n).cloned() else { return };
    let over = pane_at(x, y).filter(|p| *p != from);
    if a.over.replace(over) != over {
        a.change(PANES);
    }
    a.drag(over.map(|_| draw::Drag { drag_text: t.look().title(&t.loc()), drag_x: x, drag_y: y }));
}

/// True: the other pane has it now.
pub fn tab_dropped(from: usize, n: usize, x: f32, y: f32) -> bool {
    end_drag();
    let Some(to) = pane_at(x, y).filter(|p| *p != from) else { return false };
    let a = app();
    let [from, to] = [from, to].map(|p| a.panes()[p].clone());
    from.give(n, &to);
    true
}

/// To other programs, once the pointer has left the window.
fn give_away(files: Vec<PathBuf>) {
    // After the event of the pointer: the system has a loop of its own until the button is let go.
    exec::after(std::time::Duration::ZERO, move || {
        if let Err(e) = system().drag(files) {
            toast(&e);
        }
    });
}

/// Files of another program were dropped on the window.
pub fn dropped_files(files: &[PathBuf], x: f32, y: f32, shift: bool) {
    let p = pane_at(x, y).unwrap_or(app().active());
    used(p);
    let t = app().panes()[p].tab();
    transfer(fileops::items_from_files(files), &t.loc(), t.all_names(), shift, None);
}

// ---- files of the settings ------------------------------------------------------------------------

/// Let the user choose where a text goes.
pub fn save_text(title: &'static str, name: &str, text: String) {
    // Qt's window has the title for that, and says only why.
    let failed = move |e| ask::failed(title, &if crate::qt() { e } else { format!("Can't save the file: {e}") });
    save_in(system().save(title, name), move |file| std::fs::write(file, text).map_err(|e| e.to_string()), failed);
}

/// `file`: what the user chooses. `failed` says what went wrong.
pub fn save_in(file: LocalFuture<Option<PathBuf>>, write: impl FnOnce(&Path) -> Result<(), String> + 'static, failed: impl FnOnce(String) + 'static) {
    spawn_local(async move {
        if let Some(f) = file.await
            && let Err(e) = write(&f)
        {
            failed(e);
        }
    });
}

