//! How the folder of a tab is shown: the menu, and the window with all its
//! options (shellship_model::views).

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use shellship_model::views::{Form, Group};
use gtk::{gio, glib};

use crate::layout;
use crate::optrows::Rows;
use crate::pane::Tab;
use crate::settings::ColumnLayout;

fn choices(action: &str, all: &mut dyn Iterator<Item = (&str, &str)>) -> gio::Menu {
    let m = gio::Menu::new();
    for (id, label) in all {
        m.append(Some(label), Some(&format!("win.{action}::{id}")));
    }
    m
}

pub fn sort_menu() -> gio::Menu {
    let sort = gio::Menu::new();
    sort.append_section(None, &choices("sort-by", &mut ColumnLayout::ALL.iter().copied().filter(|(id, _)| ["name", "size", "modified", "kind", "extension", "owner"].contains(id))));
    sort.append_section(None, &choices("sort-order", &mut [("ascending", "Ascending"), ("descending", "Descending")].into_iter()));
    sort
}

pub fn group_menu() -> gio::Menu {
    choices("group-by", &mut Group::ALL.iter().map(|(_, id, label)| (*id, *label)))
}

pub fn dialog(tab: &Rc<Tab>) -> adw::Dialog {
    let form = Rc::new(RefCell::new(Form::new(&tab.loc.borrow(), &tab.own_view())));
    let back = gtk::Button::builder().css_classes(["flat"]).build();
    let all = gtk::Button::with_label("Apply to All Folders…");
    let show_back = {
        let (form, back) = (form.clone(), back.downgrade());
        move || {
            let Some(b) = back.upgrade() else { return };
            let text = form.borrow().back();
            b.set_visible(text.is_some());
            b.set_label(&text.unwrap_or_default());
        }
    };
    show_back();
    let rows = Rows::form(form.clone(), show_back.clone());
    let page = adw::PreferencesPage::new();
    let shown = form.borrow().rows();
    for g in rows.groups(&shown, |r| r.section.clone()) {
        page.add(&g);
    }
    let bottom = layout::bottom(&[back.upcast_ref()], &[all.upcast_ref()]);
    let view = adw::ToolbarView::builder().content(&page).build();
    view.add_top_bar(&adw::HeaderBar::new());
    view.add_bottom_bar(&bottom);
    let (f, r, s) = (form.clone(), rows.clone(), show_back.clone());
    back.connect_clicked(move |_| {
        f.borrow().go_back();
        r.reload();
        s();
    });
    all.connect_clicked(move |b| {
        let (form, rows, show_back, parent) = (form.clone(), rows.clone(), show_back.clone(), b.root());
        glib::spawn_future_local(async move {
            let (heading, body) = form.borrow().question();
            let d = adw::AlertDialog::builder().heading(heading).body(body).build();
            d.add_responses(&[("cancel", "Cancel"), ("apply", "Apply to All")]);
            d.set_response_appearance("apply", adw::ResponseAppearance::Destructive);
            d.set_close_response("cancel");
            if d.choose_future(parent.as_ref()).await == "apply" {
                form.borrow().apply_to_all();
                rows.reload();
                show_back();
            }
        });
    });
    let d = adw::Dialog::builder().title("View Options").child(&view).build();
    layout::size(&d, "view");
    d
}
