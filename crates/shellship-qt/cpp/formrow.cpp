#include "formrow.h"

#include <QAction>
#include <QApplication>
#include <QCheckBox>
#include <QColorDialog>
#include <QComboBox>
#include <QFontDatabase>
#include <QFrame>
#include <QGroupBox>
#include <QHeaderView>
#include <QKeyEvent>
#include <QLabel>
#include <QLineEdit>
#include <QPainter>
#include <QPlainTextEdit>
#include <QPushButton>
#include <QSignalBlocker>
#include <QSpinBox>
#include <QStyledItemDelegate>
#include <QToolButton>
#include <QTreeWidget>
#include <QVBoxLayout>

#include "chips.h"
#include "layout.h"
#include "look.h"
#include "sheet.h"
#include "window.h"

namespace {

QIcon swatch(const QColor &c) {
    const int size = ui::icon() * 3 / 4;
    QPixmap pm(size, size);
    pm.fill(Qt::transparent);
    QPainter p(&pm);
    p.setRenderHint(QPainter::Antialiasing);
    p.setPen(Qt::NoPen);
    p.setBrush(c);
    p.drawEllipse(1, 1, size - 2, size - 2);
    return QIcon(pm);
}

void clear(QLayout *l) {
    while (QLayoutItem *i = l->takeAt(0)) {
        if (QWidget *w = i->widget())
            delete w;
        else if (QLayout *inner = i->layout())
            clear(inner);
        delete i;
    }
}

bool sameChoices(const QComboBox *c, const bridge::List<bridge::Text> &choices) {
    int n = 0;
    for (const bridge::Text &t : choices)
        if (c->itemText(n++) != QString(t))
            return false;
    return n == c->count();
}

} // namespace

FormRow::FormRow(const QByteArray &sheet, const bridge::Row &row, bridge::Form form, bool first, bool resets, QWidget *parent)
    : QWidget(parent), m_sheet(sheet), m_id(row.id.bytes()), m_key(key(row, first)), m_form(form), m_resets(resets) {
    m_layout = new QVBoxLayout(this);
    const int edge = form == bridge::Form::Rows ? ui::unit() / 2 : 0;
    m_layout->setContentsMargins(0, edge, 0, edge);
    m_layout->setSpacing(0);
    setObjectName(QString::fromUtf8(m_id));
    build(row, first);
    if (m_control) {
        m_control->setAccessibleName(QString(row.title).remove(QLatin1Char('&')));
        m_control->setAccessibleDescription(row.help);
        m_control->setFocusPolicy(Qt::StrongFocus);
        m_control->installEventFilter(this);
    }
    show(row);
}

QByteArray FormRow::key(const bridge::Row &row, bool first) {
    // What is made once: the kind, and the texts beside the control.
    return QByteArray::number(int(row.kind)) + '\n' + row.id.bytes() + '\n' + row.title.bytes() + '\n' + row.help.bytes() + (row.wide ? "\nw" : "")
        + (first && row.kind == bridge::RowKind::Heading ? "\nf" : "");
}

void FormRow::build(const bridge::Row &row, bool first) {
    switch (row.kind) {
    case bridge::RowKind::Heading:
        return heading(row, first);
    case bridge::RowKind::Line:
        return field(row, true, false);
    case bridge::RowKind::Switch:
        return check(row, false);
    case bridge::RowKind::Choice:
        return combo(row, false);
    case bridge::RowKind::Combo:
        return combo(row, true);
    case bridge::RowKind::Number:
        return number(row);
    case bridge::RowKind::Text:
        return field(row, false, false);
    case bridge::RowKind::Password:
        return field(row, false, true);
    case bridge::RowKind::File:
        return file(row);
    case bridge::RowKind::Colour:
        return colour(row);
    case bridge::RowKind::Icon:
        return icon(row);
    case bridge::RowKind::Keys:
        return keys(row);
    case bridge::RowKind::Example:
        return text(row, true);
    case bridge::RowKind::Secret:
        return field(row, true, true);
    case bridge::RowKind::Code:
        return code(row);
    case bridge::RowKind::Tick:
        return check(row, true);
    case bridge::RowKind::Value:
        return row.buttons.size ? stated(row) : text(row, false);
    case bridge::RowKind::Buttons:
        return buttons(row);
    case bridge::RowKind::Item:
        return item(row);
    case bridge::RowKind::Cells:
        return cells(row);
    case bridge::RowKind::Signs:
        return signs(row);
    case bridge::RowKind::List:
        return list(row, first);
    case bridge::RowKind::Chips:
        return chips(row);
    case bridge::RowKind::Note:
        return note(row);
    }
}

void FormRow::show(const bridge::Row &row) {
    m_among = row.among.bytes();
    if (m_reset)
        m_reset->setVisible(m_resets && row.changed);
    if (m_control)
        m_control->setEnabled(row.enabled);
    m_set(row);
}

// Not at once: it may be the one that told what changed all this.
void FormRow::leave() {
    for (QWidget *w : QList<QWidget *>{this, m_title} + m_cells)
        if (w) {
            w->hide();
            w->deleteLater();
        }
}

// ---- what all have ------------------------------------------------------------------------

void FormRow::line(const bridge::Row &row, QWidget *control) {
    m_control = control;
    if (m_form != bridge::Form::Rows) {
        if (!row.title.empty()) {
            m_title = new QLabel(row.title + QLatin1Char(':'), parentWidget());
            m_title->setBuddy(control);
        }
        auto *l = new QHBoxLayout();
        l->setSpacing(ui::unit());
        m_layout->addLayout(l);
        l->addWidget(control, 1);
        if (!row.help.empty())
            l->addWidget(ui::hint(row.help, this));
        return;
    }
    auto *l = new QHBoxLayout();
    l->setSpacing(2 * ui::unit());
    m_layout->addLayout(l);
    auto *head = new QHBoxLayout();
    head->setSpacing(ui::unit());
    auto *title = new QLabel(row.title, this);
    title->setTextFormat(Qt::PlainText);
    title->setWordWrap(true);
    title->setBuddy(control);
    // In one line where there is room; the sign follows the text.
    title->setMaximumWidth(title->fontMetrics().horizontalAdvance(title->text()) + ui::unit());
    head->addWidget(title, 100);
    if (!row.help.empty())
        head->addWidget(ui::hint(row.help, this));
    head->addStretch(1);
    l->addLayout(head, 1);
    m_reset = new QToolButton(this);
    m_reset->setIcon(look::button(QStringLiteral("reset")));
    m_reset->setAutoRaise(true);
    m_reset->setMinimumSize(ui::icon() + 2, ui::icon() + 2);
    m_reset->setToolTip(word::RESET);
    m_reset->setAccessibleName(word::RESET + QStringLiteral(": ") + title->text());
    // It keeps its place, also in windows without defaults: the fields of all windows stand alike.
    QSizePolicy keep = m_reset->sizePolicy();
    keep.setRetainSizeWhenHidden(true);
    m_reset->setSizePolicy(keep);
    connect(m_reset, &QToolButton::clicked, this, [this] {
        // What was typed goes too, although the cursor may still be there.
        if (auto *e = qobject_cast<QLineEdit *>(m_control))
            e->setModified(false);
        bridge::user_row_default(m_id);
    });
    l->addWidget(m_reset, 0, Qt::AlignVCenter);
    if (row.wide) {
        m_layout->addSpacing(ui::unit() / 2);
        m_layout->addWidget(control);
    } else if (qobject_cast<QCheckBox *>(control)) {
        l->addWidget(control, 0, Qt::AlignVCenter);
    } else {
        // All fields have the same place and width: half of the row, up to what a path needs.
        QSizePolicy p = control->sizePolicy();
        p.setHorizontalPolicy(QSizePolicy::Expanding);
        control->setSizePolicy(p);
        control->setMaximumWidth(ui::chars(44));
        l->addWidget(control, 1);
    }
}

bool FormRow::isField() const { return qobject_cast<QLineEdit *>(m_control); }

void FormRow::changed(const QString &value) const { bridge::user_row(m_sheet, m_id, value.toUtf8()); }

void FormRow::press(const QByteArray &button, const QWidget *from) const { bridge::user_row_button(m_id, button, MainWindow::at(from, QPoint(0, from->height()))); }

void FormRow::giveFocus(int part) {
    if (!m_control)
        return;
    m_control->setFocus();
    if (auto *e = qobject_cast<QLineEdit *>(m_control)) {
        if (part > 0)
            e->setSelection(0, int(QString::fromUtf8(e->text().toUtf8().left(part)).size()));
        else
            e->selectAll();
    }
}

bool FormRow::eventFilter(QObject *watched, QEvent *event) {
    // The wheel scrolls the page; it changes a value only in a control that was clicked.
    if (event->type() == QEvent::Wheel && watched == m_control && !m_control->hasFocus()) {
        event->ignore();
        return true;
    }
    return QWidget::eventFilter(watched, event);
}

// ---- the kinds ----------------------------------------------------------------------------

void FormRow::heading(const bridge::Row &row, bool first) {
    m_layout->setContentsMargins(0, 0, 0, 0);
    if (m_form == bridge::Form::Groups)
        m_layout->addWidget(m_box = new QGroupBox(row.title, this));
    else
        m_layout->addWidget(ui::heading(row.title, this, first));
    m_set = [](const bridge::Row &) {};
}

QLineEdit *FormRow::edit(bool hidden) {
    auto *e = new QLineEdit(this);
    if (hidden)
        e->setEchoMode(QLineEdit::Password);
    connect(e, &QLineEdit::textEdited, this, [this](const QString &text) { bridge::user_row_typed(m_id, text.toUtf8()); });
    connect(e, &QLineEdit::editingFinished, this, [this, e] {
        if (!e->isModified())
            return;
        e->setModified(false);
        changed(e->text());
    });
    return e;
}

void FormRow::setText(QLineEdit *e, const QString &text) const {
    // Not under the user's cursor.
    if (e->text() != text && !(e->isModified() && e->hasFocus()))
        e->setText(text);
}

void FormRow::field(const bridge::Row &row, bool alone, bool hidden) {
    QLineEdit *e = edit(hidden);
    if (alone && m_form == bridge::Form::Rows) {
        m_control = e;
        m_layout->setContentsMargins(0, 0, 0, 0);
        m_layout->addWidget(e);
    } else {
        line(row, e);
    }
    m_set = [this, e](const bridge::Row &r) {
        e->setPlaceholderText(r.hint);
        if (r.mono)
            e->setFont(QFontDatabase::systemFont(QFontDatabase::FixedFont));
        setText(e, r.value);
        QPalette p;
        if (r.bad)
            p.setColor(QPalette::Text, QColor(0xda, 0x44, 0x53));
        e->setPalette(p);
    };
}

void FormRow::file(const bridge::Row &row) {
    field(row, false, false);
    auto *e = static_cast<QLineEdit *>(m_control);
    QAction *a = e->addAction(QIcon::fromTheme(QStringLiteral("document-open-folder"), QIcon::fromTheme(QStringLiteral("folder-open"))), QLineEdit::TrailingPosition);
    a->setToolTip(word::CHOOSE);
    connect(a, &QAction::triggered, this, [this, e] { press("choose", e); });
}

void FormRow::combo(const bridge::Row &row, bool typed) {
    auto *c = new QComboBox(this);
    c->setSizeAdjustPolicy(m_form == bridge::Form::Rows ? QComboBox::AdjustToMinimumContentsLengthWithIcon : QComboBox::AdjustToContents);
    line(row, c);
    connect(c, &QComboBox::activated, this, [this](int n) { bridge::user_row_pick(m_id, n); });
    if (typed) {
        c->setEditable(true);
        c->setInsertPolicy(QComboBox::NoInsert);
        c->setCompleter(nullptr);
        QLineEdit *e = edit(false);
        c->setLineEdit(e);
    }
    m_set = [this, c, typed](const bridge::Row &r) {
        const QSignalBlocker quiet(c);
        if (!sameChoices(c, r.choices)) {
            const QString now = typed ? c->currentText() : QString();
            c->clear();
            for (const bridge::Text &t : r.choices)
                c->addItem(t);
            if (typed)
                c->setEditText(now);
        }
        if (typed) {
            c->lineEdit()->setPlaceholderText(r.hint);
            setText(c->lineEdit(), r.value);
        } else {
            c->setCurrentIndex(c->findText(r.choice));
        }
    };
}

void FormRow::number(const bridge::Row &row) {
    auto *s = new QSpinBox(this);
    s->setRange(int(row.range.least), int(row.range.most));
    s->setSingleStep(int(row.range.step));
    // Typing 2500 is one change, not four.
    s->setKeyboardTracking(false);
    line(row, s);
    connect(s, &QSpinBox::valueChanged, this, [this](int v) { changed(QString::number(v)); });
    m_set = [s](const bridge::Row &r) {
        const QSignalBlocker quiet(s);
        // The least one can have a word of its own.
        if (r.value.empty())
            s->setSpecialValueText(r.hint);
        else
            s->setSuffix(r.unit.empty() ? QString() : QLatin1Char(' ') + r.unit);
        s->setValue(r.value.empty() ? s->minimum() : QString(r.value).toInt());
    };
}

void FormRow::check(const bridge::Row &row, bool alone) {
    auto *c = new QCheckBox(this);
    if (alone || m_form != bridge::Form::Rows) {
        m_control = c;
        c->setText(row.title);
        auto *l = new QHBoxLayout();
        l->addWidget(c);
        if (!row.help.empty())
            l->addWidget(ui::hint(row.help, this));
        if (m_form == bridge::Form::Rows || !row.help.empty())
            l->addStretch(1);
        m_layout->addLayout(l);
    } else {
        c->setMinimumSize(ui::icon() + 2, ui::icon() + 2);
        line(row, c);
    }
    connect(c, &QCheckBox::toggled, this, [this](bool on) { changed(on ? QStringLiteral("true") : QStringLiteral("false")); });
    m_set = [c](const bridge::Row &r) {
        const QSignalBlocker quiet(c);
        c->setChecked(r.on);
    };
}

void FormRow::colour(const bridge::Row &row) {
    auto *c = new QComboBox(this);
    c->setSizeAdjustPolicy(QComboBox::AdjustToMinimumContentsLengthWithIcon);
    line(row, c);
    // One of the choices, the present one if it is none of them, and one to mix.
    connect(c, &QComboBox::activated, this, [this, c](int n) {
        if (n < c->property("choices").toInt())
            return bridge::user_row_pick(m_id, n);
        const QColor now = c->property("now").value<QColor>();
        const QColor picked = n == c->count() - 1 ? QColorDialog::getColor(now.isValid() ? now : palette().color(QPalette::Highlight), this, c->accessibleName()) : now;
        if (picked.isValid())
            changed(picked.name());
    });
    m_set = [c](const bridge::Row &r) {
        const QSignalBlocker quiet(c);
        c->clear();
        const bridge::Colour *dot = r.colours.begin();
        for (const bridge::Text &t : r.choices) {
            const QColor of = look::colour(dot++);
            c->addItem(of.alpha() ? swatch(of) : QIcon::fromTheme(QStringLiteral("preferences-desktop-color")), t);
        }
        c->setProperty("choices", c->count());
        c->setProperty("now", look::colour(r.colour));
        int at = c->findText(r.choice);
        if (at < 0) {
            at = c->count();
            c->addItem(swatch(look::colour(r.colour)), r.value);
        }
        c->addItem(word::CUSTOM_COLOR);
        c->setCurrentIndex(at);
    };
}

void FormRow::icon(const bridge::Row &row) {
    auto *b = new QPushButton(this);
    line(row, b);
    connect(b, &QPushButton::clicked, this, [this, b] { press("choose", b); });
    m_set = [b](const bridge::Row &r) {
        b->setText(r.hint);
        b->setIcon(look::named(r.icon));
    };
}

namespace {

// Shows a shortcut. Every key that comes here is a new one.
class KeysEdit : public QLineEdit {
public:
    KeysEdit(QByteArray row, QWidget *parent) : QLineEdit(parent), m_row(std::move(row)) { setReadOnly(true); }

protected:
    bool event(QEvent *e) override {
        // Also what a button or a menu would take.
        if (e->type() == QEvent::ShortcutOverride) {
            e->accept();
            return true;
        }
        return QLineEdit::event(e);
    }
    void keyPressEvent(QKeyEvent *e) override {
        switch (e->key()) {
        case Qt::Key_Control:
        case Qt::Key_Shift:
        case Qt::Key_Alt:
        case Qt::Key_Meta:
        case Qt::Key_AltGr:
            return;
        default:
            bridge::user_row_button(m_row, QByteArrayLiteral("keys"), {});
            MainWindow::key(e, true);
        }
    }

private:
    const QByteArray m_row;
};

} // namespace

void FormRow::keys(const bridge::Row &row) {
    auto *e = new KeysEdit(m_id, this);
    e->setPlaceholderText(word::PRESS_SHORTCUT);
    line(row, e);
    QAction *none = e->addAction(look::button(QStringLiteral("close")), QLineEdit::TrailingPosition);
    none->setObjectName(QStringLiteral("no-keys"));
    none->setToolTip(word::NO_SHORTCUT);
    connect(none, &QAction::triggered, this, [this] { changed({}); });
    m_set = [e, none](const bridge::Row &r) {
        e->setText(r.value);
        none->setVisible(!r.value.empty());
    };
}

void FormRow::text(const bridge::Row &row, bool mono) {
    auto *t = new QLabel(this);
    t->setTextFormat(Qt::PlainText);
    t->setWordWrap(true);
    if (mono)
        t->setFont(QFontDatabase::systemFont(QFontDatabase::FixedFont));
    t->setTextInteractionFlags(Qt::TextSelectableByMouse);
    line(row, t);
    m_set = [t](const bridge::Row &r) { t->setText(r.value); };
}

void FormRow::code(const bridge::Row &) {
    auto *t = new QPlainTextEdit(this);
    t->setReadOnly(true);
    t->setFont(QFontDatabase::systemFont(QFontDatabase::FixedFont));
    t->setWordWrapMode(QTextOption::WrapAnywhere);
    m_control = t;
    m_layout->addWidget(t);
    m_set = [t](const bridge::Row &r) {
        if (t->toPlainText() != QString(r.value))
            t->setPlainText(r.value);
    };
}

void FormRow::note(const bridge::Row &) {
    QLabel *good = ui::note({}, this), *bad = ui::problem(this);
    m_layout->addWidget(good);
    m_layout->addWidget(bad);
    m_set = [good, bad](const bridge::Row &r) {
        good->setText(r.value);
        good->setVisible(!r.bad);
        ui::showProblem(bad, r.bad ? QString(r.value) : QString());
    };
}

void FormRow::buttons(const bridge::Row &row) {
    auto *l = new QHBoxLayout();
    l->setSpacing(ui::unit());
    m_layout->setContentsMargins(0, 0, 0, 0);
    m_layout->addLayout(l);
    if (!row.help.empty())
        l->addWidget(ui::hint(row.help, this));
    l->addStretch(1);
    m_set = [this, l](const bridge::Row &r) { showButtons(r.buttons, l); };
}

// The buttons at the right of what they are for, and of how that is now.
void FormRow::stated(const bridge::Row &row) {
    auto *l = new QHBoxLayout();
    l->setSpacing(ui::unit());
    auto *all = new QHBoxLayout();
    all->setSpacing(2 * ui::unit());
    m_layout->addLayout(all);
    auto *texts = new QVBoxLayout();
    texts->setSpacing(0);
    auto *head = new QHBoxLayout();
    head->setSpacing(2 * ui::unit());
    head->addWidget(new QLabel(row.title, this));
    head->addWidget(ui::hint(row.help, this));
    head->addStretch(1);
    texts->addLayout(head);
    QLabel *now = ui::note({}, this);
    texts->addWidget(now);
    all->addLayout(texts, 1);
    all->addLayout(l);
    m_set = [this, l, now](const bridge::Row &r) {
        now->setText(r.value);
        showButtons(r.buttons, l);
    };
}

void FormRow::showButtons(const bridge::List<bridge::Btn> &all, QBoxLayout *in) {
    qsizetype n = 0;
    bool same = m_buttons.size() == qsizetype(all.size);
    for (const bridge::Btn &b : all)
        same = same && m_buttons[n++]->property("id").toByteArray() == b.id.bytes();
    if (!same) {
        // Not at once: it may be the one that was pressed.
        for (Button *b : std::exchange(m_buttons, {})) {
            b->hide();
            b->deleteLater();
        }
        for (const bridge::Btn &b : all) {
            auto *w = new Button(this);
            w->setObjectName(b.id);
            Button::tells(w, [this](const QByteArray &id, bridge::At at) { bridge::user_row_button(m_id, id, at); });
            in->insertWidget(int(m_buttons.size()), w);
            m_buttons << w;
        }
    }
    n = 0;
    for (const bridge::Btn &b : all)
        Button::set(m_buttons[n++], b);
}

namespace {

// A tree without the focus draws its check boxes in the pale colours, unlike every other one of the form.
class Checks final : public QStyledItemDelegate {
public:
    using QStyledItemDelegate::QStyledItemDelegate;

protected:
    void initStyleOption(QStyleOptionViewItem *o, const QModelIndex &i) const override {
        QStyledItemDelegate::initStyleOption(o, i);
        o->palette.setCurrentColorGroup(QPalette::Active);
    }
};

} // namespace

void FormRow::list(const bridge::Row &row, bool first) {
    m_fills = true;
    const bool heads = row.choices.size;
    m_layout->setContentsMargins(0, 0, 0, 0);
    m_layout->setSpacing(heads ? ui::unit() : 2 * ui::unit());
    if (heads)
        m_title = ui::heading(row.title, parentWidget());
    else
        m_layout->addWidget(ui::heading(row.title, this, first));
    auto *t = new QTreeWidget(this);
    t->setItemDelegate(new Checks(t));
    t->setAccessibleName(row.title);
    t->setRootIsDecorated(false);
    t->setAllColumnsShowFocus(true);
    t->setMinimumHeight(6 * (ui::icon() + ui::unit()));
    t->setHeaderHidden(!heads);
    if (heads) {
        QStringList names;
        for (const bridge::Text &h : row.choices)
            names << h;
        t->setHeaderLabels(names);
        t->header()->setSectionResizeMode(QHeaderView::ResizeToContents);
    }
    t->header()->setStretchLastSection(false);
    // The long texts are in the second one.
    const int wide = heads ? 1 : 0;
    t->header()->setSectionResizeMode(wide, QHeaderView::Stretch);
    m_layout->addWidget(t, 1);
    auto *l = new QHBoxLayout();
    l->addStretch(1);
    m_layout->addLayout(l);
    const auto tells = [this, t](const QByteArray &what) {
        return [this, t, what](QTreeWidgetItem *i) {
            if (i)
                bridge::user_row_button(m_id + ':' + QByteArray::number(t->indexOfTopLevelItem(i)), what, {});
        };
    };
    connect(t, &QTreeWidget::currentItemChanged, this, tells("select"));
    connect(t, &QTreeWidget::itemChanged, this, tells("check"));
    connect(t, &QTreeWidget::itemActivated, this, tells("open"));
    m_set = [this, t, l, wide](const bridge::Row &r) {
        const QSignalBlocker quiet(t);
        while (t->topLevelItemCount() > int(r.lines.size))
            delete t->takeTopLevelItem(t->topLevelItemCount() - 1);
        int n = 0;
        for (const bridge::Line &line : r.lines) {
            QTreeWidgetItem *i = t->topLevelItem(n++);
            if (!i)
                i = new QTreeWidgetItem(t);
            int column = 0;
            for (const bridge::Text &x : line.cells)
                i->setText(column++, x);
            i->setToolTip(wide, line.tip);
            if (line.check != bridge::Check::None)
                i->setCheckState(0, line.check == bridge::Check::On ? Qt::Checked : Qt::Unchecked);
            if (line.selected && t->currentItem() != i)
                t->setCurrentItem(i);
        }
        showButtons(r.buttons, l);
    };
}

void FormRow::chips(const bridge::Row &row) {
    m_layout->setContentsMargins(0, 0, 0, 0);
    m_layout->setSpacing(ui::unit());
    auto *head = new QHBoxLayout();
    head->setSpacing(ui::unit());
    m_layout->addLayout(head);
    auto *c = new Chips(m_id, row.among.bytes(), !row.hint.empty(), this);
    c->setAccessibleName(row.title);
    if (!row.buttons.size) {
        auto *title = new QLabel(row.title, this);
        title->setMinimumWidth(ui::chars(6));
        head->addWidget(title);
        head->addWidget(c, 1);
    } else {
        head->addWidget(ui::heading(row.title, this));
        head->addWidget(ui::hint(row.help, this), 0, Qt::AlignBottom);
        head->addStretch(1);
        auto *l = new QHBoxLayout();
        head->addLayout(l);
        m_layout->addWidget(c);
        m_set = [this, c, l](const bridge::Row &r) {
            c->show(r.tools);
            showButtons(r.buttons, l);
        };
        return;
    }
    m_set = [c](const bridge::Row &r) { c->show(r.tools); };
}

void FormRow::item(const bridge::Row &) {
    m_layout->setContentsMargins(0, 0, 0, ui::unit() / 2);
    auto *f = new QFrame(this);
    f->setFrameShape(QFrame::StyledPanel);
    auto *l = new QHBoxLayout(f);
    l->setContentsMargins(ui::unit(), 1, 1, 1);
    m_layout->addWidget(f);
    m_set = [this, f, l](const bridge::Row &r) {
        clear(l);
        if (!r.icon.empty()) {
            auto *i = new QLabel(f);
            i->setPixmap(look::named(r.icon).pixmap(ui::icon()));
            l->addWidget(i);
        }
        auto *title = new QLabel(r.title, f);
        l->addWidget(title);
        QLabel *detail = ui::note(r.detail, f);
        l->addWidget(detail, 1);
        if (!r.value.empty())
            l->addWidget(ui::note(r.value, f));
        for (const bridge::Btn &b : r.buttons) {
            auto *w = new QToolButton(f);
            w->setAutoRaise(true);
            Button::set(w, b);
            Button::tells(w, [this](const QByteArray &id, bridge::At at) { bridge::user_row_button(m_id, id, at); });
            l->addWidget(w);
        }
        f->setCursor(r.among.empty() ? Qt::ArrowCursor : Qt::OpenHandCursor);
    };
}

void FormRow::cells(const bridge::Row &row) {
    // Beside the title, and all alike; or where the window puts them.
    QBoxLayout *l = nullptr;
    QWidget *in = parentWidget();
    if (m_form == bridge::Form::Rows) {
        in = this;
        l = new QHBoxLayout();
        l->setContentsMargins(0, 0, 0, 0);
        m_layout->setContentsMargins(0, 0, 0, 0);
        m_layout->addLayout(l);
    }
    auto *title = new QLabel(row.title, in);
    if (l) {
        title->setMinimumWidth(ui::chars(12));
        l->addWidget(title);
    } else {
        m_cells << title;
    }
    // The first row only names the columns.
    const bool names = m_id == "head";
    int n = 0;
    QList<QWidget *> all;
    for (const bridge::Cell &c : row.cells) {
        QWidget *w;
        if (names) {
            w = new QLabel(c.label, in);
            w->setEnabled(false);
        } else {
            auto *b = new QCheckBox(in);
            // Only the last one stands for itself.
            if (n == 3)
                b->setText(c.label);
            b->setAccessibleName(title->text() + QStringLiteral(": ") + c.label);
            connect(b, &QCheckBox::clicked, this, [this, n] { bridge::user_row_button(m_id, QByteArray::number(n), {}); });
            w = b;
        }
        w->setToolTip(c.tip);
        if (l)
            l->addWidget(w, 1, n == 3 ? Qt::AlignLeft : Qt::AlignHCenter);
        else
            m_cells << w;
        all << w;
        ++n;
    }
    m_set = [all](const bridge::Row &r) {
        int i = 0;
        for (const bridge::Cell &c : r.cells)
            if (auto *b = qobject_cast<QCheckBox *>(all.value(i++))) {
                b->setEnabled(r.enabled);
                b->setTristate(c.part);
                b->setCheckState(c.part ? Qt::PartiallyChecked : c.on ? Qt::Checked : Qt::Unchecked);
            }
    };
}

void FormRow::signs(const bridge::Row &row) {
    m_layout->setContentsMargins(0, 0, 0, 0);
    auto *l = new QHBoxLayout();
    l->setSpacing(ui::unit() / 3);
    m_layout->addLayout(l);
    QList<QToolButton *> all;
    for (const bridge::Btn &b : row.buttons) {
        auto *w = new QToolButton(this);
        w->setIconSize(QSize(ui::icon() * 5 / 4, ui::icon() * 5 / 4));
        w->setFixedSize(2 * ui::icon() + 4, 2 * ui::icon() + 4);
        w->setAutoRaise(true);
        w->setCheckable(true);
        w->setObjectName(b.id);
        Button::tells(w, [this](const QByteArray &id, bridge::At at) { bridge::user_row_button(m_id, id, at); });
        l->addWidget(w);
        all << w;
    }
    l->addStretch(1);
    m_set = [all](const bridge::Row &r) {
        int n = 0;
        for (const bridge::Btn &b : r.buttons)
            if (QToolButton *w = all.value(n++)) {
                Button::set(w, b);
                w->setIcon(look::named(b.icon));
                w->setChecked(b.on);
            }
    };
}

// ---- moved to another place ---------------------------------------------------------------

void FormRow::mousePressEvent(QMouseEvent *event) {
    if (m_among.isEmpty() || event->button() != Qt::LeftButton)
        return QWidget::mousePressEvent(event);
    m_from = event->pos();
}

FormRow *FormRow::under(const QPoint &pos, bool *behind) const {
    const QPoint p = mapTo(window(), pos);
    for (QWidget *w = window()->childAt(p); w; w = w->parentWidget())
        if (auto *r = dynamic_cast<FormRow *>(w)) {
            // Something without a name of its own is the end of a list.
            *behind = r->m_key.startsWith(QByteArray::number(int(bridge::RowKind::Heading)) + '\n') || r->mapFrom(window(), p).y() > r->height() / 2;
            return r->m_among == m_among ? r : nullptr;
        }
    return nullptr;
}

void FormRow::aim(FormRow *at, bool behind) {
    if (m_to) {
        m_to->m_mark = 0;
        m_to->update();
    }
    m_to = at;
    m_behind = behind;
    if (at) {
        at->m_mark = behind ? 1 : -1;
        at->update();
    }
}

void FormRow::mouseMoveEvent(QMouseEvent *event) {
    if (m_among.isEmpty() || !(event->buttons() & Qt::LeftButton))
        return;
    m_moves = m_moves || (event->pos() - m_from).manhattanLength() >= QApplication::startDragDistance();
    if (!m_moves)
        return;
    bool behind = false;
    FormRow *at = under(event->pos(), &behind);
    aim(at == this ? nullptr : at, behind);
    if (auto *scroll = [this] { QWidget *w = parentWidget(); while (w && !qobject_cast<QScrollArea *>(w)) w = w->parentWidget(); return qobject_cast<QScrollArea *>(w); }())
        scroll->ensureVisible(x() + event->pos().x(), y() + event->pos().y());
}

void FormRow::mouseReleaseEvent(QMouseEvent *) {
    FormRow *to = m_to;
    const bool behind = m_behind;
    aim(nullptr, false);
    if (std::exchange(m_moves, false) && to)
        bridge::user_row_moved(m_id, to->m_id, behind);
}

void FormRow::paintEvent(QPaintEvent *event) {
    QWidget::paintEvent(event);
    if (!m_mark)
        return;
    QPainter p(this);
    p.fillRect(0, m_mark < 0 ? 0 : height() - 2, width(), 2, palette().color(QPalette::Highlight));
}
