#include "optionrow.h"

#include <QCheckBox>
#include <QColorDialog>
#include <QComboBox>
#include <QCoreApplication>
#include <QEvent>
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

OptionRow::OptionRow(const QStringList &row, const QString &server, QWidget *parent) : QWidget(parent), m_row(row), m_server(server) {
    setObjectName(row.value(Id));
    auto *l = new QHBoxLayout(this);
    l->setContentsMargins(0, 4, 0, 4);
    l->setSpacing(12);
    auto *texts = new QVBoxLayout();
    texts->setSpacing(1);
    l->addLayout(texts, 1);
    auto *title = new QLabel(row.value(Title), this);
    texts->addWidget(title);
    m_help = new QLabel(this);
    m_help->setWordWrap(true);
    m_help->setForegroundRole(QPalette::PlaceholderText);
    texts->addWidget(m_help);
    build();
    m_control->setAccessibleName(row.value(Title));
    m_control->setAccessibleDescription(row.value(Help));
    title->setBuddy(m_control);
    l->addWidget(m_control, row.value(Kind) == QLatin1String("text") ? 1 : 0, Qt::AlignVCenter);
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
        if (m_server.isEmpty())
            report(take(shellship_option_reset(m_row.value(Id).toUtf8().constData())));
        else
            set(QString());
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
    } else if (kind == QLatin1String("text")) {
        auto *e = new QLineEdit(this);
        e->setPlaceholderText(detail.value(0));
        connect(e, &QLineEdit::editingFinished, this, [this, e] {
            const QString now = m_row.value(Value) == m_row.value(Detail).split(PartEnd).value(1) ? QString() : m_row.value(Value);
            if (e->text().trimmed() != now)
                set(e->text());
        });
        m_control = e;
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
    } else if (kind == QLatin1String("text")) {
        auto *e = static_cast<QLineEdit *>(m_control);
        // Not under the user's cursor.
        if (!e->isModified() || !e->hasFocus())
            e->setText(value == detail.value(1) ? QString() : value);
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
    const QString rows = take(m_server.isEmpty() ? shellship_option(id.constData()) : shellship_server_options(m_server.toUtf8().constData()));
    for (const QString &line : rows.split(RowEnd, Qt::SkipEmptyParts)) {
        const QStringList r = line.split(FieldEnd);
        if (r.value(Id) == m_row.value(Id) && r != m_row)
            display(r);
    }
}

void OptionRow::set(const QString &value) {
    const QByteArray id = m_row.value(Id).toUtf8();
    const QByteArray v = value.toUtf8();
    bool again = false;
    const QString error = take(m_server.isEmpty() ? shellship_option_set(id.constData(), v.constData())
                                                  : shellship_server_option_set(m_server.toUtf8().constData(), id.constData(), v.constData(), &again));
    if (again)
        emit serverChanged(m_server);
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
