//! The Settings window: pages at the left, a search over all of them, and the
//! options as shellship-model describes them (optrows.rs). Only the theme editor
//! and the columns are made here. Every change is active and saved at once.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use shellship_model::options::{self, FrontEnd};
use gtk::{cairo, gio, glib};

use crate::optrows::Rows;
use crate::pane::Ctx;
use crate::settings::{self, Change};
use crate::theme::{self, Rgb, RgbaExt};

pub fn dialog(ctx: &Rc<Ctx>) -> adw::Dialog {
    let stack = gtk::Stack::builder().vhomogeneous(false).build();
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&stack));
    let dialog = adw::Dialog::builder().title("Settings").content_width(920).content_height(720).width_request(360).height_request(300).build();

    let rows = {
        let (toasts, ctx) = (toasts.downgrade(), Rc::downgrade(ctx));
        Rows::new(
            &dialog,
            move |text| {
                if let Some(t) = toasts.upgrade() {
                    t.add_toast(adw::Toast::builder().title(glib::markup_escape_text(text)).timeout(0).build());
                }
            },
            move |label| {
                if let (Some(ctx), Some(server)) = (ctx.upgrade(), shellship_model::vfs::Server::parse(label)) {
                    ctx.reconnect(&server);
                }
            },
        )
    };

    // The pages.
    let list = gtk::ListBox::builder().css_classes(["navigation-sidebar"]).build();
    for p in options::PAGES {
        let line = gtk::Box::builder().spacing(12).margin_top(6).margin_bottom(6).build();
        line.append(&gtk::Image::from_icon_name(p.icons.0));
        line.append(&gtk::Label::builder().label(p.title).xalign(0.0).build());
        list.append(&gtk::ListBoxRow::builder().child(&line).build());
        let groups = rows.groups(&page_rows(p.id), |r| r.section.clone());
        let page = match p.id {
            "appearance" => appearance_page(&groups),
            "columns" => columns_page(),
            "servers" => servers_page(&rows),
            _ => {
                let page = adw::PreferencesPage::new();
                for g in &groups {
                    page.add(g);
                }
                match p.id {
                    "general" => page.add(&all_settings_group(&dialog, &toasts, ctx)),
                    "toolbar" => page.add(&customize_group()),
                    "editing" => page.add(&editor_help()),
                    _ => {}
                }
                page
            }
        };
        stack.add_named(&page, Some(p.id));
    }

    let search = gtk::SearchEntry::builder().placeholder_text("Search settings").margin_start(12).margin_end(12).margin_top(6).margin_bottom(6).build();
    let side = adw::ToolbarView::new();
    side.add_top_bar(&adw::HeaderBar::builder().show_end_title_buttons(false).build());
    side.add_top_bar(&search);
    side.set_content(Some(&gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&list).build()));
    let content = adw::ToolbarView::builder().content(&toasts).build();
    content.add_top_bar(&adw::HeaderBar::new());
    let shown = adw::NavigationPage::builder().title("General").child(&content).build();
    let split = adw::NavigationSplitView::builder()
        .min_sidebar_width(210.0)
        .max_sidebar_width(260.0)
        .sidebar(&adw::NavigationPage::builder().title("Settings").child(&side).build())
        .content(&shown)
        .build();
    dialog.set_child(Some(&split));
    if let Ok(narrow) = adw::BreakpointCondition::parse("max-width: 620sp") {
        let b = adw::Breakpoint::new(narrow);
        b.add_setter(&split, "collapsed", Some(&true.to_value()));
        dialog.add_breakpoint(b);
    }

    let last = Rc::new(Cell::new(0));
    let (weak_stack, weak_shown, weak_split, l, s) = (stack.downgrade(), shown.downgrade(), split.downgrade(), last.clone(), search.downgrade());
    list.connect_row_selected(move |_, row| {
        let (Some(row), Some(stack), Some(shown), Some(split)) = (row, weak_stack.upgrade(), weak_shown.upgrade(), weak_split.upgrade()) else { return };
        let Some(p) = options::PAGES.get(row.index() as usize) else { return };
        l.set(row.index());
        stack.set_visible_child_name(p.id);
        shown.set_title(p.title);
        split.set_show_content(true);
        if let Some(s) = s.upgrade()
            && !s.text().is_empty()
        {
            s.set_text("");
        }
    });
    let found: Rc<RefCell<Option<adw::PreferencesPage>>> = Rc::default();
    let (weak_list, weak_stack, weak_shown) = (list.downgrade(), stack.downgrade(), shown.downgrade());
    search.connect_search_changed(move |s| {
        let (Some(list), Some(stack), Some(shown)) = (weak_list.upgrade(), weak_stack.upgrade(), weak_shown.upgrade()) else { return };
        let text = s.text();
        if text.trim().is_empty() {
            if list.selected_row().is_none() {
                list.select_row(list.row_at_index(last.get()).as_ref());
            }
            return;
        }
        list.unselect_all();
        if let Some(old) = found.borrow_mut().take() {
            stack.remove(&old);
        }
        let page = found_page(&rows, &text, &list);
        stack.add_child(&page);
        stack.set_visible_child(&page);
        shown.set_title("Search");
        *found.borrow_mut() = Some(page);
    });
    list.select_row(list.row_at_index(0).as_ref());
    // Shown beside the list; in a narrow window the list comes first.
    split.set_show_content(false);
    dialog
}

/// The options of a page; the theme has its own cards.
fn page_rows(page: &str) -> Vec<options::Row> {
    options::rows(page, FrontEnd::Gtk).into_iter().filter(|r| r.id != "theme").collect()
}

fn found_page(rows: &Rows, text: &str, list: &gtk::ListBox) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::new();
    let found = options::search(text, FrontEnd::Gtk);
    for g in rows.groups(&found, |r| format!("{} › {}", options::page_title(&r.page), r.section)) {
        page.add(&g);
    }
    let pages = options::search_pages(text);
    if !pages.is_empty() {
        let g = adw::PreferencesGroup::builder().title("Pages").build();
        for p in &pages {
            let row = adw::ActionRow::builder().title(p.title).activatable(true).build();
            row.add_prefix(&gtk::Image::from_icon_name(p.icons.0));
            row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
            let (list, index) = (list.downgrade(), options::PAGES.iter().position(|q| q.id == p.id).unwrap_or(0) as i32);
            row.connect_activated(move |_| {
                if let Some(list) = list.upgrade() {
                    list.select_row(list.row_at_index(index).as_ref());
                }
            });
            g.add(&row);
        }
        page.add(&g);
    }
    if found.is_empty() && pages.is_empty() {
        page.add(&adw::PreferencesGroup::builder().title("Nothing Found").description(glib::markup_escape_text(&format!("No setting has “{}”", text.trim()))).build());
    }
    page
}

/// The options of one server; the rest follow the other pages.
fn servers_page(rows: &Rows) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::new();
    let servers = options::servers();
    if servers.is_empty() {
        page.add(&adw::PreferencesGroup::builder().title("No Servers Yet").description("Hosts from ~/.ssh/config and servers among the favorites appear here.").build());
        return page;
    }
    let choose = adw::PreferencesGroup::new();
    let which = adw::ComboRow::builder()
        .title("Server")
        .model(&gtk::StringList::new(&servers.iter().map(String::as_str).collect::<Vec<_>>()))
        .enable_search(true)
        .expression(gtk::PropertyExpression::new(gtk::StringObject::static_type(), gtk::Expression::NONE, "string"))
        .build();
    choose.add(&which);
    page.add(&choose);
    let shown: Rc<RefCell<Option<adw::PreferencesGroup>>> = Rc::default();
    let (weak, rows) = (page.downgrade(), rows.clone());
    let fill = move |i: u32| {
        let (Some(page), Some(server)) = (weak.upgrade(), servers.get(i as usize)) else { return };
        if let Some(old) = shown.borrow_mut().take() {
            page.remove(&old);
        }
        let g = adw::PreferencesGroup::builder().title("Options").build();
        for r in options::server_rows(server) {
            g.add(&rows.row(&r, Some(server)));
        }
        page.add(&g);
        *shown.borrow_mut() = Some(g);
    };
    fill(0);
    which.connect_selected_notify(move |r| fill(r.selected()));
    page
}

fn customize_group() -> adw::PreferencesGroup {
    let g = adw::PreferencesGroup::builder().title("Items").build();
    let row = adw::ActionRow::builder().title("Customize Toolbar…").subtitle("Add, remove and arrange toolbar items").activatable(true).build();
    row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    row.connect_activated(|row| crate::toolbar::customize_dialog().present(Some(row)));
    g.add(&row);
    g
}

/// How to fill in the editor command, with examples that can be copied.
fn editor_help() -> adw::PreferencesGroup {
    let g = adw::PreferencesGroup::builder().title("Editor Commands").build();
    for (title, text) in [
        ("Empty", "VS Code (code, codium or code-oss) when installed, otherwise the default application for the file's type."),
        ("A program", "Its name or path, with options, split like a shell command; quote words with spaces. The file is added at the end."),
        ("{file}", "Put {file} where the file belongs, e.g. code --goto {file}. Without it, the file comes last."),
        ("Graphical editors", "code -r  ·  zeditor  ·  kate  ·  gnome-text-editor  ·  subl  ·  gvim"),
        ("Terminal editors", "Run them in a terminal: konsole -e nvim {file}  ·  kitty nvim {file}  ·  ptyxis -- micro {file}"),
        ("Don't wait", "ShellShip starts the editor and carries on, so options such as code --wait are not needed."),
        ("Server files", "ShellShip downloads a working copy to ~/.cache/shellship/edit, opens it, and uploads every save (see below)."),
    ] {
        let row = adw::ActionRow::builder().title(title).subtitle(gtk::glib::markup_escape_text(text)).subtitle_selectable(true).build();
        row.add_css_class("property");
        g.add(&row);
    }
    g
}

// ---- export and import -------------------------------------------------------------------

fn ini_files() -> gio::ListStore {
    let filter = gtk::FileFilter::new();
    filter.set_name(Some("ShellShip settings"));
    filter.add_pattern("*.ini");
    let all = gio::ListStore::new::<gtk::FileFilter>();
    all.append(&filter);
    all
}

fn all_settings_group(dialog: &adw::Dialog, toasts: &adw::ToastOverlay, ctx: &Rc<Ctx>) -> adw::PreferencesGroup {
    let g = adw::PreferencesGroup::builder().title("All Settings").description("The file has favorites and server options too. Passwords and keys are not in it.").build();
    let export = adw::ActionRow::builder().title("Export…").activatable(true).build();
    let weak = toasts.downgrade();
    export.connect_activated(move |row| {
        let window = row.root().and_downcast::<gtk::Window>();
        let weak = weak.clone();
        gtk::FileDialog::builder().title("Export Settings").initial_name("shellship-settings.ini").filters(&ini_files()).build().save(window.as_ref(), gio::Cancellable::NONE, move |r| {
            let Some(file) = r.ok().and_then(|f| f.path()) else { return };
            let text = settings::export(&file).map_or_else(|e| e, |()| format!("Saved to {}", file.display()));
            if let Some(t) = weak.upgrade() {
                t.add_toast(adw::Toast::new(&glib::markup_escape_text(&text)));
            }
        });
    });
    let import = adw::ActionRow::builder().title("Import…").activatable(true).build();
    let (weak, ctx) = (dialog.downgrade(), Rc::downgrade(ctx));
    import.connect_activated(move |row| {
        let Some(window) = row.root().and_downcast::<gtk::Window>() else { return };
        let (weak, ctx) = (weak.clone(), ctx.clone());
        gtk::FileDialog::builder().title("Import Settings").filters(&ini_files()).build().open(Some(&window.clone()), gio::Cancellable::NONE, move |r| {
            if let Some(file) = r.ok().and_then(|f| f.path()) {
                glib::spawn_future_local(ask_import(window, weak, ctx, file));
            }
        });
    });
    g.add(&export);
    g.add(&import);
    g
}

async fn ask_import(window: gtk::Window, dialog: glib::WeakRef<adw::Dialog>, ctx: std::rc::Weak<Ctx>, file: PathBuf) {
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let ask = adw::AlertDialog::builder()
        .heading("Import Settings?")
        .body(format!("All settings are replaced with those in “{name}”. The file also sets the editor and terminal commands, which are programs that ShellShip starts. Import only a file you trust. The present settings are kept as settings.before-import.ini."))
        .build();
    ask.add_responses(&[("cancel", "Cancel"), ("import", "Import")]);
    ask.set_response_appearance("import", adw::ResponseAppearance::Destructive);
    ask.set_close_response("cancel");
    if ask.choose_future(Some(&window)).await != "import" {
        return;
    }
    let Some(ctx) = ctx.upgrade() else { return };
    if let Err(e) = settings::import(&file) {
        ctx.toast(&e);
        return;
    }
    // The lists of servers and terminals may be others now.
    if let Some(d) = dialog.upgrade() {
        d.force_close();
    }
    self::dialog(&ctx).present(Some(&window));
}

// ---- theme previews ---------------------------------------------------------

fn rounded(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    use std::f64::consts::PI;
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -PI / 2.0, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, PI / 2.0);
    cr.arc(x + r, y + h - r, r, PI / 2.0, PI);
    cr.arc(x + r, y + r, r, PI, 1.5 * PI);
    cr.close_path();
}

fn set(cr: &cairo::Context, c: Rgb) {
    cr.set_source_rgb(c.0 as f64, c.1 as f64, c.2 as f64);
}

/// A miniature ShellShip window in a theme's colours.
fn draw_mini(cr: &cairo::Context, w: f64, h: f64, c: &BTreeMap<&str, Rgb>) {
    rounded(cr, 0.5, 0.5, w - 1.0, h - 1.0, 7.0);
    cr.save().ok();
    cr.clip_preserve();
    set(cr, c["window"]);
    let _ = cr.fill();
    // Toolbar with a few buttons.
    set(cr, c["toolbar"]);
    cr.rectangle(0.0, 0.0, w, 15.0);
    let _ = cr.fill();
    set(cr, c["secondary"]);
    for i in 0..3 {
        rounded(cr, 8.0 + i as f64 * 11.0, 5.0, 7.0, 5.0, 1.5);
    }
    let _ = cr.fill();
    set(cr, c["accent"]);
    rounded(cr, w - 22.0, 5.0, 14.0, 5.0, 1.5);
    let _ = cr.fill();
    // Two panes.
    let top = 15.0;
    let half = w / 2.0;
    for pane in 0..2 {
        let x0 = pane as f64 * half;
        set(cr, c["list"]);
        cr.rectangle(x0, top, half, h - top);
        let _ = cr.fill();
        set(cr, c["bars"]);
        cr.rectangle(x0, top, half, 7.0);
        let _ = cr.fill();
        let row_h = 7.0;
        let mut y = top + 7.0;
        let mut i = 0;
        while y < h {
            let selected = (pane == 0 && i == 2) || (pane == 1 && i == 1);
            let bg = if selected {
                if pane == 0 { c["accent"] } else { c["inactive-selection"] }
            } else if i % 2 == 1 {
                c["alternate"]
            } else {
                c["list"]
            };
            set(cr, bg);
            cr.rectangle(x0, y, half, row_h);
            let _ = cr.fill();
            // Icon, then a name.
            set(cr, if i < 3 { c["folder"] } else { c["secondary"] });
            rounded(cr, x0 + 5.0, y + 1.5, 5.0, 4.0, 1.0);
            let _ = cr.fill();
            set(cr, if selected && pane == 0 { Rgb(1.0, 1.0, 1.0) } else { c["text"] });
            rounded(cr, x0 + 13.0, y + 2.5, 18.0 + ((i * 7) % 13) as f64, 2.0, 1.0);
            let _ = cr.fill();
            y += row_h;
            i += 1;
        }
    }
    set(cr, c["lines"]);
    cr.rectangle(half - 0.5, top, 1.0, h - top);
    cr.rectangle(0.0, top - 0.5, w, 1.0);
    let _ = cr.fill();
    cr.restore().ok();
    rounded(cr, 0.5, 0.5, w - 1.0, h - 1.0, 7.0);
    cr.set_source_rgba(0.5, 0.5, 0.5, 0.45);
    cr.set_line_width(1.0);
    let _ = cr.stroke();
}

fn theme_card(id: &'static str, name: &str) -> (gtk::ToggleButton, gtk::DrawingArea) {
    let area = gtk::DrawingArea::builder().content_width(104).content_height(68).build();
    area.set_draw_func(move |_, cr, w, h| {
        let s = settings::get();
        let (w, h) = (w as f64, h as f64);
        if id == "system" {
            // Half dark, half light.
            for (preset, x0) in [("shellship-dark", 0.0), ("light", w / 2.0)] {
                cr.save().ok();
                cr.rectangle(x0, 0.0, w / 2.0, h);
                cr.clip();
                draw_mini(cr, w, h, &theme::colors_of(&s, theme::preset(preset)));
                cr.restore().ok();
            }
        } else {
            draw_mini(cr, w, h, &theme::colors_of(&s, theme::preset(id)));
        }
    });
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).margin_top(6).margin_bottom(4).margin_start(6).margin_end(6).build();
    b.append(&area);
    b.append(&gtk::Label::builder().label(name).build());
    let button = gtk::ToggleButton::builder().child(&b).css_classes(["flat", "shellship-theme-card"]).tooltip_text(name).build();
    (button, area)
}

fn swatch(colour: Rgb, name: &str) -> gtk::ToggleButton {
    let dot = gtk::DrawingArea::builder().content_width(22).content_height(22).build();
    dot.set_draw_func(move |_, cr, w, h| {
        cr.arc(w as f64 / 2.0, h as f64 / 2.0, (w.min(h) as f64) / 2.0, 0.0, std::f64::consts::TAU);
        set(cr, colour);
        let _ = cr.fill();
    });
    gtk::ToggleButton::builder().child(&dot).tooltip_text(name).valign(gtk::Align::Center).css_classes(["flat", "shellship-swatch"]).build()
}

// ---- appearance page -------------------------------------------------------------

struct ColourRow {
    key: &'static str,
    button: gtk::ColorDialogButton,
    reset: gtk::Button,
}

fn set_colour(key: &'static str, value: Rgb) {
    settings::update(Change::Theme, |s| {
        let p = theme::active_preset(s);
        let edits = s.colors.entry(p.id.to_string()).or_default();
        if value.hex() == theme::preset_color(p, key).hex() {
            edits.remove(key);
        } else {
            edits.insert(key.to_string(), value.hex());
        }
        if edits.is_empty() {
            s.colors.remove(p.id);
        }
    });
}

/// `more`: the options of the page besides the theme's own editor.
fn appearance_page(more: &[adw::PreferencesGroup]) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::new();
    // True while widgets are being set from the settings, so their change
    // handlers do not write the same values back.
    let syncing = Rc::new(Cell::new(false));

    // Theme cards.
    let themes = adw::PreferencesGroup::builder().title("Theme").build();
    let cards_box = gtk::Box::builder().spacing(6).halign(gtk::Align::Center).build();
    let mut cards: Vec<(&'static str, gtk::ToggleButton, gtk::DrawingArea)> = Vec::new();
    let mut entries: Vec<(&'static str, &'static str)> = theme::PRESETS.iter().map(|p| (p.id, p.name)).collect();
    entries.push(("system", "Automatic"));
    for (id, name) in entries {
        let (button, area) = theme_card(id, name);
        if let Some((_, first, _)) = cards.first() {
            button.set_group(Some(first));
        }
        let sync = syncing.clone();
        button.connect_toggled(move |b| {
            if b.is_active() && !sync.get() && settings::get().theme != id {
                settings::update(Change::Theme, |s| s.theme = id.to_string());
            }
        });
        cards_box.append(&button);
        cards.push((id, button, area));
    }
    themes.add(&cards_box);
    let automatic_note = gtk::Label::builder()
        .label("Automatic follows the desktop: ShellShip Dark in dark mode, Light in light mode.")
        .css_classes(["dim-label", "caption"])
        .margin_top(8)
        .build();
    themes.add(&automatic_note);
    page.add(&themes);

    // Accent: swatches plus a custom colour.
    let accent_group = adw::PreferencesGroup::new();
    let accent_row = adw::ActionRow::builder().title("Accent colour").subtitle("Selection, progress and focus").build();
    let swatches_box = gtk::Box::builder().spacing(6).valign(gtk::Align::Center).build();
    let mut swatches: Vec<(Rgb, gtk::ToggleButton)> = Vec::new();
    for (name, hex) in theme::ACCENTS {
        let c = Rgb::parse(hex).unwrap();
        let b = swatch(c, name);
        let sync = syncing.clone();
        b.connect_clicked(move |b| {
            if !sync.get() {
                set_colour("accent", c);
                b.set_active(true);
            }
        });
        swatches_box.append(&b);
        swatches.push((c, b));
    }
    let accent_custom = gtk::ColorDialogButton::builder().dialog(&gtk::ColorDialog::builder().with_alpha(false).title("Accent colour").build()).valign(gtk::Align::Center).tooltip_text("Custom colour").build();
    let sync = syncing.clone();
    accent_custom.connect_rgba_notify(move |b| {
        if !sync.get() {
            set_colour("accent", theme::from_rgba(&b.rgba()));
        }
    });
    swatches_box.append(&gtk::Separator::builder().orientation(gtk::Orientation::Vertical).margin_start(4).margin_end(4).build());
    swatches_box.append(&accent_custom);
    accent_row.add_suffix(&swatches_box);
    accent_group.add(&accent_row);
    page.add(&accent_group);
    for g in more {
        page.add(g);
    }

    // Colour editor, one row per colour, grouped as in theme::KEYS.
    let mut rows: Vec<ColourRow> = Vec::new();
    let mut groups: Vec<adw::PreferencesGroup> = Vec::new();
    for (key, label, group_name) in theme::KEYS.iter().filter(|(k, _, _)| *k != "accent") {
        if groups.last().map(|g| g.title().as_str() != format!("{group_name} colours")).unwrap_or(true) {
            let g = adw::PreferencesGroup::builder().title(format!("{group_name} colours")).build();
            page.add(&g);
            groups.push(g);
        }
        let row = adw::ActionRow::builder().title(*label).build();
        let button = gtk::ColorDialogButton::builder().dialog(&gtk::ColorDialog::builder().with_alpha(false).title(*label).build()).valign(gtk::Align::Center).build();
        let reset = gtk::Button::builder().icon_name("edit-undo-symbolic").tooltip_text("Back to the theme's colour").valign(gtk::Align::Center).css_classes(["flat", "circular"]).build();
        let key: &'static str = key;
        let sync = syncing.clone();
        button.connect_rgba_notify(move |b| {
            if !sync.get() {
                set_colour(key, theme::from_rgba(&b.rgba()));
            }
        });
        reset.connect_clicked(move |_| {
            let p = theme::active_preset(&settings::get());
            set_colour(key, theme::preset_color(p, key));
        });
        row.add_suffix(&reset);
        row.add_suffix(&button);
        groups.last().unwrap().add(&row);
        rows.push(ColourRow { key, button, reset });
    }
    let reset_all = gtk::Button::builder().label("Reset All").valign(gtk::Align::Center).css_classes(["flat"]).build();
    reset_all.connect_clicked(|_| {
        settings::update(Change::Theme, |s| {
            let id = theme::active_preset(s).id;
            s.colors.remove(id);
        })
    });
    groups[0].set_header_suffix(Some(&reset_all));

    // Show the settings in the widgets, now and after every change.
    let refresh = {
        let (groups, syncing) = (groups.clone(), syncing.clone());
        move || {
            syncing.set(true);
            let s = settings::get();
            let preset = theme::active_preset(&s);
            let colours = theme::colors_of(&s, preset);
            for (id, button, area) in &cards {
                button.set_active(*id == s.theme);
                area.queue_draw();
            }
            let accent = colours["accent"];
            let mut matched = false;
            for (c, b) in &swatches {
                let on = c.hex() == accent.hex();
                matched |= on;
                b.set_active(on);
            }
            accent_custom.set_rgba(&accent.to_rgba());
            accent_custom.set_tooltip_text(Some(if matched { "Custom colour" } else { "Custom colour (in use)" }));
            let edits = s.colors.get(preset.id);
            for r in &rows {
                r.button.set_rgba(&colours[r.key].to_rgba());
                r.reset.set_opacity(if edits.is_some_and(|e| e.contains_key(r.key)) { 1.0 } else { 0.0 });
                r.reset.set_sensitive(edits.is_some_and(|e| e.contains_key(r.key)));
            }
            let which = if s.theme == "system" { format!("“{}” (Automatic, currently)", preset.name) } else { format!("“{}”", preset.name) };
            groups[0].set_description(Some(&format!("Changes apply to the {which} theme. Every other colour in the window is derived from these.")));
            syncing.set(false);
        }
    };
    refresh();
    let weak = page.downgrade();
    settings::listen(move |change| {
        if weak.upgrade().is_none() {
            return false;
        }
        if change == Change::Theme {
            refresh();
        }
        true
    });
    page
}

// ---- list columns ---------------------------------------------------------------------------

/// The list view's columns: order (up/down), and which show in local folders
/// and on servers. The same as dragging headers or right-clicking them.
fn columns_page() -> adw::PreferencesPage {
    let page = adw::PreferencesPage::new();
    let group = adw::PreferencesGroup::builder()
        .title("List View Columns")
        .description("Top to bottom is left to right. Local folders and servers each have their own set. In the list you can also drag a header to move it, drag its edge to resize it, or right-click it.")
        .build();
    let reset = gtk::Button::builder().label("Reset").valign(gtk::Align::Center).css_classes(["flat"]).build();
    reset.connect_clicked(|_| settings::update(Change::Columns, |s| s.columns = settings::ColumnLayout::default()));
    group.set_header_suffix(Some(&reset));
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    group.add(&list);
    page.add(&group);

    fn fill(list: &gtk::ListBox) {
        while let Some(c) = list.first_child() {
            list.remove(&c);
        }
        let layout = settings::get().columns;
        let order = layout.full_order();
        let n = order.len();
        for (i, id) in order.iter().enumerate() {
            let title = settings::ColumnLayout::ALL.iter().find(|(k, _)| k == id).map_or(id.as_str(), |(_, t)| t);
            let row = adw::ActionRow::builder().title(title).build();
            for (label, remote) in [("Local", false), ("Servers", true)] {
                let check = gtk::CheckButton::builder()
                    .label(label)
                    .active(layout.shows(id, remote))
                    .sensitive(id != "name")
                    .valign(gtk::Align::Center)
                    .build();
                let id = id.clone();
                check.connect_toggled(move |c| {
                    let on = c.is_active();
                    settings::update(Change::Columns, |s| s.columns.set_shown(&id, remote, on));
                });
                row.add_suffix(&check);
            }
            for (icon, tip, step) in [("go-up-symbolic", "Move left", -1isize), ("go-down-symbolic", "Move right", 1)] {
                let b = gtk::Button::builder().icon_name(icon).tooltip_text(tip).valign(gtk::Align::Center).css_classes(["flat", "circular"]).build();
                let target = i.checked_add_signed(step).filter(|&j| j < n);
                b.set_sensitive(target.is_some());
                let id = id.clone();
                b.connect_clicked(move |_| {
                    settings::update(Change::Columns, |s| {
                        let mut order = s.columns.full_order();
                        if let (Some(from), Some(to)) = (order.iter().position(|c| *c == id), target) {
                            let item = order.remove(from);
                            order.insert(to, item);
                            s.columns.order = order;
                        }
                    });
                });
                row.add_suffix(&b);
            }
            list.append(&row);
        }
    }
    fill(&list);
    // Follow changes made in the list itself (drag, header menu) and here.
    let weak = list.downgrade();
    settings::listen(move |change| {
        let Some(list) = weak.upgrade() else { return false };
        if change == Change::Columns {
            // Rebuild after the click that caused it has finished.
            let list = list.clone();
            gtk::glib::idle_add_local_once(move || fill(&list));
        }
        true
    });
    page
}
