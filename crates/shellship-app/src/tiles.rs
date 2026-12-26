//! The items of the toolbar as pictures: its parts, and below them all items that there are. They are dragged to their
//! places, and back to be removed.

use std::cell::RefCell;
use std::iter::successors;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, glib};
use shellship_ui::draw::{Row, RowKind, Tool, ToolKind};
use shellship_ui::{user, words};

use crate::rows::{self, Ctx, Made};
use crate::{icons, layout};

pub fn is_one(r: &Row) -> bool {
    r.kind == RowKind::Chips
}

/// The whole editor. `wide`: the parts of the toolbar are side by side as on it.
pub fn editor(ctx: &Rc<Ctx>, all: &[&Row], wide: bool) -> (gtk::Box, Vec<Made>) {
    let content = layout::column(2);
    if wide {
        content.set_margin_start(layout::units(1));
        content.set_margin_end(layout::units(1));
    }
    layout::class(&content, "shellship-tb-narrow", !wide);
    let card = gtk::Box::builder().orientation(if wide { gtk::Orientation::Horizontal } else { gtk::Orientation::Vertical }).spacing(layout::units(2)).css_classes(["shellship-tb-preview"]).build();
    content.append(&card);
    let bottom = layout::line(2);
    bottom.set_margin_top(layout::half());
    let mut made = Vec::new();
    for r in all {
        made.push(if is_one(r) && !r.hint.is_empty() {
            let m = zone(ctx, r, wide);
            card.append(&m.widget);
            m
        } else if is_one(r) {
            let head = layout::line(1);
            head.set_margin_top(layout::half());
            head.append(&name(r));
            head.append(&layout::hint(&r.help));
            content.append(&head);
            let m = palette(ctx, r);
            content.append(&m.widget);
            m
        } else if r.kind == RowKind::Buttons {
            let m = rows::buttons(ctx, r, false);
            m.widget.set_hexpand(true);
            m.widget.set_halign(gtk::Align::End);
            bottom.append(&m.widget);
            m
        } else {
            let m = rows::drop_down(ctx, r);
            bottom.append(&gtk::Label::new(Some(&r.title)));
            bottom.append(&m.widget);
            m
        });
    }
    // The part in the middle is only as wide as what is in it.
    for c in children(card.upcast_ref()) {
        c.set_hexpand(c.prev_sibling().is_none() || c.next_sibling().is_none());
    }
    content.append(&bottom);
    (content, made)
}

fn name(r: &Row) -> gtk::Label {
    gtk::Label::builder().label(&r.title).xalign(0.0).css_classes(["shellship-tb-zone-title"]).build()
}

fn children(b: &gtk::Widget) -> impl Iterator<Item = gtk::Widget> + use<> {
    successors(b.first_child(), gtk::Widget::next_sibling)
}

fn picture(t: &Tool) -> gtk::Widget {
    let of = |class: &str| gtk::Box::builder().css_classes([class]).halign(gtk::Align::Center).build();
    let w = match t.kind {
        ToolKind::Button => {
            let b = gtk::Box::builder().spacing(layout::units(1)).halign(gtk::Align::Center).build();
            t.icon.split(' ').for_each(|i| b.append(&icons::icon(i)));
            b
        }
        ToolKind::Search => {
            let (b, i) = (of("shellship-tb-search-chip"), icons::icon(&t.icon));
            i.set_margin_start(layout::units(1));
            b.append(&i);
            b
        }
        ToolKind::Space => of("shellship-tb-space-chip"),
        ToolKind::Flexible => {
            let b = of("shellship-tb-flex-chip");
            b.append(&gtk::Label::builder().label("⟷").css_classes(["dim-label"]).hexpand(true).build());
            b
        }
        ToolKind::Separator => of("shellship-tb-separator-chip"),
    };
    w.set_size_request(-1, layout::lines(1));
    w.set_valign(gtk::Align::Center);
    w.upcast()
}

/// A picture with its name below it, that can be dragged.
fn tile(r: &Row, t: &Tool, class: &str, picture: &gtk::Widget, name: gtk::Label) -> gtk::Box {
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(layout::half()).css_classes([class]).tooltip_text(&t.tip).build();
    b.append(picture);
    b.append(&name);
    let from = gtk::DragSource::builder().actions(gdk::DragAction::MOVE | gdk::DragAction::COPY).content(&gdk::ContentProvider::for_value(&rows::dragged(&r.among, &t.id))).build();
    from.connect_drag_begin(|from, _| {
        // Beside the pointer, so that the line where it would go stays in sight.
        from.set_icon(from.widget().map(|w| gtk::WidgetPaintable::new(Some(&w))).as_ref(), -12, -12);
    });
    b.add_controller(from);
    b
}

/// The place for something let go at x, y: before the first item of that line whose middle is right of x.
fn place(zone: &gtk::Widget, x: f64, y: f64) -> usize {
    let before = |c: gtk::Widget| {
        c.compute_bounds(zone).is_some_and(|b| {
            let (top, bottom, middle) = (f64::from(b.y()), f64::from(b.y() + b.height()), f64::from(b.x() + b.width() / 2.0));
            y < top || (y < bottom && x < middle)
        })
    };
    children(zone).position(before).unwrap_or_else(|| children(zone).count())
}

/// Items can be let go here. The place shows while one is over it: a line before the item at `at`, or behind the last one.
fn takes(w: &impl IsA<gtk::Widget>, r: &Row, places: bool, drop: impl Fn(&str, usize) + 'static) {
    let show = move |t: &gtk::DropTarget, at: Option<(f64, f64)>| {
        let Some(w) = t.widget() else { return 0 };
        layout::class(&w, "drop-hover", at.is_some());
        let at = at.map(|(x, y)| place(&w, x, y));
        let n = children(&w).count();
        for (i, c) in children(&w).enumerate().filter(|_| places) {
            layout::class(&c, "before", at == Some(i));
            layout::class(&c, "behind", i + 1 == n && at == Some(n));
        }
        at.unwrap_or_default()
    };
    let to = gtk::DropTarget::new(glib::Type::STRING, gdk::DragAction::MOVE | gdk::DragAction::COPY);
    to.connect_motion(move |t, x, y| {
        show(t, Some((x, y)));
        gdk::DragAction::MOVE
    });
    to.connect_leave(move |t| {
        show(t, None);
    });
    let among = r.among.clone();
    to.connect_drop(move |t, value, x, y| {
        let at = show(t, Some((x, y)));
        show(t, None);
        let Some(from) = rows::undragged(value, &among) else { return false };
        drop(&from, at);
        true
    });
    w.as_ref().add_controller(to);
}

/// A part of the toolbar.
fn zone(ctx: &Rc<Ctx>, r: &Row, wide: bool) -> Made {
    // Its name is above it, or at its left where they are one below the other.
    let all = gtk::Box::builder().orientation(if wide { gtk::Orientation::Vertical } else { gtk::Orientation::Horizontal }).spacing(layout::half()).build();
    let name = name(r);
    if !wide {
        ctx.column(0).add_widget(&name);
    }
    all.append(&name);
    let there = adw::WrapBox::builder().hexpand(true).child_spacing(layout::half()).line_spacing(layout::half()).css_classes(["shellship-tb-zone"]).build();
    all.append(&there);
    let was = Rc::new(RefCell::new(None::<Vec<Tool>>));
    let (w, id) = (was.clone(), r.id.clone());
    takes(&there, r, true, move |from, at| {
        let to = w.borrow().iter().flatten().nth(at).map_or(id.clone(), |t| t.id.clone());
        user::row_moved(from, &to, false);
    });
    let c = ctx.clone();
    Made::new(&all, None, move |r| {
        if was.borrow().as_ref() == Some(&r.tools) {
            return;
        }
        was.replace(Some(r.tools.clone()));
        children(there.upcast_ref()).collect::<Vec<_>>().iter().for_each(|w| there.remove(w));
        for t in &r.tools {
            let with = gtk::Overlay::builder().child(&picture(t)).build();
            let remove = gtk::Button::builder().child(&gtk::Image::builder().icon_name("window-close-symbolic").pixel_size(10).valign(gtk::Align::Center).build()).tooltip_text(words::REMOVE_TOOL).halign(gtk::Align::End).valign(gtk::Align::Start).css_classes(["image-button", "shellship-tb-remove", "flat"]).build();
            let (c, id) = (c.clone(), t.id.clone());
            remove.connect_clicked(move |b| c.press(&id, "remove", layout::below(b)));
            with.add_overlay(&remove);
            let b = tile(r, t, "shellship-tb-chip", with.upcast_ref(), gtk::Label::new(Some(&t.label)));
            b.set_valign(gtk::Align::Center);
            there.append(&b);
        }
        if r.tools.is_empty() {
            there.append(&gtk::Label::builder().label(&r.hint).css_classes(["dim-label", "shellship-tb-empty"]).hexpand(true).build());
        }
    })
}

/// All that can be on the toolbar.
fn palette(ctx: &Rc<Ctx>, r: &Row) -> Made {
    let space = layout::half() as u32;
    let all = gtk::FlowBox::builder().selection_mode(gtk::SelectionMode::None).homogeneous(true).max_children_per_line(8).min_children_per_line(4).row_spacing(space).column_spacing(space).activate_on_single_click(true).css_classes(["shellship-tb-palette"]).build();
    let was = Rc::new(RefCell::new(Vec::<Tool>::new()));
    let (c, w) = (ctx.clone(), was.clone());
    all.connect_child_activated(move |_, child| {
        let id = usize::try_from(child.index()).ok().and_then(|n| w.borrow().get(n).map(|t| t.id.clone()));
        if let Some(id) = id {
            c.press(&id, "add", layout::below(child));
        }
    });
    let id = r.id.clone();
    takes(&all, r, false, move |from, _| user::row_moved(from, &id, false));
    let w = all.clone();
    Made::new(&all, None, move |r| {
        if *was.borrow() == r.tools {
            return;
        }
        was.replace(r.tools.clone());
        w.remove_all();
        for t in &r.tools {
            let name = gtk::Label::builder().label(&t.label).justify(gtk::Justification::Center).wrap(true).max_width_chars(12).build();
            let b = tile(r, t, "shellship-tb-item", &picture(t), name);
            layout::class(&b, "used", t.on);
            w.append(&b);
        }
    })
}
