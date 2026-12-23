//! "Connect to Server" (Ctrl+K) asks only for what is needed to get there. The
//! window of all connections has them at the left, and at the right everything
//! that belongs to the one that is selected, or to a new one.
//! What the form has is described in shellship_model::sites.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use shellship_model::sites::{self, Editor, Line, Saved, Site};
use gtk::{gdk, gio, glib};

use crate::layout;
use crate::favorites;
use crate::optrows::Rows;
use crate::pane::Ctx;
use crate::vfs::Location;

struct Window {
    ctx: Rc<Ctx>,
    dialog: adw::Dialog,
    toasts: adw::ToastOverlay,
    split: adw::NavigationSplitView,
    list: gtk::ListBox,
    search: gtk::SearchEntry,
    editor: Rc<RefCell<Editor>>,
    rows: RefCell<Option<Rows>>,
    /// What the list shows, a line per row.
    lines: RefCell<Vec<Line>>,
    content: adw::NavigationPage,
    form: adw::Bin,
    error: gtk::Label,
    save: gtk::Button,
    delete: gtk::Button,
    /// The list is being filled: its selection is not the user's.
    filling: std::cell::Cell<bool>,
}

/// Before a connection or a workspace is deleted, unless the settings say otherwise.
pub async fn confirm_remove(over: &impl IsA<gtk::Widget>, name: &str, text: &str) -> bool {
    if !shellship_model::settings::peek(|s| s.confirm_remove) {
        return true;
    }
    let ask = adw::AlertDialog::builder().heading(format!("Delete “{name}”?")).body(text).build();
    ask.add_responses(&[("cancel", "Cancel"), ("delete", "Delete")]);
    ask.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
    ask.set_close_response("cancel");
    ask.choose_future(Some(over)).await == "delete"
}

/// Open the server of a connection.
fn go(ctx: &Rc<Ctx>, done: Saved) {
    // The other pane first: the server's tab is the one to work in.
    if let Some(folder) = done.local_folder {
        let (pane, to) = (ctx.other(), Location::Local(folder));
        match pane.current().filter(|t| t.loc.borrow().server().is_none()) {
            Some(t) => t.navigate(to),
            None => drop(pane.open_tab(to)),
        }
    }
    ctx.active_pane().open_tab(Location::Remote { server: done.server, path: String::new() });
}

/// Connect to Server…
pub fn quick(ctx: &Rc<Ctx>) -> adw::Dialog {
    let dialog = adw::Dialog::builder().title("Connect to Server").build();
    layout::size(&dialog, "answer");
    let editor: Rc<RefCell<Editor>> = Rc::default();
    let error = gtk::Label::builder().css_classes(["error"]).xalign(0.0).wrap(true).visible(false).build();
    let e = error.clone();
    let rows = Rows::form(editor.clone(), move || e.set_visible(false));
    let form = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(layout::units(2)).build();
    for g in rows.groups(&editor.borrow_mut().draft().quick_rows(), |r| r.section.clone()) {
        form.append(&g);
    }
    let more = gtk::Button::builder().label("More Options…").hexpand(true).halign(gtk::Align::Start).build();
    let connect = gtk::Button::builder().label("Connect").css_classes(["suggested-action"]).build();
    let buttons = gtk::Box::builder().spacing(layout::units(1)).build();
    buttons.append(&more);
    buttons.append(&connect);
    form.append(&error);
    form.append(&buttons);
    let space = layout::units(3);
    for side in [gtk::Box::set_margin_start, gtk::Box::set_margin_end, gtk::Box::set_margin_top, gtk::Box::set_margin_bottom] {
        side(&form, space);
    }
    let view = adw::ToolbarView::builder().content(&form).build();
    view.add_top_bar(&adw::HeaderBar::new());
    dialog.set_child(Some(&view));
    dialog.set_default_widget(Some(&connect));

    let rows = Rc::new(rows);
    let (c, weak, r, ed) = (ctx.clone(), dialog.downgrade(), rows.clone(), editor.clone());
    connect.connect_clicked(move |_| {
        let done = ed.borrow_mut().save(false);
        match done {
            Ok(done) => {
                if done.closed {
                    c.reconnect(&done.server);
                }
                if let Some(d) = weak.upgrade() {
                    d.close();
                }
                go(&c, done);
            }
            Err(p) => {
                error.set_label(&p.text);
                error.set_visible(true);
                r.focus(p.id);
            }
        }
    });
    let (c, weak) = (ctx.clone(), dialog.downgrade());
    more.connect_clicked(move |b| {
        // With what was typed here.
        let (root, editor) = (b.root(), editor.take());
        if let Some(d) = weak.upgrade() {
            d.close();
        }
        window(&c, editor).present(root.as_ref());
    });
    dialog.connect_map(move |_| rows.focus("host"));
    dialog
}

/// `label`: the connection to show, instead of a new one.
pub fn dialog(ctx: &Rc<Ctx>, label: Option<&str>) -> adw::Dialog {
    let mut editor = Editor::default();
    editor.show(label);
    window(ctx, editor)
}

fn window(ctx: &Rc<Ctx>, editor: Editor) -> adw::Dialog {
    let button = |text: &str| gtk::Button::builder().label(text).build();
    let (save, delete, connect, copy) = (button("Save"), button("Delete"), button("Connect"), button("Duplicate"));
    connect.add_css_class("suggested-action");
    let form = adw::Bin::new();
    let w = Rc::new(Window {
        ctx: ctx.clone(),
        dialog: adw::Dialog::builder().title("Connections").build(),
        toasts: adw::ToastOverlay::new(),
        split: adw::NavigationSplitView::builder().sidebar_width_unit(adw::LengthUnit::Px).min_sidebar_width(layout::chars(26).into()).max_sidebar_width(layout::chars(36).into()).build(),
        list: gtk::ListBox::builder().css_classes(["navigation-sidebar", "shellship-connections"]).activate_on_single_click(false).build(),
        search: gtk::SearchEntry::builder().placeholder_text("Search connections").margin_start(layout::units(2)).margin_end(layout::units(2)).margin_top(layout::units(1)).margin_bottom(layout::units(1)).build(),
        editor: Rc::new(RefCell::new(editor)),
        rows: RefCell::default(),
        lines: RefCell::default(),
        content: adw::NavigationPage::builder().title("New Connection").child(&form).build(),
        form: adw::Bin::new(),
        error: gtk::Label::builder().css_classes(["error"]).xalign(0.0).wrap(true).hexpand(true).build(),
        save,
        delete,
        filling: Default::default(),
    });
    layout::escape(&w.search, &w.dialog);
    layout::size(&w.dialog, "connection");
    w.dialog.set_size_request(layout::chars(40), layout::lines(15));

    // The list.
    let new = gtk::Button::builder().icon_name("list-add-symbolic").tooltip_text("New Connection").build();
    let import = gtk::Button::builder().icon_name("document-open-symbolic").tooltip_text("Import from WinSCP, PuTTY or FileZilla…").build();
    let header = adw::HeaderBar::builder().show_end_title_buttons(false).build();
    header.pack_start(&new);
    header.pack_end(&import);
    let side = adw::ToolbarView::new();
    side.add_top_bar(&header);
    side.add_top_bar(&w.search);
    side.set_content(Some(&gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&w.list).build()));

    // The form, and what to do with it.
    let actions = gtk::Box::builder().spacing(layout::units(1)).margin_start(layout::units(2)).margin_end(layout::units(2)).margin_top(layout::units(1)).margin_bottom(layout::units(1)).build();
    for b in [w.error.upcast_ref::<gtk::Widget>(), w.delete.upcast_ref(), copy.upcast_ref(), w.save.upcast_ref(), connect.upcast_ref()] {
        actions.append(b);
    }
    let view = adw::ToolbarView::builder().content(&w.form).bottom_bar_style(adw::ToolbarStyle::RaisedBorder).build();
    view.add_top_bar(&adw::HeaderBar::new());
    view.add_bottom_bar(&actions);
    form.set_child(Some(&view));

    w.split.set_sidebar(Some(&adw::NavigationPage::builder().title("Connections").child(&side).build()));
    w.split.set_content(Some(&w.content));
    w.toasts.set_child(Some(&w.split));
    w.dialog.set_child(Some(&w.toasts));
    w.dialog.set_default_widget(Some(&connect));
    if let Ok(narrow) = adw::BreakpointCondition::parse("max-width: 640sp") {
        let b = adw::Breakpoint::new(narrow);
        b.add_setter(&w.split, "collapsed", Some(&true.to_value()));
        w.dialog.add_breakpoint(b);
    }

    // The window's handlers hold it weakly; it lives as long as the dialog.
    let on = |f: fn(&Rc<Window>)| {
        let weak = Rc::downgrade(&w);
        move || {
            if let Some(w) = weak.upgrade() {
                f(&w);
            }
        }
    };
    let f = on(Window::connect);
    connect.connect_clicked(move |_| f());
    let f = on(Window::connect);
    w.list.connect_row_activated(move |_, _| f());
    let f = on(Window::store);
    w.save.connect_clicked(move |_| f());
    let f = on(Window::store);
    let keys = gtk::ShortcutController::new();
    keys.add_shortcut(gtk::Shortcut::new(gtk::ShortcutTrigger::parse_string("<Control>s"), Some(gtk::CallbackAction::new(move |_, _| {
        f();
        glib::Propagation::Stop
    }))));
    w.split.add_controller(keys);
    let f = on(Window::duplicate);
    copy.connect_clicked(move |_| f());
    let f = on(|w| w.show(None));
    new.connect_clicked(move |_| f());
    let f = on(Window::ask_delete);
    w.delete.connect_clicked(move |_| f());
    let f = on(Window::fill);
    w.search.connect_search_changed(move |_| f());
    let weak = Rc::downgrade(&w);
    import.connect_clicked(move |b| {
        if let Some(w) = weak.upgrade() {
            w.import_menu(b);
        }
    });
    let weak = Rc::downgrade(&w);
    w.list.connect_row_selected(move |_, row| {
        let (Some(w), Some(row)) = (weak.upgrade(), row) else { return };
        if w.filling.get() {
            return;
        }
        let Some(site) = w.site(row) else { return };
        w.editor.borrow_mut().show(Some(&site.label));
        w.form();
        w.split.set_show_content(true);
    });
    // A group opens and closes with a click, Space, Return and the arrow keys.
    let click = gtk::GestureClick::new();
    let weak = Rc::downgrade(&w);
    click.connect_pressed(move |_, _, _, y| {
        if let Some(w) = weak.upgrade()
            && let Some(row) = w.list.row_at_y(y as i32)
        {
            w.fold(&row, None);
        }
    });
    w.list.add_controller(click);
    let keys = gtk::EventControllerKey::builder().propagation_phase(gtk::PropagationPhase::Capture).build();
    let weak = Rc::downgrade(&w);
    keys.connect_key_pressed(move |_, key, _, _| {
        let open = match key {
            gdk::Key::Right => Some(true),
            gdk::Key::Left => Some(false),
            gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::space => None,
            _ => return glib::Propagation::Proceed,
        };
        let done = weak.upgrade().is_some_and(|w| w.list.focus_child().and_downcast::<gtk::ListBoxRow>().is_some_and(|row| w.fold(&row, open)));
        if done { glib::Propagation::Stop } else { glib::Propagation::Proceed }
    });
    w.list.add_controller(keys);
    let act = |name: &str, f: fn(&Rc<Window>)| {
        let a = gio::SimpleAction::new(name, None);
        let f = on(f);
        a.connect_activate(move |_, _| f());
        a
    };
    let menu = [act("connect", Window::connect), act("favorite", Window::favorite), act("duplicate", Window::duplicate), act("delete", Window::ask_delete)];
    let group = gio::SimpleActionGroup::new();
    menu.iter().for_each(|a| group.add_action(a));
    w.list.insert_action_group("connection", Some(&group));
    let click = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
    let weak = Rc::downgrade(&w);
    click.connect_pressed(move |g, _, x, y| {
        let Some(w) = weak.upgrade() else { return };
        let Some((row, site)) = w.list.row_at_y(y as i32).and_then(|r| w.site(&r).map(|s| (r, s))) else { return };
        g.set_state(gtk::EventSequenceState::Claimed);
        w.list.select_row(Some(&row));
        menu[3].set_enabled(site.saved);
        let (all, last) = (gio::Menu::new(), gio::Menu::new());
        let first = gio::Menu::new();
        first.append(Some("Connect"), Some("connection.connect"));
        first.append(Some(if site.favorite { "Remove from Favorites" } else { "Add to Favorites" }), Some("connection.favorite"));
        last.append(Some("Duplicate"), Some("connection.duplicate"));
        last.append(Some("Delete…"), Some("connection.delete"));
        all.append_section(None, &first);
        all.append_section(None, &last);
        crate::menus::popup_at(&w.list, &all, x, y);
    });
    w.list.add_controller(click);

    w.dialog.set_can_close(false);
    let weak = Rc::downgrade(&w);
    w.dialog.connect_close_attempt(move |d| {
        let Some(w) = weak.upgrade() else { return d.force_close() };
        if w.editor.borrow().unsaved() == 0 {
            return d.force_close();
        }
        glib::spawn_future_local(async move {
            let ask = adw::AlertDialog::builder().heading("Discard Changes?").body("Changes to a connection are not saved.").build();
            ask.add_responses(&[("cancel", "Keep Editing"), ("discard", "Discard")]);
            ask.set_response_appearance("discard", adw::ResponseAppearance::Destructive);
            ask.set_close_response("cancel");
            if ask.choose_future(Some(&w.dialog)).await == "discard" {
                w.dialog.force_close();
            }
        });
    });
    // The dialog owns its window's state.
    let keep = RefCell::new(Some(w.clone()));
    w.dialog.connect_closed(move |_| {
        keep.borrow_mut().take();
    });

    w.fill();
    w.form();
    w.split.set_show_content(true);
    let weak = Rc::downgrade(&w);
    w.dialog.connect_map(move |_| {
        if let Some(w) = weak.upgrade() {
            w.focus("host");
        }
    });
    w.dialog.clone()
}

impl Window {
    fn toast(&self, text: &str) {
        self.toasts.add_toast(adw::Toast::builder().title(glib::markup_escape_text(text)).build());
    }

    fn focus(&self, id: &str) {
        if let Some(r) = &*self.rows.borrow() {
            r.focus(id);
        }
    }

    fn show(self: &Rc<Self>, label: Option<&str>) {
        self.editor.borrow_mut().show(label);
        self.fill();
        self.form();
        self.split.set_show_content(true);
        self.focus("host");
    }

    /// The connection of a row; None: a group.
    fn site(&self, row: &gtk::ListBoxRow) -> Option<Site> {
        self.lines.borrow().get(row.index() as usize).and_then(|l| l.site.clone())
    }

    /// Open or close the group of a row, or the other way around. False: it is a connection.
    fn fold(self: &Rc<Self>, row: &gtk::ListBoxRow, open: Option<bool>) -> bool {
        let index = row.index();
        let Some((group, is_open)) = self.lines.borrow().get(index as usize).filter(|l| l.site.is_none()).map(|l| (l.group.clone(), l.open)) else { return false };
        // A search shows them all.
        if open != Some(is_open) && self.search.text().trim().is_empty() {
            sites::fold(&group, is_open);
            self.fill();
            if let Some(row) = self.list.row_at_index(index) {
                row.grab_focus();
            }
        }
        true
    }

    fn duplicate(self: &Rc<Self>) {
        self.editor.borrow_mut().duplicate();
        self.fill();
        self.form();
        self.focus("host");
    }

    /// The selected connection becomes a favorite, or is one no longer.
    fn favorite(self: &Rc<Self>) {
        let Some(site) = self.list.selected_row().and_then(|r| self.site(&r)) else { return };
        self.editor.borrow_mut().favorite(&site.server, !site.favorite);
        self.fill();
        self.state();
    }

    /// The list, with the connection of the form selected.
    fn fill(self: &Rc<Self>) {
        self.filling.set(true);
        crate::menus::remove_rows(&self.list);
        let search = self.search.text();
        *self.lines.borrow_mut() = sites::lines(&search);
        let shown = self.editor.borrow_mut().draft().label().map(String::from);
        for l in self.lines.borrow().iter() {
            let line = layout::line(1);
            line.set_margin_start(layout::chars(2) * l.depth as i32);
            let icon = match (&l.site, l.open) {
                (Some(_), _) => "network-server-symbolic",
                (None, true) => "pan-down-symbolic",
                (None, false) => "pan-end-symbolic",
            };
            line.append(&gtk::Image::from_icon_name(icon));
            line.append(&gtk::Label::builder().label(&l.title).xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::End).build());
            let row = gtk::ListBoxRow::builder().child(&line).build();
            if let Some(s) = &l.site {
                if !s.colour.is_empty() {
                    line.append(&gtk::Box::builder().css_classes(["tag-dot", &s.colour]).valign(gtk::Align::Center).build());
                }
                line.append(&favorites::status_dot(&s.server));
                // Always there, so that the signs before it stay in line.
                line.append(&gtk::Image::builder().icon_name("starred-symbolic").pixel_size(12).css_classes(["star"]).opacity(if s.favorite { 1.0 } else { 0.0 }).build());
                row.set_tooltip_text(Some(sites::tip(s)).filter(|t| !t.is_empty()).as_deref());
            } else {
                row.set_selectable(false);
                row.set_activatable(false);
                line.add_css_class("group");
            }
            self.list.append(&row);
            if shown.is_some() && shown == l.site.as_ref().map(|s| s.label.clone()) {
                self.list.select_row(Some(&row));
            }
        }
        if self.lines.borrow().is_empty() {
            let text = if search.trim().is_empty() { "No connections yet" } else { "Nothing found" };
            self.list.set_placeholder(Some(&gtk::Label::builder().label(text).wrap(true).justify(gtk::Justification::Center).css_classes(["dim-label"]).margin_start(layout::units(2)).margin_end(layout::units(2)).margin_top(layout::units(4)).build()));
        }
        self.filling.set(false);
    }

    /// The form for the connection that is edited.
    fn form(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let rows = Rows::form(self.editor.clone(), move || {
            if let Some(w) = weak.upgrade() {
                w.error.set_label("");
                w.state();
            }
        });
        let page = adw::PreferencesPage::new();
        let all = self.editor.borrow_mut().draft().rows();
        for g in rows.groups(&all, |r| r.section.clone()) {
            page.add(&g);
        }
        self.form.set_child(Some(&page));
        *self.rows.borrow_mut() = Some(rows);
        self.error.set_label("");
        self.state();
    }

    /// Title and buttons.
    fn state(&self) {
        let mut e = self.editor.borrow_mut();
        let d = e.draft();
        self.content.set_title(&d.title());
        self.save.set_sensitive(d.changed());
        self.delete.set_sensitive(d.saved());
    }

    /// Keep the values of the form; None: something in it is wrong, and shown.
    fn keep(self: &Rc<Self>, list: bool) -> Option<Saved> {
        let done = self.editor.borrow_mut().save(list);
        match done {
            Ok(done) => {
                if done.closed {
                    self.ctx.reconnect(&done.server);
                }
                Some(done)
            }
            Err(p) => {
                self.error.set_label(&p.text);
                self.split.set_show_content(true);
                self.focus(p.id);
                None
            }
        }
    }

    fn store(self: &Rc<Self>) {
        if let Some(done) = self.keep(true) {
            self.fill();
            self.form();
            self.focus("host");
            self.toast(&format!("Saved {}", sites::title(&done.server)));
        }
    }

    fn connect(self: &Rc<Self>) {
        let Some(done) = self.keep(false) else { return };
        self.dialog.force_close();
        go(&self.ctx, done);
    }

    fn ask_delete(self: &Rc<Self>) {
        let w = self.clone();
        glib::spawn_future_local(async move {
            let name = w.content.title();
            if confirm_remove(&w.dialog, &name, "Its settings are deleted. Files on the server stay as they are.").await {
                w.editor.borrow_mut().remove();
                w.fill();
                w.form();
            }
        });
    }

    /// PuTTY has a folder of files on Linux; the others have one file.
    fn import_menu(self: &Rc<Self>, at: &gtk::Button) {
        let list = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
        let popover = gtk::Popover::builder().child(&list).has_arrow(false).css_classes(["menu"]).build();
        popover.set_parent(at);
        popover.connect_closed(|p| {
            let p = p.clone();
            glib::idle_add_local_once(move || p.unparent());
        });
        for (text, folder) in [("From a File of WinSCP, PuTTY or FileZilla…", None), ("From PuTTY’s Sessions Folder…", Some(".putty/sessions"))] {
            let b = gtk::Button::builder().css_classes(["flat"]).child(&gtk::Label::builder().label(text).xalign(0.0).build()).build();
            let (w, p) = (Rc::downgrade(self), popover.downgrade());
            b.connect_clicked(move |b| {
                let window = b.root().and_downcast::<gtk::Window>();
                if let Some(p) = p.upgrade() {
                    p.popdown();
                }
                let w = w.clone();
                let done = move |r: Result<gio::File, glib::Error>| {
                    if let (Some(w), Some(path)) = (w.upgrade(), r.ok().and_then(|f| f.path())) {
                        w.import(path);
                    }
                };
                let dialog = gtk::FileDialog::builder().title("Import Connections").build();
                match folder {
                    Some(f) => {
                        let start = favorites::home().join(f);
                        if start.is_dir() {
                            dialog.set_initial_folder(Some(&gio::File::for_path(start)));
                        }
                        dialog.select_folder(window.as_ref(), gio::Cancellable::NONE, done);
                    }
                    None => dialog.open(window.as_ref(), gio::Cancellable::NONE, done),
                }
            });
            list.append(&b);
        }
        popover.popup();
    }

    fn import(self: &Rc<Self>, file: PathBuf) {
        let text = shellship_model::siteimport::import(&file).unwrap_or_else(|e| e);
        self.fill();
        self.toasts.add_toast(adw::Toast::builder().title(glib::markup_escape_text(&text)).timeout(0).build());
    }
}
