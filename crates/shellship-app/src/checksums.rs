//! The Checksums window: the sums of the selected files beside those of the
//! files with the same names in the other pane (shellship-model's checksums.rs).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use shellship_model::checksums::{Kind, Row, Sheet, Sum};

use crate::layout;
use crate::pane::Ctx;

/// What a row of the list shows.
struct Shown {
    icon: gtk::Image,
    name: gtk::Label,
    sums: [gtk::Label; 2],
}

impl Shown {
    fn new(item: &gtk::ListItem, places: &[Option<String>; 2]) -> Shown {
        let icon = gtk::Image::builder().valign(gtk::Align::Start).margin_top(layout::half()).build();
        let name = gtk::Label::builder().xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::Middle).build();
        let texts = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(layout::half()).hexpand(true).build();
        texts.append(&name);
        let sums = [0, 1].map(|side| {
            let l = gtk::Label::builder().xalign(0.0).selectable(true).wrap(true).wrap_mode(gtk::pango::WrapMode::Char).css_classes(["monospace", "caption", "dim-label"]).build();
            l.set_tooltip_text(places[side].as_deref());
            texts.append(&l);
            l
        });
        let b = gtk::Box::builder().spacing(layout::units(2)).margin_top(layout::units(1)).margin_bottom(layout::units(1)).margin_start(layout::units(1)).margin_end(layout::units(1)).build();
        b.append(&icon);
        b.append(&texts);
        item.set_child(Some(&b));
        item.set_activatable(false);
        Shown { icon, name, sums }
    }

    fn show(&self, r: &Row) {
        self.name.set_label(&r.name);
        let (icon, class, hint) = match r.same() {
            Some(true) => ("object-select-symbolic", "success", "The same on both sides"),
            Some(false) => ("dialog-warning-symbolic", "warning", "Different"),
            None => ("text-x-generic-symbolic", "dim-label", ""),
        };
        self.icon.set_icon_name(Some(icon));
        self.icon.set_css_classes(&[class]);
        self.icon.set_tooltip_text(Some(hint).filter(|h| !h.is_empty()));
        for (l, s) in self.sums.iter().zip(&r.sums) {
            l.set_visible(*s != Sum::None);
            l.set_label(s.text());
        }
    }
}

pub fn dialog(ctx: &Rc<Ctx>) {
    let (Some(tab), Some(other)) = (ctx.active_tab(), ctx.other().current()) else { return };
    let sheet = match Sheet::new(&tab.loc.borrow(), &tab.selected_entries(), &other.loc.borrow(), &other.file_names()) {
        Ok(s) => s,
        Err(why) => return ctx.toast(why),
    };
    let places = sheet.places();
    let kinds = gtk::DropDown::from_strings(&Kind::ALL.map(Kind::label));
    let copy = gtk::Button::builder().icon_name("edit-copy-symbolic").tooltip_text("Copy All").build();
    let header = adw::HeaderBar::new();
    header.pack_start(&kinds);
    header.pack_end(&copy);

    let status = gtk::Label::builder().xalign(0.0).wrap(true).build();
    let expected = gtk::Entry::builder().placeholder_text("Paste a sum to compare with").css_classes(["monospace"]).build();
    let answer = gtk::Label::builder().xalign(0.0).wrap(true).visible(false).build();

    // One line per file; its text is only its place in the sheet.
    let numbers: Vec<String> = (0..sheet.rows().len()).map(|i| i.to_string()).collect();
    let model = gtk::StringList::new(&numbers.iter().map(String::as_str).collect::<Vec<_>>());
    let shown: Rc<RefCell<HashMap<gtk::ListItem, Shown>>> = Rc::default();
    let factory = gtk::SignalListItemFactory::new();
    let (s, p) = (shown.clone(), places.clone());
    factory.connect_setup(move |_, item| {
        if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
            s.borrow_mut().insert(item.clone(), Shown::new(item, &p));
        }
    });
    let (s, sh) = (shown.clone(), sheet.clone());
    factory.connect_bind(move |_, item| {
        if let Some(item) = item.downcast_ref::<gtk::ListItem>()
            && let (Some(w), Some(r)) = (s.borrow().get(item), sh.rows().get(item.position() as usize))
        {
            w.show(r);
        }
    });
    let s = shown.clone();
    factory.connect_teardown(move |_, item| {
        if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
            s.borrow_mut().remove(item);
        }
    });
    let list = gtk::ListView::builder().model(&gtk::NoSelection::new(Some(model))).factory(&factory).show_separators(true).css_classes(["card"]).build();

    let body = layout::body();
    if let [Some(a), Some(b)] = &places {
        body.append(&gtk::Label::builder().label(format!("First: {a}\nSecond: {b}")).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).css_classes(["dim-label"]).build());
    }
    body.append(&gtk::ScrolledWindow::builder().child(&list).vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).build());
    body.append(&status);
    body.append(&expected);
    body.append(&answer);
    let view = adw::ToolbarView::builder().content(&body).build();
    view.add_top_bar(&header);
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&view));
    let dialog = adw::Dialog::builder().title(sheet.title()).child(&toasts).build();
    layout::size(&dialog, if places.iter().all(Option::is_some) { "checksums-two" } else { "checksums" });

    let weak = Rc::downgrade(&sheet);
    let refresh: Rc<dyn Fn()> = Rc::new({
        let (expected, answer) = (expected.clone(), answer.clone());
        move || {
            let Some(sheet) = weak.upgrade() else { return };
            let rows = sheet.rows();
            for (item, w) in shown.borrow().iter() {
                if let Some(r) = rows.get(item.position() as usize) {
                    w.show(r);
                }
            }
            drop(rows);
            status.set_label(&sheet.status());
            status.set_visible(!sheet.status().is_empty());
            let text = sheet.compare(&expected.text());
            answer.set_visible(!text.is_empty());
            answer.set_label(&text);
        }
    });
    let start = {
        let (sheet, refresh) = (sheet.clone(), refresh.clone());
        move |kind| {
            let r = refresh.clone();
            sheet.calculate(kind, move || r());
            refresh();
        }
    };
    start(sheet.kind());
    kinds.connect_selected_notify(move |k| start(Kind::ALL[k.selected() as usize % Kind::ALL.len()]));
    expected.connect_changed(move |_| refresh());
    let (sheet2, toasts2) = (sheet.clone(), toasts.downgrade());
    copy.connect_clicked(move |b| {
        b.clipboard().set_text(&sheet2.as_text());
        if let Some(t) = toasts2.upgrade() {
            t.add_toast(adw::Toast::new("Copied"));
        }
    });
    dialog.set_focus(Some(&expected));
    dialog.connect_closed(move |_| sheet.stop());
    dialog.present(ctx.toasts.root().as_ref());
}
