//! Keyboard Shortcuts (Ctrl+?): every shortcut, read from the application's
//! accelerators so the list is always what ShellShip actually does.

use adw::prelude::*;

const GROUPS: &[(&str, &[(&str, &str)])] = &[
    ("Navigation", &[
        ("win.back", "Back"),
        ("win.forward", "Forward"),
        ("win.go-up", "Enclosing folder (also Backspace)"),
        ("win.go-home", "Home folder"),
        ("win.reload", "Reload"),
        ("win.quick-open", "Quick Open"),
        ("win.sync-browsing", "Sync Browsing"),
    ]),
    ("Tabs and Panes", &[
        ("win.new-tab", "New tab"),
        ("win.close-tab", "Close tab"),
        ("win.open-in-new-tab", "Open the folder in a new tab"),
        ("win.open-in-other", "Open the folder in the other pane"),
        ("win.swap-panes", "Swap the panes"),
        ("win.mark-differences", "Mark what differs between the panes"),
        ("win.filter", "Show only names with a text"),
        ("win.show-sidebar", "Sidebar"),
        ("win.show-transfers", "Transfers"),
        ("win.show-hidden", "Hidden files"),
        ("win.view-mode::list", "List view"),
        ("win.view-mode::icons", "Icon view"),
        ("win.view-mode::columns", "Column view"),
        ("win.view-options", "View options of the folder"),
    ]),
    ("Files", &[
        ("win.copy-to-other", "Copy to the other pane"),
        ("win.copy-with-options", "Copy with options for this copy alone"),
        ("win.move-to-other", "Move to the other pane"),
        ("win.copy-to", "Copy to a folder"),
        ("win.move-to", "Move to a folder"),
        ("win.new-folder", "New folder"),
        ("win.new-file", "New file"),
        ("win.new-folder-with", "New folder with the selected files"),
        ("win.find", "Find files"),
        ("win.rename", "Rename"),
        ("win.duplicate", "Duplicate"),
        ("win.delete", "Delete (also Delete; Shift+Delete permanently)"),
        ("win.get-info", "Get Info"),
        ("win.checksums", "Checksums"),
        ("win.copy-path", "Copy path"),
        ("win.quick-select", "Select by pattern"),
        ("win.select-invert", "Invert the selection"),
        ("win.add-favorite", "Add folder to Favorites"),
    ]),
    ("Servers and Tools", &[
        ("win.connect", "Connect to server"),
        ("win.terminal", "Terminal here"),
        ("win.sync", "Compare and sync"),
        ("win.ssh-keys", "SSH keys"),
        ("win.workspaces", "Workspaces"),
        ("win.show-log", "Log of the transfers and connections"),
        ("win.preferences", "Settings"),
        ("win.shortcuts", "Keyboard shortcuts"),
        ("win.quit", "Quit"),
    ]),
];

/// What an action is called here.
pub fn name(action: &str) -> String {
    GROUPS.iter().flat_map(|(_, all)| all.iter()).find(|(a, _)| *a == action).map_or_else(|| action.trim_start_matches("win.").replace('-', " "), |(_, l)| l.to_string())
}

pub fn dialog(app: &adw::Application) -> adw::Dialog {
    let page = adw::PreferencesPage::new();
    for (title, items) in GROUPS {
        let group = adw::PreferencesGroup::builder().title(*title).build();
        for (action, label) in *items {
            let accels = app.accels_for_action(action);
            let Some(first) = accels.first() else { continue };
            let keys = accels.iter().filter_map(|a| gtk::accelerator_parse(a.as_str()).map(|(k, m)| gtk::accelerator_get_label(k, m).to_string())).collect::<Vec<_>>().join(", ");
            let row = adw::ActionRow::builder().title(*label).build();
            row.add_suffix(&gtk::Label::builder().label(if keys.is_empty() { first.to_string() } else { keys }).css_classes(["dim-label", "monospace"]).build());
            group.add(&row);
        }

        if *title == "Files" {
            // Keys of the list alone, which a text field has for itself.
            for (label, keys) in [("Preview", "Space"), ("Copy files to the clipboard", "Ctrl+C"), ("Cut files", "Ctrl+X"), ("Paste files, or go to a pasted path or URL", "Ctrl+V")] {
                let row = adw::ActionRow::builder().title(label).build();
                row.add_suffix(&gtk::Label::builder().label(keys).css_classes(["dim-label", "monospace"]).build());
                group.add(&row);
            }
        }
        page.add(&group);
    }
    let own: Vec<_> = shellship_model::commands::all(shellship_model::commands::List::Commands).into_iter().filter(|e| !e.shortcut.is_empty()).collect();
    if !own.is_empty() {
        let group = adw::PreferencesGroup::builder().title("Your Commands").build();
        for e in own {
            let row = adw::ActionRow::builder().title(gtk::glib::markup_escape_text(&e.title)).build();
            row.add_suffix(&gtk::Label::builder().label(&e.shortcut).css_classes(["dim-label", "monospace"]).build());
            group.add(&row);
        }
        page.add(&group);
    }
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&page));
    adw::Dialog::builder().title("Keyboard Shortcuts").content_width(560).content_height(680).child(&view).build()
}
