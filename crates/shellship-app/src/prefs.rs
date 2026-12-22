//! Settings window. Appearance: theme, accent colour, a colour editor for
//! every theme colour, list density; Toolbar: label style and Customize
//! Toolbar…. Every change applies live and is saved at once.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;

use adw::prelude::*;
use gtk::cairo;

use shellship_model::{engine, keystore};

use crate::settings::{self, Change, Density, ToolbarStyle};
use crate::theme::{self, Rgb, RgbaExt};

pub fn dialog() -> adw::PreferencesDialog {
    let d = adw::PreferencesDialog::builder().search_enabled(false).content_width(700).content_height(800).build();
    d.add(&general_page());
    d.add(&appearance_page());
    d.add(&transfers_page());
    d.add(&editing_page());
    d.add(&columns_page());
    d.add(&toolbar_page());
    d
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

fn appearance_page() -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder().title("Appearance").icon_name("applications-graphics-symbolic").build();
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

    // File list options.
    let lists = adw::PreferencesGroup::builder().title("File lists").build();
    let density = adw::ComboRow::builder().title("Row height").model(&gtk::StringList::new(&Density::ALL.map(|d| d.label()))).build();
    let sync = syncing.clone();
    density.connect_selected_notify(move |r| {
        if !sync.get() {
            let d = Density::ALL[r.selected() as usize];
            settings::update(Change::Theme, |s| s.density = d);
        }
    });
    const SIZES: [u32; 7] = [85, 90, 95, 100, 105, 110, 120];
    let text_size = adw::ComboRow::builder().title("Text size").model(&gtk::StringList::new(&SIZES.map(|p| format!("{p} %")).iter().map(String::as_str).collect::<Vec<_>>())).build();
    let sync = syncing.clone();
    text_size.connect_selected_notify(move |r| {
        if !sync.get() {
            let v = SIZES[r.selected() as usize];
            settings::update(Change::Theme, |s| s.list_text = v);
        }
    });
    lists.add(&density);
    lists.add(&text_size);
    page.add(&lists);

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
            density.set_selected(Density::ALL.iter().position(|d| *d == s.density).unwrap_or(1) as u32);
            text_size.set_selected(SIZES.iter().position(|p| *p == s.list_text).unwrap_or(2) as u32);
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

// ---- toolbar page ------------------------------------------------------------------

fn toolbar_page() -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder().title("Toolbar").icon_name("shellship-toolbar-symbolic").build();
    let group = adw::PreferencesGroup::builder()
        .title("Toolbar")
        .description("Right-click the toolbar for the same options.")
        .build();
    let style = adw::ComboRow::builder().title("Show").model(&gtk::StringList::new(&ToolbarStyle::ALL.map(|s| s.label()))).build();
    style.set_selected(ToolbarStyle::ALL.iter().position(|s| *s == settings::get().toolbar.style).unwrap_or(0) as u32);
    style.connect_selected_notify(|r| {
        let want = ToolbarStyle::ALL[r.selected() as usize];
        if settings::get().toolbar.style != want {
            settings::update(Change::Toolbar, |s| s.toolbar.style = want);
        }
    });
    let customize = adw::ActionRow::builder().title("Customize Toolbar…").subtitle("Add, remove and arrange toolbar items").activatable(true).build();
    customize.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    customize.connect_activated(|row| crate::toolbar::customize_dialog().present(Some(row)));
    group.add(&style);
    group.add(&customize);
    page.add(&group);

    let weak = style.downgrade();
    settings::listen(move |change| {
        let Some(style) = weak.upgrade() else { return false };
        if change == Change::Toolbar {
            let want = ToolbarStyle::ALL.iter().position(|s| *s == settings::get().toolbar.style).unwrap_or(0) as u32;
            if style.selected() != want {
                style.set_selected(want);
            }
        }
        true
    });
    page
}

// ---- transfers page ---------------------------------------------------------------

fn transfers_page() -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder().title("Transfers").icon_name("shellship-activities-symbolic").build();
    let s = settings::get();

    let queue = adw::PreferencesGroup::builder().title("Queue").build();
    let at_once = adw::SpinRow::builder()
        .title("Transfers at once")
        .subtitle("More wait in the queue; Start Now runs one anyway")
        .adjustment(&gtk::Adjustment::new(s.transfers_at_once as f64, 1.0, 8.0, 1.0, 1.0, 0.0))
        .build();
    at_once.connect_value_notify(|r| {
        let v = r.value() as u32;
        settings::update(Change::Transfers, |s| s.transfers_at_once = v);
    });
    let retries = adw::SpinRow::builder()
        .title("Retries after a dropped connection")
        .adjustment(&gtk::Adjustment::new(s.transfer_retries as f64, 0.0, 10.0, 1.0, 1.0, 0.0))
        .build();
    retries.connect_value_notify(|r| {
        let v = r.value() as u32;
        settings::update(Change::Transfers, |s| s.transfer_retries = v);
    });
    queue.add(&at_once);
    queue.add(&retries);
    page.add(&queue);

    let speed = adw::PreferencesGroup::builder().title("Speed limits").description("In MB/s; 0 means no limit. Changes apply to running transfers too.").build();
    for (title, current, set) in [
        ("Uploads", s.upload_limit, (|s: &mut settings::Settings, v| s.upload_limit = v) as fn(&mut settings::Settings, u32)),
        ("Downloads", s.download_limit, |s: &mut settings::Settings, v| s.download_limit = v),
    ] {
        let row = adw::SpinRow::builder().title(title).digits(1).adjustment(&gtk::Adjustment::new(current as f64 / 1000.0, 0.0, 10_000.0, 0.5, 10.0, 0.0)).build();
        row.connect_value_notify(move |r| {
            let kb = (r.value() * 1000.0).round() as u32;
            settings::update(Change::Transfers, |s| set(s, kb));
        });
        speed.add(&row);
    }
    page.add(&speed);

    let method = adw::PreferencesGroup::builder().title("Folders").build();
    let tar = adw::SwitchRow::builder()
        .title("Send folders as a tar stream")
        .subtitle("Fastest for thousands of small files, especially on slow links. Needs tar on the server; pausing waits for the stream.")
        .active(s.tar_folders)
        .build();
    tar.connect_active_notify(|r| {
        let v = r.is_active();
        settings::update(Change::Transfers, |s| s.tar_folders = v);
    });
    method.add(&tar);
    page.add(&method);

    let delete = adw::PreferencesGroup::builder().title("Deleting").build();
    let confirm = adw::SwitchRow::builder()
        .title("Ask before moving to the Trash")
        .subtitle("Permanent deletes, and deletes on servers, always ask")
        .active(s.confirm_delete)
        .build();
    confirm.connect_active_notify(|r| {
        let v = r.is_active();
        settings::update(Change::Transfers, |s| s.confirm_delete = v);
    });
    delete.add(&confirm);
    page.add(&delete);
    page
}

// ---- editing page --------------------------------------------------------------------

fn editing_page() -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder().title("Editing").icon_name("document-edit-symbolic").build();
    let s = settings::get();

    let term = adw::PreferencesGroup::builder().title("Terminal").description("On a server, the terminal opens over the tab's connection: already logged in, in the same folder.").build();
    let mut ids = vec!["auto".to_string()];
    let mut labels = vec!["Automatic".to_string()];
    for (id, label) in crate::terminal::installed() {
        ids.push(id.into());
        labels.push(label.into());
    }
    ids.push("custom".into());
    labels.push("Custom Command".into());
    let which = adw::ComboRow::builder().title("Terminal").model(&gtk::StringList::new(&labels.iter().map(String::as_str).collect::<Vec<_>>())).build();
    which.set_selected(ids.iter().position(|i| *i == s.terminal).unwrap_or(0) as u32);
    let custom = adw::EntryRow::builder().title("Command ({dir} = folder, {cmd} = command to run)").text(&s.terminal_custom).visible(s.terminal == "custom").build();
    let c = custom.clone();
    which.connect_selected_notify(move |r| {
        let id = ids[r.selected() as usize].clone();
        c.set_visible(id == "custom");
        settings::update(Change::Editing, |s| s.terminal = id);
    });
    custom.connect_changed(|e| {
        let v = e.text().to_string();
        settings::update(Change::Editing, |s| s.terminal_custom = v);
    });
    term.add(&which);
    term.add(&custom);
    page.add(&term);

    let editor = adw::PreferencesGroup::builder()
        .title("Editor")
        .description("Used by Edit and, if chosen below, by double-clicking a file, on this computer and on servers.")
        .build();
    let command = adw::EntryRow::builder()
        .title("Editor command (empty: VS Code if installed)")
        .text(if s.editor == "auto" { "" } else { s.editor.as_str() })
        .build();

    // How to fill in the command, with examples that can be copied.
    let help = adw::ExpanderRow::builder()
        .title("How to set the editor")
        .subtitle("Placeholders, examples, and what happens with server files")
        .build();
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
        help.add_row(&row);
    }

    let double = adw::ComboRow::builder()
        .title("Double-click on a file")
        .subtitle("Folders always open in the pane")
        .model(&gtk::StringList::new(&["Edit in the editor", "Open with the default application"]))
        .selected(if s.double_click == "open" { 1 } else { 0 })
        .build();
    double.connect_selected_notify(|r| {
        let v = if r.selected() == 1 { "open" } else { "edit" };
        settings::update(Change::Editing, |s| s.double_click = v.into());
    });
    command.connect_changed(|e| {
        let v = e.text().trim().to_string();
        settings::update(Change::Editing, |s| s.editor = if v.is_empty() { "auto".into() } else { v });
    });
    let upload = adw::SwitchRow::builder()
        .title("Upload server files when saved")
        .subtitle("ShellShip checks first that nobody else changed the server copy")
        .active(s.upload_on_save)
        .build();
    upload.connect_active_notify(|r| {
        let v = r.is_active();
        settings::update(Change::Editing, |s| s.upload_on_save = v);
    });
    editor.add(&command);
    editor.add(&help);
    editor.add(&double);
    editor.add(&upload);
    page.add(&editor);
    page
}

// ---- general page ------------------------------------------------------------------------

fn general_page() -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder().title("General").icon_name("preferences-system-symbolic").build();
    let s = settings::get();
    let group = adw::PreferencesGroup::builder().title("Start and Quit").build();
    let restore = adw::SwitchRow::builder().title("Reopen the last tabs").subtitle("Otherwise both panes start in your home folder").active(s.restore_session).build();
    restore.connect_active_notify(|r| {
        let v = r.is_active();
        settings::update(Change::Session, |s| s.restore_session = v);
    });
    let quit = adw::SwitchRow::builder().title("Ask before quitting during transfers").active(s.confirm_quit).build();
    quit.connect_active_notify(|r| {
        let v = r.is_active();
        settings::update(Change::Session, |s| s.confirm_quit = v);
    });
    group.add(&restore);
    group.add(&quit);
    // Which toolkit `shellship` uses; takes effect at the next start.
    const FRONT_ENDS: [(&str, &str); 3] = [("auto", "Match the desktop (Qt on Plasma)"), ("gtk", "GTK"), ("qt", "Qt")];
    let front = adw::ComboRow::builder()
        .title("Interface")
        .subtitle("Takes effect when ShellShip starts again")
        .model(&gtk::StringList::new(&FRONT_ENDS.map(|(_, l)| l)))
        .selected(FRONT_ENDS.iter().position(|(id, _)| *id == s.front_end).unwrap_or(0) as u32)
        .build();
    front.connect_selected_notify(|r| {
        let v = FRONT_ENDS[r.selected() as usize].0;
        settings::update(Change::Session, |s| s.front_end = v.into());
    });
    group.add(&front);
    page.add(&group);

    // What carries the connections.
    let ssh = adw::PreferencesGroup::builder().title("Connections").build();
    let engine = adw::ComboRow::builder()
        .title("SSH")
        .subtitle(engine::HINT)
        .model(&gtk::StringList::new(&engine::CHOICES.iter().map(|(_, l)| *l).collect::<Vec<_>>()))
        .selected(engine::index_of(&s.ssh_engine) as u32)
        .build();
    engine.connect_selected_notify(|r| {
        if let Some((id, _)) = engine::CHOICES.get(r.selected() as usize) {
            settings::update(Change::Session, |s| s.ssh_engine = id.to_string());
        }
    });
    ssh.add(&engine);
    let store = adw::SwitchRow::builder().title("Encrypted key store").subtitle(keystore::HINT).active(s.key_store).build();
    store.connect_active_notify(|r| {
        if let Err(e) = keystore::turn(r.is_active())
            && let Some(d) = r.ancestor(adw::PreferencesDialog::static_type()).and_downcast::<adw::PreferencesDialog>()
        {
            d.add_toast(adw::Toast::builder().title(gtk::glib::markup_escape_text(&e)).timeout(0).build());
        }
    });
    ssh.add(&store);
    page.add(&ssh);

    // How folders are shown, in every pane and view.
    let files = adw::PreferencesGroup::builder().title("Files").build();
    let switch = |title: &str, subtitle: &str, on: bool, set: fn(&mut settings::Settings, bool)| {
        let row = adw::SwitchRow::builder().title(title).subtitle(subtitle).active(on).build();
        row.connect_active_notify(move |r| {
            let v = r.is_active();
            settings::update(Change::Browsing, |s| set(s, v));
        });
        files.add(&row);
        row
    };
    let hidden = switch("Show hidden files", "Names starting with a dot. Also Ctrl+H and the main menu", s.show_hidden, |s, v| s.show_hidden = v);
    switch("Folders first", "Otherwise folders and files are sorted together", s.folders_first, |s, v| s.folders_first = v);
    switch("Show “..”", "A row at the top of each list for the enclosing folder", s.parent_row, |s, v| s.parent_row = v);
    switch("Relative dates", "“Today 09:14” and “Yesterday” instead of the full date", s.relative_dates, |s, v| s.relative_dates = v);
    // A colour option, so it goes through the theme (Change::Theme).
    let zebra = adw::SwitchRow::builder()
        .title("Alternating row colours")
        .subtitle("Every other row slightly darker, in the list and column views")
        .active(s.zebra)
        .build();
    zebra.connect_active_notify(|r| {
        let v = r.is_active();
        settings::update(Change::Theme, |s| s.zebra = v);
    });
    files.add(&zebra);
    let units = adw::ComboRow::builder()
        .title("Size units")
        .model(&gtk::StringList::new(&["KB, MB (1000)", "KiB, MiB (1024)"]))
        .selected(if s.binary_sizes { 1 } else { 0 })
        .build();
    units.connect_selected_notify(|r| {
        let v = r.selected() == 1;
        settings::update(Change::Browsing, |s| s.binary_sizes = v);
    });
    files.add(&units);
    page.add(&files);
    // Ctrl+H or the menu while Settings is open.
    let weak = hidden.downgrade();
    settings::listen(move |change| {
        let Some(row) = weak.upgrade() else { return false };
        if change == Change::Browsing {
            let v = settings::get().show_hidden;
            if row.is_active() != v {
                row.set_active(v);
            }
        }
        true
    });

    let about = adw::PreferencesGroup::builder()
        .title("Opening ShellShip")
        .description("shellship PATH, shellship sftp://user@host:port/path or shellship shellship://alias/path opens a tab in the running window. Dolphin and Files offer “Open in ShellShip”; scripts can use D-Bus: gapplication action io.github.meehien.ShellShip open-location \"'sftp://host/path'\".")
        .build();
    page.add(&about);
    page
}

// ---- list columns ---------------------------------------------------------------------------

/// The list view's columns: order (up/down), and which show in local folders
/// and on servers. The same as dragging headers or right-clicking them.
fn columns_page() -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder().title("Columns").icon_name("view-list-symbolic").build();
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
