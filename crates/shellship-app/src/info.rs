//! Get Info (Ctrl+I): size (folders counted in the background), dates, and
//! the owner and permissions, which can be changed for all selected items and
//! for what is in their folders (shellship-model's properties.rs).

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::layout;
use crate::fmt;
use crate::pane::Ctx;
use crate::vfs::{FileEntry, Location};
use shellship_model::properties::{self, COLUMNS, Form, MODE_HELP, ROWS, Sheet};

/// A row with a text field, and names to choose from.
fn field(title: &str, now: &str, names: Vec<String>) -> (adw::ActionRow, gtk::Entry) {
    let entry = gtk::Entry::builder().placeholder_text(now).valign(gtk::Align::Center).width_chars(20).build();
    let row = adw::ActionRow::builder().title(title).activatable_widget(&entry).build();
    let b = gtk::Box::builder().css_classes(["linked"]).valign(gtk::Align::Center).build();
    b.append(&entry);
    if !names.is_empty() {
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let model = gtk::StringList::new(&names);
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(|_, item| {
            if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
                item.set_child(Some(&gtk::Label::builder().xalign(0.0).build()));
            }
        });
        factory.connect_bind(|_, item| {
            if let Some(item) = item.downcast_ref::<gtk::ListItem>()
                && let (Some(label), Some(s)) = (item.child().and_downcast::<gtk::Label>(), item.item().and_downcast::<gtk::StringObject>())
            {
                label.set_label(&s.string());
            }
        });
        let list = gtk::ListView::builder().model(&gtk::NoSelection::new(Some(model.clone()))).factory(&factory).single_click_activate(true).build();
        let scroll = gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).max_content_height(layout::lines(15)).propagate_natural_height(true).width_request(layout::chars(22)).build();
        let popover = gtk::Popover::builder().child(&scroll).has_arrow(false).build();
        let (e, p) = (entry.clone(), popover.downgrade());
        list.connect_activate(move |_, i| {
            if let Some(s) = model.string(i) {
                e.set_text(&s);
            }
            if let Some(p) = p.upgrade() {
                p.popdown();
            }
        });
        let choose = gtk::MenuButton::builder().icon_name("pan-down-symbolic").tooltip_text("Choose").popover(&popover).build();
        layout::quiet(&choose);
        b.append(&choose);
    }
    row.add_suffix(&b);
    (row, entry)
}

/// The fields for owner and permissions, below the general facts.
fn editor(page: &adw::PreferencesPage, sheet: Sheet, apply: &gtk::Button) -> impl Fn() -> (Rc<Sheet>, Form) + use<> {
    let shown = |now: &str| if now.is_empty() { "Different or unknown".to_string() } else { now.to_string() };
    let owner = adw::PreferencesGroup::builder().title("Owner").build();
    let (row, user) = field("User", &shown(&sheet.user), sheet.users());
    owner.add(&row);
    let (row, group) = field("Group", &shown(&sheet.group), sheet.groups());
    owner.add(&row);
    page.add(&owner);

    let perms = adw::PreferencesGroup::builder().title("Permissions").build();
    let grid = gtk::Grid::builder().column_spacing(layout::units(3)).row_spacing(layout::units(1)).margin_top(layout::units(1)).halign(gtk::Align::Center).build();
    for (c, h) in COLUMNS.iter().enumerate() {
        grid.attach(&gtk::Label::builder().label(*h).css_classes(["caption", "dim-label"]).build(), c as i32 + 1, 0, 1, 1);
    }
    let mut checks = Vec::new();
    for (r, (who, bits, special, meaning)) in ROWS.iter().enumerate() {
        grid.attach(&gtk::Label::builder().label(*who).xalign(0.0).build(), 0, r as i32 + 1, 1, 1);
        for (c, bit) in bits.iter().enumerate() {
            let check = gtk::CheckButton::new();
            if c == 3 {
                check.set_label(Some(special));
                check.set_tooltip_text(Some(meaning));
            } else {
                check.set_halign(gtk::Align::Center);
                check.update_property(&[gtk::accessible::Property::Label(&format!("{who}: {}", COLUMNS[c]))]);
            }
            grid.attach(&check, c as i32 + 1, r as i32 + 1, 1, 1);
            checks.push((*bit, check));
        }
    }
    let preview = gtk::Label::builder().css_classes(["monospace"]).selectable(true).build();
    grid.attach(&preview, 0, 4, 5, 1);
    perms.add(&grid);
    let note = gtk::Label::builder().justify(gtk::Justification::Center).wrap(true).margin_top(layout::units(1)).build();
    perms.add(&note);
    page.add(&perms);
    // (A group shows its rows above everything else in it.)
    let perms = adw::PreferencesGroup::new();
    let (mode_row, mode) = field("Change", "No change", Vec::new());
    mode_row.add_suffix(&layout::hint(MODE_HELP));
    perms.add(&mode_row);
    let enclosed = adw::SwitchRow::builder().title("Apply to enclosed items").visible(sheet.has_folder()).build();
    perms.add(&enclosed);
    let (files_row, files) = field("Files inside", "No change", Vec::new());
    let (folders_row, folders) = field("Folders inside", "No change", Vec::new());
    for row in [&files_row, &folders_row] {
        enclosed.bind_property("active", row, "visible").sync_create().build();
        perms.add(row);
    }
    page.add(&perms);

    let sheet = Rc::new(sheet);
    let form = {
        let (user, group, mode, enclosed, files, folders) = (user.clone(), group.clone(), mode.clone(), enclosed.clone(), files.clone(), folders.clone());
        move || Form {
            user: user.text().into(),
            group: group.text().into(),
            mode: mode.text().into(),
            enclosed: enclosed.is_active(),
            files: files.text().into(),
            folders: folders.text().into(),
        }
    };
    // Set while the boxes follow the text, which must not write it again.
    let following = Rc::new(Cell::new(false));
    let show = {
        let (sheet, form, following, apply, checks) = (sheet.clone(), form.clone(), following.clone(), apply.clone(), checks.clone());
        let (files, folders) = (files.downgrade(), folders.downgrade());
        Rc::new(move || {
            let v = sheet.view(&form());
            following.set(true);
            for (bit, check) in &checks {
                check.set_inconsistent(v.cells[*bit] == properties::Cell::Mixed);
                check.set_active(v.cells[*bit] == properties::Cell::On);
            }
            following.set(false);
            preview.set_label(&v.preview);
            preview.set_css_classes(&[if v.preview.starts_with('0') { "monospace" } else { "dim-label" }]);
            for (e, hint) in [(&files, &v.files_hint), (&folders, &v.folders_hint)] {
                if let Some(e) = e.upgrade() {
                    e.set_placeholder_text(Some(if hint.is_empty() { "No change" } else { hint }));
                }
            }
            apply.set_sensitive(v.changes && v.problem.is_none());
            let (text, class) = match (&v.problem, v.warning) {
                (Some(p), _) => (p.as_str(), "error"),
                (None, Some(w)) => (w, "warning"),
                _ => ("", ""),
            };
            note.set_css_classes(&[class]);
            note.set_label(text);
        })
    };
    for (bit, check) in checks {
        let (sheet, following, mode) = (sheet.clone(), following.clone(), mode.downgrade());
        check.connect_toggled(move |_| {
            if following.get() {
                return;
            }
            if let Some(mode) = mode.upgrade() {
                mode.set_text(&sheet.click(&mode.text(), bit));
            }
        });
    }
    for e in [&user, &group, &mode, &files, &folders] {
        let (show, apply) = (show.clone(), apply.downgrade());
        e.connect_changed(move |_| show());
        e.connect_activate(move |_| {
            if let Some(b) = apply.upgrade().filter(|b| b.is_sensitive()) {
                b.emit_clicked();
            }
        });
    }
    let s = show.clone();
    enclosed.connect_active_notify(move |_| s());
    show();
    move || (sheet.clone(), form())
}

pub fn dialog(ctx: &Rc<Ctx>) {
    let Some(tab) = ctx.active_tab() else { return };
    let dir = tab.loc.borrow().clone();
    let entries = tab.selected_entries();
    // Nothing selected: the folder itself.
    let this_folder = entries.is_empty();

    let page = adw::PreferencesPage::new();
    let general = adw::PreferencesGroup::new();
    let row = |title: &str, value: &str| {
        let r = adw::ActionRow::builder().title(title).subtitle(glib::markup_escape_text(value)).subtitle_selectable(true).css_classes(["property"]).build();
        general.add(&r);
        r
    };
    let title = match entries.as_slice() {
        [] => dir.name(),
        [one] => one.name.clone(),
        many => format!("{} items", many.len()),
    };
    row("Where", &if this_folder { dir.parent().map(|p| p.display()).unwrap_or_default() } else { dir.display() });
    if let [one] = entries.as_slice() {
        row("Kind", &crate::pane::kind_of(one));
        for (title, time) in [("Modified", one.mtime), ("Created", one.created), ("Accessed", one.accessed)] {
            if time.is_some() {
                row(title, &fmt::time(time));
            }
        }
    }
    let size_row = row("Size", "Counting…");
    page.add(&general);

    // Size in the background (folders can be large).
    let items: Vec<(Location, bool, u64)> = if this_folder { vec![(dir.clone(), true, 0)] } else { entries.iter().map(|e| (dir.join(&e.name), e.is_dir, e.size)).collect() };
    let weak = size_row.downgrade();
    glib::spawn_future_local(async move {
        let total = shellship_model::fileops::total_size(items).await;
        if let Some(r) = weak.upgrade() {
            r.set_subtitle(&match total {
                Some(t) => format!("{} ({t} bytes)", fmt::human_size(t)),
                None => "Unknown (the server has no du)".into(),
            });
        }
    });

    let apply = gtk::Button::builder().label("Apply").css_classes(["suggested-action"]).sensitive(false).build();
    let header = adw::HeaderBar::new();
    header.pack_end(&apply);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(&page));
    let dialog = adw::Dialog::builder().title(title).child(&view).build();
    layout::size(&dialog, "info");
    dialog.present(ctx.toasts.root().as_ref());

    let ctx = ctx.clone();
    glib::spawn_future_local(load(ctx, dir, entries, page, apply, dialog.downgrade()));
}

async fn load(ctx: Rc<Ctx>, dir: Location, entries: Vec<FileEntry>, page: adw::PreferencesPage, apply: gtk::Button, dialog: glib::WeakRef<adw::Dialog>) {
    let sheet = match Sheet::load(&dir, &entries).await {
        Ok(s) => s,
        Err(e) => {
            page.add(&adw::PreferencesGroup::builder().title("Permissions").description(glib::markup_escape_text(&e)).build());
            return;
        }
    };
    let form = editor(&page, sheet, &apply);
    apply.connect_clicked(move |b| {
        let (sheet, form) = form();
        let (ctx, dialog, b) = (ctx.clone(), dialog.clone(), b.clone());
        b.set_sensitive(false);
        glib::spawn_future_local(async move {
            let result = sheet.apply(&form).await;
            b.set_sensitive(true);
            let Some(dialog) = dialog.upgrade() else { return };
            let errors = match result {
                Ok(None) => {
                    ctx.toast("The change runs in the transfers");
                    Vec::new()
                }
                Ok(Some(errors)) => errors,
                Err(e) => vec![e],
            };
            if let Some(t) = ctx.active_tab() {
                t.reload();
            }
            if errors.is_empty() {
                dialog.close();
            } else {
                show_errors(&errors, Some(&dialog));
            }
        });
    });
}

/// A window with what went wrong, for reading and copying.
pub fn show_errors(errors: &[String], parent: Option<&impl IsA<gtk::Widget>>) {
    let text = gtk::TextView::builder().editable(false).monospace(true).wrap_mode(gtk::WrapMode::WordChar).top_margin(layout::units(2)).bottom_margin(layout::units(2)).left_margin(layout::units(2)).right_margin(layout::units(2)).build();
    text.buffer().set_text(&errors.join("\n"));
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&gtk::ScrolledWindow::builder().child(&text).vexpand(true).build()));
    let title = if errors.len() == 1 { "1 Error".to_string() } else { format!("{} Errors", errors.len()) };
    let dialog = adw::Dialog::builder().title(title).child(&view).build();
    layout::size(&dialog, "errors");
    dialog.present(parent);
}
