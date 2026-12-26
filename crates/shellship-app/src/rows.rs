//! The rows of a form: for each kind of shellship-ui the control of libadwaita, or a plain one in a question. A row is made
//! once and then only told what has changed.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, glib, pango};
use shellship_ui::draw::{self, Btn, Row, RowKind, Tone};
use shellship_ui::{user, words};

use crate::menu::{Menus, quiet};
use crate::{icons, layout, theme};

type Show = Box<dyn Fn(&Row)>;

/// What the rows of a window have in common.
pub struct Ctx {
    pub sheet: String,
    /// Its question, which needs no second time above its field.
    pub title: String,
    pub question: bool,
    /// Rows have a default to go back to.
    pub resets: bool,
    /// Its fields are for a name, not for a path.
    pub short: bool,
    pub menus: Rc<Menus>,
    /// The controls are being set: the user does nothing.
    pub busy: Cell<bool>,
    /// What is typed and not yet left.
    typed: RefCell<Option<(String, String)>>,
    /// The columns of the boxes to tick, as wide in all rows.
    sizes: RefCell<Vec<gtk::SizeGroup>>,
    /// What they mean.
    heads: RefCell<Vec<String>>,
}

impl Ctx {
    pub fn new(sheet: &str, title: &str, question: bool, resets: bool, short: bool, menus: &Rc<Menus>) -> Rc<Ctx> {
        Rc::new(Ctx { sheet: sheet.into(), title: title.into(), question, resets, short, menus: menus.clone(), busy: Cell::default(), typed: RefCell::default(), sizes: RefCell::default(), heads: RefCell::default() })
    }

    /// The field is left, or something else is done: its text counts now.
    pub fn flush(&self) {
        if let Some((id, text)) = self.typed.take() {
            user::row(&self.sheet, &id, &text);
        }
    }

    fn set(&self, id: &str, value: &str) {
        if !self.busy.get() {
            self.flush();
            user::row(&self.sheet, id, value);
        }
    }

    pub fn pick(&self, id: &str, n: u32) {
        if !self.busy.get() && n != gtk::INVALID_LIST_POSITION {
            self.flush();
            user::row_pick(id, n as usize);
        }
    }

    pub fn press(&self, id: &str, button: &str, at: (f32, f32)) {
        self.flush();
        user::row_button(id, button, at);
    }

    fn type_in(&self, id: &str, text: &str) {
        if !self.busy.get() {
            self.typed.replace(Some((id.into(), text.into())));
            user::row_typed(id, text);
        }
    }

    fn typing(&self, id: &str) -> bool {
        self.typed.borrow().as_ref().is_some_and(|(t, _)| t == id)
    }

    pub fn column(&self, n: usize) -> gtk::SizeGroup {
        let mut all = self.sizes.borrow_mut();
        while all.len() <= n {
            all.push(gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal));
        }
        all[n].clone()
    }
}

/// A row on the screen.
pub struct Made {
    pub widget: gtk::Widget,
    pub show: Show,
    /// What gets the keyboard.
    pub field: Option<gtk::Widget>,
}

impl Made {
    pub fn new(widget: &impl IsA<gtk::Widget>, field: Option<&gtk::Widget>, show: impl Fn(&Row) + 'static) -> Made {
        Made { widget: widget.clone().upcast(), show: Box::new(show), field: field.cloned() }
    }
}

pub fn make(ctx: &Rc<Ctx>, r: &Row) -> Made {
    match r.kind {
        RowKind::Heading => heading(),
        RowKind::Switch => switch(ctx, r),
        RowKind::Choice => choice(ctx, r),
        RowKind::Number => number(ctx, r),
        RowKind::Line | RowKind::Text | RowKind::File => text(ctx, r),
        RowKind::Combo => combo(ctx, r),
        RowKind::Password | RowKind::Secret => password(ctx, r),
        RowKind::Colour => colour(ctx, r),
        RowKind::Icon => icon(ctx, r),
        RowKind::Keys => keys(ctx, r),
        RowKind::Example => example(r),
        RowKind::Code => code(),
        RowKind::Tick => tick(ctx, r),
        RowKind::Value => value(ctx, r),
        RowKind::Buttons => buttons(ctx, r, true),
        RowKind::Item => item(ctx, r),
        RowKind::Cells => cells(ctx, r),
        RowKind::Signs => signs(ctx, r),
        RowKind::Note => note(),
        // Chips stand in groups of their own (tiles.rs), and only Qt's version has lists.
        RowKind::Chips | RowKind::List => unreachable!("a row of another part"),
    }
}

// ---- how a control stands in its row -------------------------------------------------------------------

pub fn some(text: &str) -> Option<&str> {
    Some(text).filter(|t| !t.is_empty())
}

fn title(r: &Row) -> glib::GString {
    glib::markup_escape_text(&r.title)
}

/// Put the sign right after the title, or before what is at the end of the row.
fn beside_title(end: &gtk::Box, sign: &gtk::Image) {
    let title = std::iter::successors(end.prev_sibling(), |w| w.prev_sibling()).find(|w| w.has_css_class("title"));
    match (end.parent().and_downcast::<gtk::Box>(), title) {
        (Some(row), Some(title)) => {
            title.set_hexpand(false);
            sign.set_hexpand(true);
            sign.set_halign(gtk::Align::Start);
            row.insert_child_after(sign, Some(&title));
        }
        _ => end.prepend(sign),
    }
}

/// What rows with a control share: the sign with something to know, and the way back to the default.
fn dressed(ctx: &Rc<Ctx>, row: &adw::PreferencesRow, end: Option<gtk::Box>, r: &Row) -> impl Fn(&Row) + use<> {
    // One with colours to take has its own among them.
    let reset = (ctx.resets && (r.kind != RowKind::Colour || r.buttons.is_empty())).then(|| {
        let b = gtk::Button::builder().icon_name("edit-undo-symbolic").tooltip_text(if r.kind == RowKind::Colour { words::RESET_COLOR } else { words::RESET }).valign(gtk::Align::Center).css_classes(["flat", "circular"]).build();
        let (c, id) = (ctx.clone(), r.id.clone());
        b.connect_clicked(move |_| {
            c.flush();
            user::row_default(&id);
        });
        b
    });
    if let Some(b) = &reset {
        // Before the control, so that all controls end at the same edge.
        match (&end, row.downcast_ref::<adw::ActionRow>()) {
            (Some(end), _) => end.append(b),
            (None, Some(row)) => {
                row.add_suffix(b);
                if let Some(all) = b.parent().and_downcast::<gtk::Box>() {
                    all.reorder_child_after(b, gtk::Widget::NONE);
                }
            }
            (None, None) => {}
        }
    }
    if !r.help.is_empty() {
        let sign = layout::hint(&r.help);
        let all = if ctx.short { None } else { end }.or_else(|| {
            let row = row.downcast_ref::<adw::ActionRow>()?;
            row.add_suffix(&sign);
            // Behind a short field.
            let all = sign.parent().and_downcast::<gtk::Box>().filter(|_| !ctx.short)?;
            all.remove(&sign);
            Some(all)
        });
        if let Some(all) = all {
            beside_title(&all, &sign);
        }
    }
    let row = row.downgrade();
    move |r| {
        if let Some(row) = row.upgrade() {
            row.set_sensitive(r.enabled);
        }
        if let Some(b) = &reset {
            // It keeps its place, so that nothing moves when it appears.
            b.set_opacity(if r.changed { 1.0 } else { 0.0 });
            b.set_sensitive(r.changed);
        }
    }
}

/// Its name is left out where the question says the same.
pub fn is_named(ctx: &Ctx, r: &Row) -> bool {
    // Pictures have their name above them already.
    !r.title.is_empty() && r.title != ctx.title && r.kind != RowKind::Signs
}

/// A control that is as wide as the window: below its name.
fn below_name(ctx: &Ctx, control: &gtk::Widget, r: &Row) -> gtk::Box {
    let all = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(layout::half()).build();
    if is_named(ctx, r) {
        all.append(&gtk::Label::builder().label(&r.title).xalign(0.0).css_classes(["caption", "dim-label"]).build());
    }
    all.append(control);
    all
}

/// The row with `control` in the place that it needs, and what shows the rest of the row.
fn framed(ctx: &Rc<Ctx>, control: &gtk::Widget, r: &Row) -> (gtk::Widget, Show) {
    if ctx.question {
        let (all, c) = (below_name(ctx, control, r), control.clone());
        return (all.upcast(), Box::new(move |r| c.set_sensitive(r.enabled)));
    }
    // Command lines need the whole width. The style classes are those of an ActionRow.
    if r.id.ends_with("command") || ["editor", "leave-out"].contains(&r.id.as_str()) {
        let name = gtk::Label::builder().label(&r.title).xalign(0.0).wrap(true).hexpand(true).css_classes(["title"]).build();
        control.update_relation(&[gtk::accessible::Relation::LabelledBy(&[name.upcast_ref()])]);
        let (head, end) = (layout::line(1), layout::line(1));
        head.append(&name);
        head.append(&end);
        let all = layout::column(1);
        all.add_css_class("header");
        all.set_margin_top(layout::units(1));
        all.set_margin_bottom(layout::units(1));
        all.append(&head);
        all.append(control);
        control.set_width_request(-1);
        let row = adw::PreferencesRow::builder().title(&r.title).use_markup(false).activatable(false).focusable(false).child(&all).build();
        let show = dressed(ctx, &row, Some(end), r);
        return (row.upcast(), Box::new(show));
    }
    // Tab goes to the control, not to the row first. Below facts that come first the row has the keyboard: letters do nothing there.
    let row = adw::ActionRow::builder().title(title(r)).activatable_widget(control).focusable(ctx.short).build();
    row.add_suffix(control);
    let show = dressed(ctx, row.upcast_ref(), None, r);
    (row.upcast(), Box::new(show))
}

// ---- texts -----------------------------------------------------------------------------------------------

/// The text of a field goes to shellship-ui with each letter, and when it is left.
fn typed(ctx: &Rc<Ctx>, field: &(impl IsA<gtk::Editable> + IsA<gtk::Widget>), id: &str) {
    let (c, i) = (ctx.clone(), id.to_string());
    field.connect_changed(move |e| c.type_in(&i, &e.text()));
    let focus = gtk::EventControllerFocus::new();
    focus.connect_enter(|_| user::field());
    let c = ctx.clone();
    focus.connect_leave(move |_| c.flush());
    field.add_controller(focus);
}

fn enter(ctx: &Ctx) {
    ctx.flush();
    user::enter();
}

/// Show the present text, but not under the user's cursor, where it would remove the space just typed.
fn put(ctx: &Ctx, field: &impl IsA<gtk::Editable>, last: &RefCell<String>, r: &Row) {
    let same = last.replace(r.value.clone()) == r.value;
    if !(same && ctx.typing(&r.id)) && field.text().trim() != r.value.trim() {
        field.set_text(&r.value);
    }
}

fn entry(ctx: &Rc<Ctx>, r: &Row) -> gtk::Entry {
    // The same width with and without a button in it.
    let e = gtk::Entry::builder().valign(gtk::Align::Center).width_chars(1).max_width_chars(1).build();
    if ctx.short {
        e.set_width_chars(20);
        e.set_max_width_chars(-1);
    } else if !ctx.question {
        e.set_width_request(layout::chars(31));
    }
    typed(ctx, &e, &r.id);
    let c = ctx.clone();
    e.connect_activate(move |_| enter(&c));
    e
}

/// A field with a button that does something with its text.
fn applied(ctx: &Rc<Ctx>, r: &Row, button: &str) -> Made {
    let w = adw::EntryRow::builder().title(title(r)).show_apply_button(true).build();
    typed(ctx, &w, &r.id);
    let (c, id, button) = (ctx.clone(), r.id.clone(), button.to_string());
    w.connect_apply(move |w| c.press(&id, &button, layout::below(w)));
    let (c, f, last) = (ctx.clone(), w.clone(), RefCell::default());
    Made::new(&w, Some(w.upcast_ref()), move |r| put(&c, &f, &last, r))
}

fn text(ctx: &Rc<Ctx>, r: &Row) -> Made {
    if let Some(b) = r.buttons.first() {
        return applied(ctx, r, &b.id);
    }
    let e = entry(ctx, r);
    if r.kind == RowKind::File {
        // The keys move at once, so not with each letter.
        e.set_editable(r.id != "key-store-folder");
        let at = gtk::EntryIconPosition::Secondary;
        e.set_icon_from_icon_name(at, Some("folder-open-symbolic"));
        e.set_icon_tooltip_text(at, Some(&r.tip));
        let (c, id) = (ctx.clone(), r.id.clone());
        e.connect_icon_press(move |e, _| c.press(&id, "choose", layout::below(e)));
    }
    let (row, rest) = if r.kind == RowKind::Line && !ctx.question { (e.clone().upcast(), Box::new(|_: &Row| {}) as Show) } else { framed(ctx, e.upcast_ref(), r) };
    let (c, f, last) = (ctx.clone(), e.clone(), RefCell::default());
    Made::new(&row, Some(e.upcast_ref()), move |r| {
        rest(r);
        let hint = Some(r.hint.as_str()).filter(|h| !h.is_empty());
        f.set_placeholder_text(hint);
        f.set_tooltip_text(hint.filter(|_| !c.question));
        layout::class(&f, "error", r.bad);
        put(&c, &f, &last, r);
    })
}

fn combo(ctx: &Rc<Ctx>, r: &Row) -> Made {
    let e = entry(ctx, r);
    e.set_width_request(-1);
    e.set_hexpand(true);
    let b = gtk::MenuButton::builder().icon_name("pan-down-symbolic").tooltip_text(words::PICK).valign(gtk::Align::Center).build();
    let (all, names) = names(&e);
    b.set_popover(Some(&all));
    quiet(&b);
    let both = gtk::Box::builder().css_classes(["linked"]).valign(gtk::Align::Center).build();
    both.append(&e);
    both.append(&b);
    if !ctx.question {
        both.set_width_request(if ctx.short { -1 } else { layout::chars(26) });
        both.set_hexpand(false);
    }
    let (row, rest) = framed(ctx, both.upcast_ref(), r);
    let (c, f, last) = (ctx.clone(), e.clone(), RefCell::default());
    Made::new(&row, Some(e.upcast_ref()), move |r| {
        rest(r);
        names(r);
        f.set_placeholder_text(Some(&r.hint));
        put(&c, &f, &last, r);
    })
}

/// The names that can stand in a field: there can be hundreds. And what brings them up to date.
fn names(field: &gtk::Entry) -> (gtk::Popover, impl Fn(&Row) + use<>) {
    let (model, now) = chosen();
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
            let label = gtk::Label::builder().xalign(0.0).build();
            item.property_expression("item").chain_property::<gtk::StringObject>("string").bind(&label, "label", gtk::Widget::NONE);
            item.set_child(Some(&label));
        }
    });
    let list = gtk::ListView::builder().model(&gtk::NoSelection::new(Some(model.clone()))).factory(&factory).single_click_activate(true).build();
    let scroll = gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).max_content_height(layout::lines(15)).propagate_natural_height(true).width_request(layout::chars(22)).build();
    let popover = gtk::Popover::builder().child(&scroll).has_arrow(false).build();
    let (e, p) = (field.downgrade(), popover.downgrade());
    list.connect_activate(move |_, n| {
        if let Some((e, name)) = e.upgrade().zip(model.string(n)) {
            e.set_text(&name);
        }
        if let Some(p) = p.upgrade() {
            p.popdown();
        }
    });
    (popover, move |r| {
        now(r);
    })
}

fn password(ctx: &Rc<Ctx>, r: &Row) -> Made {
    let e = gtk::PasswordEntry::builder().show_peek_icon(true).valign(gtk::Align::Center).build();
    if !ctx.question {
        e.set_width_request(layout::chars(31));
    }
    typed(ctx, &e, &r.id);
    let c = ctx.clone();
    e.connect_activate(move |_| enter(&c));
    let (row, rest) = framed(ctx, e.upcast_ref(), r);
    let (c, f, last) = (ctx.clone(), e.clone(), RefCell::default());
    Made::new(&row, Some(e.upcast_ref()), move |r| {
        rest(r);
        f.set_placeholder_text(Some(&r.hint));
        put(&c, &f, &last, r);
    })
}

// ---- options ---------------------------------------------------------------------------------------------

fn switch(ctx: &Rc<Ctx>, r: &Row) -> Made {
    let row = adw::SwitchRow::builder().title(title(r)).build();
    let (c, id) = (ctx.clone(), r.id.clone());
    row.connect_active_notify(move |w| c.set(&id, if w.is_active() { "true" } else { "false" }));
    let rest = dressed(ctx, row.upcast_ref(), None, r);
    let w = row.clone();
    Made::new(&row, Some(row.upcast_ref()), move |r| {
        rest(r);
        w.set_active(r.on);
    })
}

/// One of a few: a list below a field, or the row itself.
fn choice(ctx: &Rc<Ctx>, r: &Row) -> Made {
    if !r.looks.is_empty() {
        return crate::cards::cards(ctx, r);
    }
    if ctx.question {
        let w = drop_down(ctx, r);
        let (row, rest) = framed(ctx, &w.widget, r);
        return Made::new(&row, Some(&w.widget), move |r| {
            rest(r);
            (w.show)(r);
        });
    }
    let (c, id) = (ctx.clone(), r.id.clone());
    let w = adw::ComboRow::builder().title(title(r)).build();
    w.connect_selected_notify(move |w| c.pick(&id, w.selected()));
    let (rest, chosen) = (dressed(ctx, w.upcast_ref(), None, r), chosen());
    w.set_model(Some(&chosen.0));
    let row = w.clone();
    Made::new(&row, Some(row.upcast_ref()), move |r| {
        rest(r);
        w.set_selected(chosen.1(r));
    })
}

/// The choices alone, without a row around them.
pub fn drop_down(ctx: &Rc<Ctx>, r: &Row) -> Made {
    let (c, id, chosen) = (ctx.clone(), r.id.clone(), chosen());
    // One without a name stands in a bar, and is as high as it.
    let w = gtk::DropDown::builder().model(&chosen.0).vexpand(r.title.is_empty()).build();
    w.connect_selected_notify(move |w| c.pick(&id, w.selected()));
    let field = w.clone();
    Made::new(&field, Some(field.upcast_ref()), move |r| w.set_selected(chosen.1(r)))
}

/// The list of the choices of a row, and what brings it up to date and says which one is chosen.
fn chosen() -> (gtk::StringList, impl Fn(&Row) -> u32) {
    let model = gtk::StringList::new(&[]);
    let (list, was) = (model.clone(), RefCell::new(Vec::new()));
    (model, move |r| {
        if *was.borrow() != r.choices {
            list.splice(0, list.n_items(), &r.choices.iter().map(String::as_str).collect::<Vec<_>>());
            was.replace(r.choices.clone());
        }
        r.choices.iter().position(|l| *l == r.choice).map_or(gtk::INVALID_LIST_POSITION, |n| n as u32)
    })
}

fn number(ctx: &Rc<Ctx>, r: &Row) -> Made {
    let (least, most, step) = (f64::from(r.range.0), f64::from(r.range.1), f64::from(r.range.2));
    let row = adw::SpinRow::builder().title(title(r)).numeric(false).adjustment(&gtk::Adjustment::new(0.0, least, most, step, step, 0.0)).build();
    // The unit, and the word for 0.
    let says: Rc<RefCell<(String, String)>> = Rc::default();
    let s = says.clone();
    row.connect_output(move |w| {
        let n = w.value() as u32;
        let (unit, zero) = &*s.borrow();
        let text = if n == 0 && !zero.is_empty() { zero.clone() } else if unit.is_empty() { n.to_string() } else { format!("{n} {unit}") };
        if w.text() != text {
            w.set_text(&text);
        }
        true
    });
    // "500 KB/s", "500", or the word for 0.
    row.connect_input(|w| {
        let digits: String = w.text().trim().chars().take_while(char::is_ascii_digit).collect();
        Some(Ok(digits.parse().unwrap_or(0.0)))
    });
    let (c, id) = (ctx.clone(), r.id.clone());
    row.connect_value_notify(move |w| c.set(&id, &(w.value() as u32).to_string()));
    let rest = dressed(ctx, row.upcast_ref(), None, r);
    let w = row.clone();
    Made::new(&row, Some(row.upcast_ref()), move |r| {
        rest(r);
        {
            let mut says = says.borrow_mut();
            if !r.unit.is_empty() {
                says.0.clone_from(&r.unit);
            }
            if r.value.is_empty() {
                says.1.clone_from(&r.hint);
            }
        }
        w.set_value(r.value.parse().unwrap_or(0.0));
        w.update();
    })
}

fn colour(ctx: &Rc<Ctx>, r: &Row) -> Made {
    let b = gtk::ColorDialogButton::builder().dialog(&gtk::ColorDialog::builder().with_alpha(false).title(&r.title).build()).valign(gtk::Align::Center).build();
    b.set_tooltip_text(some(&r.hint));
    let (c, id) = (ctx.clone(), r.id.clone());
    b.connect_rgba_notify(move |b| c.set(&id, &theme::hex(&b.rgba())));
    // Those that are ready to take.
    let ready = layout::line(1);
    if !r.buttons.is_empty() {
        for one in &r.buttons {
            let w = swatch(one);
            let (c, id, hex) = (ctx.clone(), r.id.clone(), one.id.clone());
            w.connect_clicked(move |_| c.set(&id, &hex));
            ready.append(&w);
        }
        ready.append(&gtk::Separator::builder().orientation(gtk::Orientation::Vertical).margin_start(layout::half()).margin_end(layout::half()).build());
    }
    ready.append(&b);
    let (row, rest) = framed(ctx, ready.upcast_ref(), r);
    if let Some(row) = row.downcast_ref::<adw::ActionRow>() {
        row.set_activatable_widget(Some(&b));
    }
    let w = b.clone();
    Made::new(&row, Some(b.upcast_ref()), move |r| {
        rest(r);
        let mut at = ready.first_child();
        for one in &r.buttons {
            if let Some(w) = at.and_downcast_ref::<gtk::ToggleButton>() {
                w.set_active(one.on);
            }
            at = at.and_then(|w| w.next_sibling());
        }
        if let Some(c) = r.colour.map(theme::rgba).filter(|c| *c != w.rgba()) {
            w.set_rgba(&c);
        }
    })
}

/// A round button that is this colour.
fn swatch(b: &Btn) -> gtk::ToggleButton {
    let spot = gtk::DrawingArea::builder().content_width(layout::lines(1)).content_height(layout::lines(1)).build();
    let colour = gdk::RGBA::parse(&b.id).unwrap_or(gdk::RGBA::BLACK);
    spot.set_draw_func(move |_, cr, w, h| {
        cr.set_source_rgba(colour.red().into(), colour.green().into(), colour.blue().into(), 1.0);
        cr.arc(f64::from(w) / 2.0, f64::from(h) / 2.0, f64::from(w.min(h)) / 2.0, 0.0, std::f64::consts::TAU);
        // A surface that cannot be painted on says so itself.
        let _ = cr.fill();
    });
    gtk::ToggleButton::builder().child(&spot).tooltip_text(&b.tip).valign(gtk::Align::Center).css_classes(["flat", "shellship-swatch"]).build()
}

fn icon(ctx: &Rc<Ctx>, r: &Row) -> Made {
    let b = gtk::MenuButton::builder().valign(gtk::Align::Center).build();
    let (c, id) = (ctx.clone(), r.id.clone());
    ctx.menus.button(&b, move |at| c.press(&id, "choose", at));
    let (row, rest) = framed(ctx, b.upcast_ref(), r);
    let w = b.clone();
    Made::new(&row, Some(b.upcast_ref()), move |r| {
        rest(r);
        let content = layout::line(1);
        content.append(&icons::small(&r.icon, 16));
        content.append(&gtk::Label::new(Some(&r.hint)));
        w.set_child(Some(&content));
    })
}

fn keys(ctx: &Rc<Ctx>, r: &Row) -> Made {
    let clear = gtk::Button::builder().icon_name("edit-clear-symbolic").tooltip_text(words::NO_SHORTCUT).valign(gtk::Align::Center).css_classes(["flat", "circular"]).build();
    let (c, id) = (ctx.clone(), r.id.clone());
    clear.connect_clicked(move |_| c.set(&id, ""));
    let b = gtk::Button::builder().valign(gtk::Align::Center).width_request(layout::chars(20)).build();
    let (c, id) = (ctx.clone(), r.id.clone());
    b.connect_clicked(move |b| c.press(&id, "keys", layout::below(b)));
    let (row, rest) = framed(ctx, b.upcast_ref(), r);
    if let Some(all) = b.parent().and_downcast::<gtk::Box>() {
        all.insert_child_after(&clear, b.prev_sibling().as_ref());
    }
    let w = b.clone();
    Made::new(&row, Some(b.upcast_ref()), move |r| {
        rest(r);
        let none = r.value.is_empty();
        w.set_label(if r.on { words::PRESS_THE_KEYS } else if none { words::NONE } else { &r.value });
        layout::class(&w, "dim-label", none && !r.on);
        clear.set_opacity(if none { 0.0 } else { 1.0 });
        clear.set_sensitive(!none);
    })
}

fn tick(ctx: &Rc<Ctx>, r: &Row) -> Made {
    let w = gtk::CheckButton::with_label(&r.title);
    let (c, id) = (ctx.clone(), r.id.clone());
    w.connect_active_notify(move |w| c.set(&id, if w.is_active() { "true" } else { "false" }));
    let t = w.clone();
    Made::new(&w, Some(w.upcast_ref()), move |r| {
        t.set_active(r.on);
        t.set_sensitive(r.enabled);
    })
}

// ---- things to read ----------------------------------------------------------------------------------------

/// In a question; in the other windows it is the title of a group.
fn heading() -> Made {
    let w = gtk::Label::builder().xalign(0.0).css_classes(["heading"]).build();
    let l = w.clone();
    Made::new(&w, None, move |r| l.set_label(&r.title))
}

fn note() -> Made {
    let w = gtk::Label::builder().xalign(0.0).wrap(true).css_classes(["dim-label"]).build();
    let l = w.clone();
    Made::new(&w, None, move |r| {
        // Numbers, or words.
        l.set_label(if r.value.is_empty() { &r.title } else { &r.value });
        l.set_css_classes(&[if r.bad { "error" } else if r.warns { "warning" } else if r.value.is_empty() { "dim-label" } else { "monospace" }]);
    })
}

fn code() -> Made {
    let all = layout::column(1);
    let text = |classes: &[&str]| gtk::Label::builder().wrap(true).wrap_mode(pango::WrapMode::Char).selectable(true).css_classes(classes).build();
    let (first, more) = (text(&["monospace"]), text(&["monospace", "caption"]));
    more.set_xalign(0.0);
    more.set_wrap_mode(pango::WrapMode::Word);
    let inside = gtk::Expander::builder().label(words::DETAILS).child(&more).build();
    all.append(&first);
    all.append(&inside);
    Made::new(&all, None, move |r| {
        first.set_label(&r.value);
        first.set_visible(!r.value.is_empty());
        more.set_label(&r.detail);
        inside.set_visible(!r.detail.is_empty());
    })
}

fn example(r: &Row) -> Made {
    let w = adw::ActionRow::builder().title(title(r)).subtitle_selectable(true).css_classes(["property"]).build();
    let row = w.clone();
    Made::new(&w, None, move |r| row.set_subtitle(&glib::markup_escape_text(&r.value)))
}

/// Its value is what it is for; with buttons it is the state of the thing that they change.
fn value(ctx: &Rc<Ctx>, r: &Row) -> Made {
    if ctx.question {
        let w = gtk::Label::builder().xalign(0.0).wrap(true).selectable(true).build();
        let (all, l) = (below_name(ctx, w.upcast_ref(), r), w.clone());
        return Made::new(&all, None, move |r| l.set_label(&r.value));
    }
    let row = adw::ActionRow::builder().title(title(r)).build();
    if r.buttons.is_empty() {
        row.add_css_class("property");
        row.set_subtitle_selectable(true);
    } else {
        row.set_focusable(false);
    }
    let (end, w, c) = (layout::line(1), row.clone(), ctx.clone());
    end.set_valign(gtk::Align::Center);
    if !r.help.is_empty() {
        row.add_suffix(&layout::hint(&r.help));
    }
    let was = RefCell::new(Vec::new());
    Made::new(&row, None, move |r| {
        w.set_subtitle(&glib::markup_escape_text(&r.value));
        w.set_sensitive(r.enabled);
        // Without a button it would take room as well.
        if end.parent().is_none() && !r.buttons.is_empty() {
            w.add_suffix(&end);
        }
        fill(&c, &end, &was, r, &["text-button"], &["flat", "circular"]);
    })
}

// ---- rows with buttons ---------------------------------------------------------------------------------------

/// This button is the row itself.
const OPEN: &str = "open";

/// The buttons of a row, made again when they are others.
fn fill(ctx: &Rc<Ctx>, to: &gtk::Box, was: &RefCell<Vec<Btn>>, r: &Row, words: &[&str], picture: &[&str]) {
    if *was.borrow() == r.buttons {
        return;
    }
    was.replace(r.buttons.clone());
    while let Some(c) = to.first_child() {
        to.remove(&c);
    }
    for b in r.buttons.iter().filter(|b| b.id != OPEN) {
        let (c, id) = (ctx.clone(), r.id.clone());
        let w = crate::bottom::button(b, move |button, at| c.press(&id, button, at));
        w.set_css_classes(if b.label.is_empty() { picture } else { words });
        to.append(&w);
    }
}

/// Beside the title of a group: `flat`, as there is a frame around none of its neighbours.
pub fn buttons(ctx: &Rc<Ctx>, r: &Row, flat: bool) -> Made {
    let (all, c) = (layout::line(1), ctx.clone());
    if !r.help.is_empty() {
        all.append(&layout::hint(&r.help));
    }
    let (own, w) = (layout::line(1), RefCell::new(Vec::new()));
    all.append(&own);
    Made::new(&all, None, move |r| fill(&c, &own, &w, r, &[if flat { "flat" } else { "text-button" }], &["flat"]))
}

/// A button that has a row to itself.
pub fn link(ctx: &Rc<Ctx>, r: &Row, n: usize) -> Made {
    let row = adw::ActionRow::builder().activatable(true).build();
    if let Some(b) = r.buttons.get(n) {
        if !b.icon.is_empty() {
            row.add_prefix(&icons::sign(&b.icon));
            row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        }
        let (c, id, button) = (ctx.clone(), r.id.clone(), b.id.clone());
        row.connect_activated(move |w| c.press(&id, &button, layout::below(w)));
    }
    let w = row.clone();
    Made::new(&row, Some(row.upcast_ref()), move |r| {
        if let Some(b) = r.buttons.get(n) {
            w.set_title(&glib::markup_escape_text(&b.label));
            w.set_sensitive(b.enabled);
        }
    })
}

/// Nothing but words: the place for the rest would take room as well.
pub fn is_bare(r: &Row) -> bool {
    r.kind == RowKind::Item && r.value.is_empty() && r.badges.is_empty() && r.cells.is_empty() && r.buttons.is_empty()
}

fn item(ctx: &Rc<Ctx>, r: &Row) -> Made {
    let row = adw::ActionRow::builder().focusable(false).build();
    if !r.icon.is_empty() {
        row.add_prefix(&icons::icon(&r.icon));
    }
    let keys = gtk::Label::builder().css_classes(["dim-label"]).build();
    let badges = gtk::Box::builder().valign(gtk::Align::Center).build();
    let bare = is_bare(r);
    if !bare {
        row.add_suffix(&keys);
        row.add_suffix(&badges);
    }
    let shown = RefCell::new(Vec::new());
    let boxes: Vec<_> = (0..r.cells.len()).map(|n| tick_of(ctx, r, n)).collect();
    for b in &boxes {
        b.set_valign(gtk::Align::Center);
        row.add_suffix(b);
    }
    let end = gtk::Box::builder().valign(gtk::Align::Center).spacing(if boxes.is_empty() { 0 } else { layout::units(1) }).build();
    if !bare {
        row.add_suffix(&end);
    }
    if let Some(open) = r.buttons.iter().find(|b| b.id == OPEN) {
        if !open.icon.is_empty() {
            row.add_suffix(&icons::sign(&open.icon));
        }
        row.set_activatable(true);
        let (c, id) = (ctx.clone(), r.id.clone());
        row.connect_activated(move |w| c.press(&id, OPEN, layout::below(w)));
    }
    if !r.among.is_empty() {
        let from = gtk::DragSource::builder().content(&gdk::ContentProvider::for_value(&dragged(&r.among, &r.id))).build();
        row.add_controller(from);
        drop_on(&row, r);
    }
    let (w, c, was) = (row.clone(), ctx.clone(), RefCell::new(Vec::new()));
    Made::new(&row, None, move |r| {
        w.set_title(&glib::markup_escape_text(&r.title));
        w.set_subtitle(&glib::markup_escape_text(&r.detail));
        w.set_sensitive(r.enabled);
        // One without a name says that there is nothing.
        layout::class(&w, "dim-label", r.id.is_empty() && r.detail.is_empty());
        w.set_subtitle_selectable(!w.is_activatable() && r.among.is_empty() && !r.id.is_empty());
        layout::class(&w, "chosen", r.on);
        show_boxes(&boxes, r);
        keys.set_label(&r.value);
        keys.set_visible(!r.value.is_empty());
        if *shown.borrow() != r.badges {
            shown.replace(r.badges.clone());
            while let Some(b) = badges.first_child() {
                badges.remove(&b);
            }
            r.badges.iter().for_each(|b| badges.append(&badge(b)));
        }
        badges.set_visible(!r.badges.is_empty());
        fill(&c, &end, &was, r, &["flat"], &["flat", "circular"]);
        end.set_visible(end.first_child().is_some());
    })
}

/// A word about a thing, with a ground of its own.
fn badge(b: &draw::Badge) -> gtk::Label {
    let tone = match b.tone {
        Tone::Neutral => "neutral",
        Tone::Good => "accent",
        Tone::Warning => "warning",
    };
    gtk::Label::builder().label(&b.label).tooltip_text(&b.tip).has_tooltip(!b.tip.is_empty()).valign(gtk::Align::Center).css_classes(["shellship-badge", tone]).build()
}

/// What a drag has with it: only those with the same word take it.
pub fn dragged(among: &str, id: &str) -> glib::Value {
    format!("{among}\n{id}").to_value()
}

pub fn undragged(value: &glib::Value, among: &str) -> Option<String> {
    let text = value.get::<String>().ok()?;
    text.split_once('\n').filter(|(a, _)| *a == among).map(|(_, id)| id.into())
}

/// A row of the same list can be let go on this one: it comes before or behind it.
pub fn drop_on(w: &impl IsA<gtk::Widget>, r: &Row) {
    let target = gtk::DropTarget::new(glib::Type::STRING, gdk::DragAction::COPY);
    let half = |t: &gtk::DropTarget, y: f64| t.widget().is_some_and(|w| y * 2.0 > f64::from(w.height()));
    let mark = |t: &gtk::DropTarget, behind: Option<bool>| {
        if let Some(w) = t.widget() {
            layout::class(&w, "shellship-before", behind == Some(false));
            layout::class(&w, "shellship-behind", behind == Some(true));
        }
    };
    target.connect_motion(move |t, _, y| {
        mark(t, Some(half(t, y)));
        gdk::DragAction::COPY
    });
    target.connect_leave(move |t| mark(t, None));
    let (among, id) = (r.among.clone(), r.id.clone());
    target.connect_drop(move |t, value, _, y| {
        mark(t, None);
        let Some(from) = undragged(value, &among) else { return false };
        // Behind a title is the beginning of its list.
        user::row_moved(&from, &id, half(t, y) != id.starts_with("begin:"));
        true
    });
    w.add_controller(target);
}

// ---- boxes and pictures ----------------------------------------------------------------------------------------

/// The box for one of the cells of a row.
fn tick_of(ctx: &Rc<Ctx>, r: &Row, n: usize) -> gtk::CheckButton {
    let cell = &r.cells[n];
    let b = gtk::CheckButton::with_label(&cell.label);
    b.set_tooltip_text(some(&cell.tip));
    let (c, id) = (ctx.clone(), r.id.clone());
    b.connect_active_notify(move |b| {
        if !c.busy.get() {
            c.press(&id, &n.to_string(), layout::below(b));
        }
    });
    b
}

fn show_boxes(boxes: &[gtk::CheckButton], r: &Row) {
    for (b, cell) in boxes.iter().zip(&r.cells) {
        b.set_active(cell.on);
        b.set_inconsistent(cell.part);
        b.set_sensitive(cell.enabled);
    }
}

/// The first row has the titles of the columns.
fn cells(ctx: &Rc<Ctx>, r: &Row) -> Made {
    let all = gtk::Box::builder().spacing(layout::units(3)).halign(gtk::Align::Center).margin_bottom(layout::units(1)).build();
    let head = r.id == "head";
    let name: gtk::Widget = if head { gtk::Box::default().upcast() } else { gtk::Label::builder().label(&r.title).xalign(0.0).build().upcast() };
    ctx.column(0).add_widget(&name);
    all.append(&name);
    if head {
        ctx.heads.replace(r.cells.iter().map(|c| c.label.clone()).collect());
    }
    let mut boxes = Vec::new();
    for (n, cell) in r.cells.iter().enumerate() {
        let w: gtk::Widget = if head && cell.label.is_empty() {
            gtk::Box::default().upcast()
        } else if head {
            gtk::Label::builder().label(&cell.label).css_classes(["caption", "dim-label"]).build().upcast()
        } else {
            // The head of the column says it already.
            let said = ctx.heads.borrow().get(n) == Some(&cell.label);
            let b = tick_of(ctx, r, n);
            boxes.push(b.clone());
            if said {
                b.update_property(&[gtk::accessible::Property::Label(&cell.label)]);
                b.set_label(None);
                b.set_halign(gtk::Align::Center);
                b.set_hexpand(true);
                let middle = gtk::Box::default();
                middle.append(&b);
                middle.upcast()
            } else {
                b.set_halign(gtk::Align::Start);
                b.upcast()
            }
        };
        ctx.column(n + 1).add_widget(&w);
        all.append(&w);
    }
    let w = all.clone();
    Made::new(&all, None, move |r| {
        w.set_sensitive(r.enabled);
        show_boxes(&boxes, r);
    })
}

fn signs(ctx: &Rc<Ctx>, _: &Row) -> Made {
    let all = layout::line(1);
    let (w, c, was) = (all.clone(), ctx.clone(), RefCell::new(Vec::<Btn>::new()));
    Made::new(&all, None, move |r| {
        if *was.borrow() == r.buttons {
            return;
        }
        was.replace(r.buttons.clone());
        w.first_child().iter().for_each(|c| w.remove(c));
        let grid = gtk::Grid::builder().column_homogeneous(true).halign(gtk::Align::Start).build();
        for (n, b) in r.buttons.iter().enumerate() {
            let one = gtk::ToggleButton::builder().child(&icons::small(&b.icon, 20)).tooltip_text(&b.tip).active(b.on).css_classes(["flat"]).build();
            let (c, id, button) = (c.clone(), r.id.clone(), b.id.clone());
            one.connect_clicked(move |w| c.press(&id, &button, layout::below(w)));
            // As many as a group has: the groups stay below each other when some are left out.
            grid.attach(&one, n as i32, 0, 1, 1);
        }
        w.append(&grid);
    })
}
