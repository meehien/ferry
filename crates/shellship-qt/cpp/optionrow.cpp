#include "optionrow.h"

#include <QAction>
#include <QCheckBox>
#include <QColorDialog>
#include <QComboBox>
#include <QDir>
#include <QCoreApplication>
#include <QEvent>
#include <QFileDialog>
#include <QFontDatabase>
#include <QHBoxLayout>
#include <QLabel>
#include <QLineEdit>
#include <QPainter>
#include <QPixmap>
#include <QSignalBlocker>
#include <QSpinBox>
#include <QToolButton>
#include <QVBoxLayout>

#include "bridge.h"

namespace {

constexpr QChar RowEnd(0x1e);
constexpr QChar FieldEnd(0x1f);
constexpr QChar PartEnd(0x1d);
constexpr QChar PairEnd(0x1c);

QIcon swatch(const QColor &c) {
    QPixmap pm(16, 16);
    pm.fill(Qt::transparent);
    QPainter p(&pm);
    p.setRenderHint(QPainter::Antialiasing);
    p.setPen(Qt::NoPen);
    p.setBrush(c);
    p.drawEllipse(1, 1, 14, 14);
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

} // namespace

OptionRow::OptionRow(const QStringList &row, Source source, QWidget *parent) : QWidget(parent), m_row(row), m_source(source) {
    setObjectName(row.value(Id));
    auto *l = new QHBoxLayout(this);
    l->setContentsMargins(0, 4, 0, 4);
    l->setSpacing(12);
    auto *texts = new QVBoxLayout();
    texts->setSpacing(1);
    l->addLayout(texts, 1);
    auto *title = new QLabel(row.value(Title), this);
    title->setWordWrap(true);
    texts->addWidget(title);
    m_help = new QLabel(this);
    m_help->setTextFormat(Qt::PlainText);
    m_help->setWordWrap(true);
    m_help->setForegroundRole(QPalette::PlaceholderText);
    texts->addWidget(m_help);
    build();
    m_control->setAccessibleName(row.value(Title));
    m_control->setAccessibleDescription(row.value(Help));
    title->setBuddy(m_control);
    // The fields of a form have one width.
    if (source == Connection)
        m_control->setFixedWidth(fontMetrics().averageCharWidth() * 40);
    // Command lines need the whole width.
    if (row.value(Kind) == QLatin1String("example") || row.value(Id).endsWith(QLatin1String("command")) || row.value(Id) == QLatin1String("editor") || row.value(Id) == QLatin1String("leave-out")) {
        texts->addSpacing(3);
        texts->addWidget(m_control);
    } else {
        l->addWidget(m_control, source != Connection && isText() ? 1 : 0, Qt::AlignVCenter);
    }
    m_reset = new QToolButton(this);
    m_reset->setIcon(QIcon::fromTheme(QStringLiteral("edit-undo")));
    m_reset->setAutoRaise(true);
    m_reset->setMinimumSize(24, 24);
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
        report(take(shellship_option_reset(m_row.value(Id).toUtf8().constData())));
        reload();
    });
    l->addWidget(m_reset, 0, Qt::AlignVCenter);
    display(row);
}

void OptionRow::build() {
    const QString kind = m_row.value(Kind);
    const QStringList detail = m_row.value(Detail).split(PartEnd);
    if (kind == QLatin1String("switch")) {
        auto *c = new QCheckBox(this);
        c->setMinimumSize(24, 24);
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
    } else if (isText()) {
        auto *e = new QLineEdit(this);
        e->setPlaceholderText(detail.value(0));
        m_control = e;
        if (kind == QLatin1String("file")) {
            const bool folder = detail.value(1) == QLatin1String("folder");
            QAction *a = e->addAction(QIcon::fromTheme(QStringLiteral("document-open-folder"), QIcon::fromTheme(QStringLiteral("folder-open"))), QLineEdit::TrailingPosition);
            a->setToolTip(folder ? tr("Choose Folder…") : tr("Choose File…"));
            connect(a, &QAction::triggered, this, [this, folder] { choose(folder); });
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

void OptionRow::fillColours() {
    auto *c = static_cast<QComboBox *>(m_control);
    const QSignalBlocker block(c);
    c->clear();
    const QString current = m_row.value(Value);
    c->addItem(QIcon::fromTheme(QStringLiteral("preferences-desktop-color")), tr("The desktop's accent colour"), QString());
    for (const QString &line : take(shellship_accents()).split(QLatin1Char('\n'), Qt::SkipEmptyParts)) {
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
    const QString error = take(shellship_option_set(id.constData(), v.constData()));
    if (error.isEmpty()) {
        reload();
    } else {
        // The control goes back to the value that is still in use.
        display(m_row);
        report(error);
    }
}

// The help, or in its place why a change did not work.
void OptionRow::report(const QString &error) {
    m_help->setText(error.isEmpty() ? m_row.value(Help) : error);
    m_help->setVisible(!m_help->text().isEmpty());
    m_help->setForegroundRole(error.isEmpty() ? QPalette::PlaceholderText : QPalette::WindowText);
}
