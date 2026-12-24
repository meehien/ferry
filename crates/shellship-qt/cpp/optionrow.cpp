#include "optionrow.h"

#include <QAction>
#include <QCheckBox>
#include <QColorDialog>
#include <QComboBox>
#include <QDialog>
#include <QDialogButtonBox>
#include <QDir>
#include <QCoreApplication>
#include <QEvent>
#include <QFileDialog>
#include <QFontDatabase>
#include <QHBoxLayout>
#include <QKeyEvent>
#include <QKeySequenceEdit>
#include <QLabel>
#include <QLineEdit>
#include <QMenu>
#include <QPainter>
#include <QPixmap>
#include <QPushButton>
#include <QSignalBlocker>
#include <QSpinBox>
#include <QToolButton>
#include <QVBoxLayout>

#include "bridge.h"
#include "layout.h"
#include "look.h"
#include "messagebox.h"

#include <functional>

namespace {

constexpr QChar RowEnd(0x1e);
constexpr QChar FieldEnd(0x1f);
constexpr QChar PartEnd(0x1d);
constexpr QChar PairEnd(0x1c);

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

// The wheel scrolls the page; it changes a value only in a control that was clicked.
class WheelGuard : public QObject {
public:
    using QObject::QObject;
    bool eventFilter(QObject *o, QEvent *e) override {
        auto *w = qobject_cast<QWidget *>(o);
        if (e->type() == QEvent::Wheel && w && !w->hasFocus()) {
            e->ignore();
            return true;
        }
        return QObject::eventFilter(o, e);
    }
};

// Escape and Backspace alone are no shortcuts: `done` gets whether to clear it.
class KeysGuard : public QObject {
public:
    KeysGuard(QObject *parent, std::function<void(bool)> done) : QObject(parent), m_done(std::move(done)) {}
    bool eventFilter(QObject *o, QEvent *e) override {
        if (e->type() == QEvent::KeyPress) {
            const auto *k = static_cast<QKeyEvent *>(e);
            if (k->modifiers() == Qt::NoModifier && (k->key() == Qt::Key_Escape || k->key() == Qt::Key_Backspace)) {
                m_done(k->key() == Qt::Key_Backspace);
                return true;
            }
        } else if (e->type() == QEvent::FocusOut) {
            m_done(false);
        }
        return QObject::eventFilter(o, e);
    }

private:
    std::function<void(bool)> m_done;
};

} // namespace

OptionRow::OptionRow(const QStringList &row, Source source, QWidget *parent) : QWidget(parent), m_row(row), m_source(source) {
    setObjectName(row.value(Id));
    auto *l = new QHBoxLayout(this);
    l->setContentsMargins(0, ui::unit() / 2, 0, ui::unit() / 2);
    l->setSpacing(2 * ui::unit());
    auto *texts = new QVBoxLayout();
    texts->setSpacing(0);
    l->addLayout(texts, 1);
    QLabel *title = ui::intro(row.value(Title), this);
    auto *head = new QHBoxLayout();
    head->setSpacing(ui::unit());
    // In one line where there is room; the sign follows the text.
    title->setMaximumWidth(title->fontMetrics().horizontalAdvance(title->text()) + ui::unit());
    head->addWidget(title, 100);
    if (!row.value(Help).isEmpty())
        head->addWidget(ui::hint(row.value(Help), this));
    head->addStretch(1);
    texts->addLayout(head);
    m_problem = ui::problem(this);
    texts->addWidget(m_problem);
    build();
    m_control->setAccessibleName(row.value(Title));
    m_control->setAccessibleDescription(row.value(Help));
    title->setBuddy(m_control);
    m_reset = new QToolButton(this);
    m_reset->setIcon(QIcon::fromTheme(QStringLiteral("edit-undo")));
    m_reset->setAutoRaise(true);
    m_reset->setMinimumSize(ui::icon() + 2, ui::icon() + 2);
    m_reset->setToolTip(tr("Reset to the default"));
    m_reset->setAccessibleName(tr("Reset %1").arg(row.value(Title)));
    // It keeps its place, so that nothing moves when it appears.
    QSizePolicy keep = m_reset->sizePolicy();
    keep.setRetainSizeWhenHidden(true);
    m_reset->setSizePolicy(keep);
    connect(m_reset, &QToolButton::clicked, this, [this] {
        // What was typed goes too, although the cursor may still be there.
        if (isText())
            static_cast<QLineEdit *>(m_control)->setModified(false);
        if (m_source != Settings)
            return set(QString());
        if (!mayTakeKeys(nullptr))
            return;
        report(take(shellship_option_reset(m_row.value(Id).toUtf8().constData())));
        reload();
    });
    const QString id = row.value(Id);
    const bool wide = row.value(Kind) == QLatin1String("example") || id.endsWith(QLatin1String("command")) || id == QLatin1String("editor") || id == QLatin1String("leave-out");
    if (wide) {
        head->addWidget(m_reset);
        // Command lines need the whole width.
        texts->addSpacing(ui::unit() / 2);
        texts->addWidget(m_control);
    } else if (row.value(Kind) == QLatin1String("switch")) {
        l->addWidget(m_reset, 0, Qt::AlignVCenter);
        l->addWidget(m_control, 0, Qt::AlignVCenter);
    } else {
        l->addWidget(m_reset, 0, Qt::AlignVCenter);
        // All fields have the same place and width: half of the row, up to what a path needs.
        QSizePolicy p = m_control->sizePolicy();
        p.setHorizontalPolicy(QSizePolicy::Expanding);
        m_control->setSizePolicy(p);
        m_control->setMaximumWidth(ui::chars(44));
        if (auto *c = qobject_cast<QComboBox *>(m_control))
            c->setSizeAdjustPolicy(QComboBox::AdjustToMinimumContentsLengthWithIcon);
        l->addWidget(m_control, 1);
    }
    display(row);
}

void OptionRow::build() {
    const QString kind = m_row.value(Kind);
    const QStringList detail = m_row.value(Detail).split(PartEnd);
    if (kind == QLatin1String("icon")) {
        auto *b = new QPushButton(this);
        connect(b, &QPushButton::clicked, this, &OptionRow::chooseIcon);
        m_control = b;
    } else if (kind == QLatin1String("switch")) {
        auto *c = new QCheckBox(this);
        c->setMinimumSize(ui::icon() + 2, ui::icon() + 2);
        connect(c, &QCheckBox::toggled, this, [this](bool on) { set(on ? QStringLiteral("true") : QStringLiteral("false")); });
        m_control = c;
    } else if (kind == QLatin1String("number")) {
        auto *s = new QSpinBox(this);
        s->setRange(detail.value(0).toInt(), detail.value(1).toInt());
        s->setSingleStep(detail.value(2).toInt());
        if (!detail.value(3).isEmpty())
            s->setSuffix(QLatin1Char(' ') + detail.value(3));
        if (!detail.value(4).isEmpty())
            s->setSpecialValueText(detail.value(4));
        // Typing 2500 is one change, not four.
        s->setKeyboardTracking(false);
        connect(s, &QSpinBox::valueChanged, this, [this](int v) { set(QString::number(v)); });
        m_control = s;
    } else if (kind == QLatin1String("example")) {
        auto *t = new QLabel(this);
        t->setTextFormat(Qt::PlainText);
        t->setWordWrap(true);
        t->setFont(QFontDatabase::systemFont(QFontDatabase::FixedFont));
        t->setTextInteractionFlags(Qt::TextSelectableByMouse);
        m_control = t;
        return;
    } else if (kind == QLatin1String("keys")) {
        buildKeys();
    } else if (isText()) {
        auto *e = new QLineEdit(this);
        e->setPlaceholderText(detail.value(0));
        m_control = e;
        if (kind == QLatin1String("file")) {
            const bool folder = detail.value(1) == QLatin1String("folder");
            QAction *a = e->addAction(QIcon::fromTheme(QStringLiteral("document-open-folder"), QIcon::fromTheme(QStringLiteral("folder-open"))), QLineEdit::TrailingPosition);
            const bool keys = detail.value(2) == QLatin1String("keys");
            a->setToolTip(folder ? tr("Choose Folder…") : keys ? tr("Choose…") : tr("Choose File…"));
            connect(a, &QAction::triggered, this, [this, folder, keys] { keys ? chooseKey() : choose(folder); });
        }
        if (m_source != Settings)
            connect(e, &QLineEdit::textEdited, this, &OptionRow::set);
        else
            connect(e, &QLineEdit::editingFinished, this, [this, e] {
            const QString now = m_row.value(Value) == m_row.value(Detail).split(PartEnd).value(1) ? QString() : m_row.value(Value);
            if (e->text().trimmed() != now)
                set(e->text());
        });
    } else {
        auto *c = new QComboBox(this);
        if (kind == QLatin1String("colour"))
            connect(c, &QComboBox::activated, this, [this, c] {
                QString v = c->currentData().toString();
                if (v == QLatin1String("custom")) {
                    const QString now = m_row.value(Value);
                    const QColor picked = QColorDialog::getColor(now.isEmpty() ? palette().color(QPalette::Highlight) : QColor(now), this, m_row.value(Title));
                    if (!picked.isValid()) {
                        fillColours();
                        return;
                    }
                    v = picked.name();
                }
                set(v);
            });
        else
            connect(c, &QComboBox::currentIndexChanged, this, [this, c] { set(c->currentData().toString()); });
        m_control = c;
    }
    m_control->setFocusPolicy(Qt::StrongFocus);
    m_control->installEventFilter(new WheelGuard(m_control));
}

void OptionRow::buildKeys() {
    auto *k = new QKeySequenceEdit(this);
    k->setMaximumSequenceLength(1);
    // Ctrl alone, or Escape: it shows again what it was.
    connect(k, &QKeySequenceEdit::editingFinished, this, [this, k] {
        const QString keys = k->keySequence().toString(QKeySequence::PortableText);
        if (keys.isEmpty())
            display(m_row);
        else if (keys != m_row.value(Value))
            set(keys);
    });
    k->installEventFilter(new KeysGuard(k, [this](bool clear) { clear ? set(QString()) : display(m_row); }));
    if (auto *e = k->findChild<QLineEdit *>()) {
        e->setPlaceholderText(tr("None"));
        QAction *a = e->addAction(QIcon::fromTheme(QStringLiteral("edit-clear")), QLineEdit::TrailingPosition);
        a->setObjectName(QStringLiteral("no-keys"));
        a->setToolTip(tr("No shortcut"));
        connect(a, &QAction::triggered, this, [this] { set(QString()); });
    }
    m_control = k;
}

// Something else has the keys (null: the default ones): ask first.
bool OptionRow::mayTakeKeys(const char *keys) {
    const QString question = take(shellship_option_takes(m_row.value(Id).toUtf8().constData(), keys));
    if (question.isEmpty())
        return true;
    MessageBox ask(QMessageBox::Question, tr("Keyboard Shortcut"), question.section(FieldEnd, 0, 0), QMessageBox::Cancel, this);
    ask.setInformativeText(question.section(FieldEnd, 1));
    QPushButton *yes = ask.addButton(tr("Use Here"), QMessageBox::AcceptRole);
    ask.setDefaultButton(yes);
    ask.exec();
    return ask.clickedButton() == yes;
}

bool OptionRow::isText() const {
    const QString kind = m_row.value(Kind);
    return kind == QLatin1String("text") || kind == QLatin1String("file");
}

void OptionRow::choose(bool folder) {
    auto *e = static_cast<QLineEdit *>(m_control);
    QString now = e->text().trimmed();
    if (now == QLatin1String("~") || now.startsWith(QLatin1String("~/")))
        now.replace(0, 1, QDir::homePath());
    const QString title = m_row.value(Title);
    QString picked;
    if (folder) {
        picked = QFileDialog::getExistingDirectory(this, title, now.isEmpty() ? QDir::homePath() : now);
    } else {
        // Keys are in a hidden folder.
        QFileDialog d(this, title, now.isEmpty() ? QDir::home().filePath(QStringLiteral(".ssh")) : now);
        d.setFileMode(QFileDialog::ExistingFile);
        d.setFilter(d.filter() | QDir::Hidden);
        if (d.exec() == QDialog::Accepted)
            picked = d.selectedFiles().value(0);
    }
    if (picked.isEmpty())
        return;
    const QString home = QDir::homePath() + QLatin1Char('/');
    if (picked.startsWith(home))
        picked = QStringLiteral("~/") + picked.mid(home.size());
    e->setText(picked);
    set(picked);
}

// ShellShip's own keys and those in ~/.ssh, or any file.
void OptionRow::chooseKey() {
    auto *e = static_cast<QLineEdit *>(m_control);
    QMenu menu(this);
    for (const QString &line : take(shellship_key_choices()).split(QChar(0x1e), Qt::SkipEmptyParts)) {
        const QString path = line.section(QChar(0x1f), 0, 0);
        QAction *a = menu.addAction(line.section(QChar(0x1f), 1).replace(QLatin1Char('&'), QStringLiteral("&&")), this, [this, e, path] {
            e->setText(path);
            set(path);
        });
        a->setCheckable(true);
        a->setChecked(path == e->text().trimmed());
    }
    menu.addSeparator();
    menu.addAction(tr("From a File…"), this, [this] { choose(false); });
    menu.exec(e->mapToGlobal(QPoint(e->width() - menu.sizeHint().width(), e->height())));
}

// All icons below the names of their groups, or those that fit the search.
void OptionRow::chooseIcon() {
    QDialog d(this);
    d.setWindowTitle(m_row.value(Title));
    auto *layout = new QVBoxLayout(&d);
    auto *search = new QLineEdit(&d);
    search->setPlaceholderText(tr("Search icons"));
    search->setClearButtonEnabled(true);
    layout->addWidget(search);
    auto *content = new QWidget(&d);
    auto *all = new QVBoxLayout(content);
    layout->addWidget(ui::scrolled(content, &d), 1);
    QString picked;
    const QString now = m_row.value(Value);
    const auto fill = [&] {
        while (QLayoutItem *i = all->takeAt(0)) {
            delete i->widget();
            delete i;
        }
        const QStringList groups = take(shellship_signs(search->text().toUtf8().constData())).split(RowEnd, Qt::SkipEmptyParts);
        for (const QString &row : groups) {
            QStringList icons = row.split(FieldEnd);
            all->addWidget(ui::heading(icons.takeFirst(), content, all->isEmpty()));
            auto *line = new QWidget(content);
            auto *l = new QHBoxLayout(line);
            l->setContentsMargins(0, 0, 0, 0);
            l->setSpacing(ui::unit() / 3);
            for (const QString &icon : std::as_const(icons)) {
                const QString id = icon.section(PairEnd, 0, 0);
                auto *b = new QToolButton(line);
                b->setIcon(look::named(QStringLiteral("sign:%1:").arg(id)));
                b->setIconSize(QSize(ui::icon() * 5 / 4, ui::icon() * 5 / 4));
                b->setFixedSize(2 * ui::icon() + 4, 2 * ui::icon() + 4);
                b->setToolTip(icon.section(PairEnd, 1));
                b->setAccessibleName(b->toolTip());
                b->setAutoRaise(true);
                b->setCheckable(true);
                b->setChecked(id == now);
                connect(b, &QToolButton::clicked, &d, [&d, &picked, id] {
                    picked = id;
                    d.accept();
                });
                l->addWidget(b);
            }
            l->addStretch(1);
            all->addWidget(line);
        }
        if (groups.isEmpty())
            all->addWidget(ui::empty(tr("Nothing found"), content));
        all->addStretch(1);
    };
    fill();
    connect(search, &QLineEdit::textChanged, &d, fill);
    auto *buttons = new QDialogButtonBox(QDialogButtonBox::Cancel, &d);
    QPushButton *usual = buttons->addButton(tr("Use Default Icon"), QDialogButtonBox::ResetRole);
    usual->setEnabled(!now.isEmpty());
    connect(usual, &QPushButton::clicked, &d, &QDialog::accept);
    connect(buttons, &QDialogButtonBox::rejected, &d, &QDialog::reject);
    layout->addWidget(buttons);
    ui::size(&d, "icons");
    if (d.exec() == QDialog::Accepted)
        set(picked);
}

void OptionRow::fillColours() {
    auto *c = static_cast<QComboBox *>(m_control);
    const QSignalBlocker block(c);
    c->clear();
    const QString current = m_row.value(Value);
    const QByteArray id = m_row.value(Id).toUtf8();
    // Those of a theme always have a colour.
    if (!id.startsWith("colour:"))
        c->addItem(QIcon::fromTheme(QStringLiteral("preferences-desktop-color")), tr("The desktop’s"), QString());
    for (const QString &line : take(shellship_colour_choices(id.constData())).split(QLatin1Char('\n'), Qt::SkipEmptyParts)) {
        const QString hex = line.section(QLatin1Char('\t'), 1);
        c->addItem(swatch(QColor(hex)), QCoreApplication::translate("Accent", line.section(QLatin1Char('\t'), 0, 0).toUtf8().constData()), hex);
    }
    if (c->findData(current, Qt::UserRole, Qt::MatchFixedString) < 0)
        c->addItem(swatch(QColor(current)), tr("Custom (%1)").arg(current), current);
    c->addItem(tr("Custom…"), QStringLiteral("custom"));
    c->setCurrentIndex(qMax(0, c->findData(current, Qt::UserRole, Qt::MatchFixedString)));
}

void OptionRow::display(const QStringList &row) {
    m_row = row;
    const QString kind = row.value(Kind);
    const QString value = row.value(Value);
    const QStringList detail = row.value(Detail).split(PartEnd);
    report(QString());
    m_reset->setVisible(row.value(Changed) == QLatin1String("1"));
    m_control->setEnabled(row.value(Enabled) == QLatin1String("1"));
    const QSignalBlocker block(m_control);
    if (kind == QLatin1String("switch")) {
        static_cast<QCheckBox *>(m_control)->setChecked(value == QLatin1String("true"));
    } else if (kind == QLatin1String("number")) {
        static_cast<QSpinBox *>(m_control)->setValue(value.toInt());
    } else if (kind == QLatin1String("example")) {
        static_cast<QLabel *>(m_control)->setText(value);
    } else if (isText()) {
        auto *e = static_cast<QLineEdit *>(m_control);
        // Not under the user's cursor.
        if (!e->isModified() || !e->hasFocus())
            e->setText(kind == QLatin1String("text") && value == detail.value(1) ? QString() : value);
    } else if (kind == QLatin1String("icon")) {
        auto *b = static_cast<QPushButton *>(m_control);
        const QString own = take(shellship_sign_label(value.toUtf8().constData()));
        b->setText(own.isEmpty() ? tr("Default") : own);
        b->setIcon(look::named(QStringLiteral("sign:%1:").arg(own.isEmpty() ? detail.value(0) : value)));
    } else if (kind == QLatin1String("keys")) {
        auto *k = static_cast<QKeySequenceEdit *>(m_control);
        k->setKeySequence(QKeySequence(value, QKeySequence::PortableText));
        if (auto *a = k->findChild<QAction *>(QStringLiteral("no-keys")))
            a->setVisible(!value.isEmpty());
    } else if (kind == QLatin1String("colour")) {
        fillColours();
    } else {
        // The choices too: a server's "Default (…)" names the present value.
        auto *c = static_cast<QComboBox *>(m_control);
        c->clear();
        for (const QString &choice : detail)
            c->addItem(choice.section(PairEnd, 1), choice.section(PairEnd, 0, 0));
        c->setCurrentIndex(qMax(0, c->findData(value)));
    }
}

void OptionRow::reload() {
    const QByteArray id = m_row.value(Id).toUtf8();
    static const auto read = {shellship_option, shellship_site_row, shellship_command_row, shellship_view_row, shellship_copying_row, shellship_tool_row};
    const QString rows = take(read.begin()[m_source](id.constData()));
    for (const QString &line : rows.split(RowEnd, Qt::SkipEmptyParts)) {
        const QStringList r = line.split(FieldEnd);
        if (r.value(Id) == m_row.value(Id) && r != m_row)
            display(r);
    }
}

void OptionRow::set(const QString &value) {
    const QByteArray id = m_row.value(Id).toUtf8();
    const QByteArray v = value.toUtf8();
    if (m_source != Settings) {
        static const auto write = {shellship_site_set, shellship_command_set, shellship_view_row_set, shellship_copying_set, shellship_tool_set};
        write.begin()[m_source - 1](id.constData(), v.constData());
        reload();
        emit edited();
        return;
    }
    if (!mayTakeKeys(v.constData())) {
        display(m_row);
        return;
    }
    const QString error = take(shellship_option_set(id.constData(), v.constData()));
    if (error.isEmpty()) {
        reload();
    } else {
        // The control goes back to the value that is still in use.
        display(m_row);
        report(error);
    }
}

// Why a change did not work.
void OptionRow::report(const QString &error) { ui::showProblem(m_problem, error); }
