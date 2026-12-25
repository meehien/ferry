#include "layout.h"

#include <QApplication>
#include <QDialog>
#include <QEvent>
#include <QFontMetrics>
#include <QFormLayout>
#include <QHBoxLayout>
#include <QIcon>
#include <QLabel>
#include <QLayout>
#include <QPushButton>
#include <QScreen>
#include <QScrollBar>
#include <QStyle>

#include "bridge.h"

namespace {

QFontMetrics metrics() { return QFontMetrics(QApplication::font()); }

QSize room(const QWidget *w) { return w->screen()->availableGeometry().size(); }

// Keeps a window as high as its content.
class Fitter : public QObject {
public:
    explicit Fitter(QWidget *window) : QObject(window), m_window(window) {
        window->installEventFilter(this);
        fit();
    }

protected:
    bool eventFilter(QObject *watched, QEvent *event) override {
        const bool relevant = event->type() == QEvent::LayoutRequest || event->type() == QEvent::Resize || event->type() == QEvent::Show;
        if (watched == m_window && relevant && !m_busy) {
            m_busy = true;
            fit();
            m_busy = false;
        }
        return QObject::eventFilter(watched, event);
    }

private:
    void fit() {
        QLayout *l = m_window->layout();
        l->activate();
        const int wide = m_window->width();
        const int needed = l->hasHeightForWidth() ? l->totalHeightForWidth(wide) : l->totalSizeHint().height();
        const int high = qMin(needed, shellship_window_highest(room(m_window).height()));
        if (high == m_high)
            return;
        // A window that the user made higher stays so.
        const bool follows = m_window->height() <= m_high || m_high == 0 || m_window->height() < high;
        m_high = high;
        m_window->setMinimumHeight(high);
        if (follows)
            m_window->resize(wide, high);
    }

    QWidget *m_window;
    int m_high = 0;
    bool m_busy = false;
};

QLabel *label(const QString &text, QWidget *parent) {
    auto *l = new QLabel(text, parent);
    // Names of files and servers are not programs for the label.
    l->setTextFormat(Qt::PlainText);
    l->setWordWrap(true);
    return l;
}

} // namespace

namespace ui {

int unit() { return shellship_layout_unit(metrics().lineSpacing()); }

int chars(int count) { return metrics().horizontalAdvance(QLatin1Char('0')) * count; }

int icon() { return metrics().lineSpacing() * 5 / 4; }

int line() { return metrics().lineSpacing(); }

QRect atEnd(const QRect &line, int size, int before) {
    const int gap = (line.height() - size) / 2;
    // The highlights of two are as far from each other as their lines would be.
    return QRect(line.right() + 1 - gap - size - before * (size + qMax(gap, 4)), line.top() + gap, size, size);
}

void size(QDialog *window, const char *name) {
    const QFontMetrics m = metrics();
    const QSize all = room(window);
    int w = 0, h = 0;
    shellship_window_size(name, m.horizontalAdvance(QLatin1Char('0')), m.lineSpacing(), all.width(), all.height(), &w, &h);
    w = qMax(w, qMin(window->minimumSizeHint().width(), all.width()));
    if (h == 0) {
        window->resize(w, 1);
        new Fitter(window);
    } else {
        window->resize(w, h);
    }
}

QLabel *heading(const QString &text, QWidget *parent, bool first) {
    QLabel *l = label(text, parent);
    QFont f = l->font();
    f.setBold(true);
    l->setFont(f);
    l->setContentsMargins(0, first ? 0 : 2 * unit(), 0, unit() / 3);
    return l;
}

QLabel *title(const QString &text, QWidget *parent) {
    QLabel *l = heading(text, parent, true);
    QFont f = l->font();
    f.setPointSizeF(f.pointSizeF() * 1.2);
    l->setFont(f);
    return l;
}

QLabel *note(const QString &text, QWidget *parent) {
    QLabel *l = label(text, parent);
    l->setForegroundRole(QPalette::PlaceholderText);
    return l;
}

QLabel *hint(const QString &text, QWidget *parent) {
    auto *l = new QLabel(parent);
    const QIcon sign = QIcon::fromTheme(QStringLiteral("help-hint"), QIcon::fromTheme(QStringLiteral("help-about")));
    // Paler than the buttons.
    l->setPixmap(sign.pixmap(parent->fontMetrics().ascent(), QIcon::Disabled));
    l->setToolTip(QStringLiteral("<p>%1</p>").arg(text.toHtmlEscaped()));
    l->setAccessibleName(text);
    return l;
}

QLabel *intro(const QString &text, QWidget *parent) { return label(text, parent); }

QLabel *problem(QWidget *parent) {
    QLabel *l = label(QString(), parent);
    QPalette p = l->palette();
    p.setColor(QPalette::WindowText, QColor(0xda, 0x44, 0x53));
    l->setPalette(p);
    l->hide();
    return l;
}

void showProblem(QLabel *label, const QString &text) {
    label->setText(text);
    label->setVisible(!text.isEmpty());
}

QLabel *empty(const QString &text, QWidget *parent) {
    QLabel *l = note(text, parent);
    l->setAlignment(Qt::AlignCenter);
    l->setMargin(4 * unit());
    return l;
}

QPushButton *button(const char *icon, const QString &text, QWidget *parent) {
    auto *b = new QPushButton(QIcon::fromTheme(QString::fromLatin1(icon)), text, parent);
    b->setAutoDefault(false);
    return b;
}

ScrollArea::ScrollArea(QWidget *parent) : QScrollArea(parent) {
    setFrameShape(QFrame::NoFrame);
    setWidgetResizable(true);
    setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    QSizePolicy p(QSizePolicy::Expanding, QSizePolicy::Expanding);
    p.setHeightForWidth(true);
    setSizePolicy(p);
}

void ScrollArea::setContent(QWidget *content) {
    setWidget(content);
    viewport()->setAutoFillBackground(false);
    content->setAutoFillBackground(false);
    // The edges are those of the window.
    if (content->layout())
        content->layout()->setContentsMargins(0, 0, 0, 0);
    content->installEventFilter(this);
    updateGeometry();
}

bool ScrollArea::eventFilter(QObject *watched, QEvent *event) {
    if (watched == widget() && event->type() == QEvent::LayoutRequest)
        updateGeometry();
    return QScrollArea::eventFilter(watched, event);
}

int ScrollArea::heightForWidth(int width) const {
    const QWidget *w = widget();
    if (!w || !w->layout())
        return QScrollArea::sizeHint().height();
    return w->layout()->hasHeightForWidth() ? w->layout()->totalHeightForWidth(width) : w->layout()->totalSizeHint().height();
}

QSize ScrollArea::sizeHint() const {
    const int wide = widget() ? widget()->sizeHint().width() : QScrollArea::sizeHint().width();
    return QSize(wide, heightForWidth(qMax(wide, width())));
}

QSize ScrollArea::minimumSizeHint() const {
    const int wide = widget() ? widget()->minimumSizeHint().width() : 0;
    return QSize(wide + verticalScrollBar()->sizeHint().width(), 4 * metrics().lineSpacing());
}

ScrollArea *scrolled(QWidget *content, QWidget *parent) {
    auto *a = new ScrollArea(parent);
    a->setContent(content);
    return a;
}

QFormLayout *form() {
    auto *f = new QFormLayout();
    f->setFieldGrowthPolicy(QFormLayout::AllNonFixedFieldsGrow);
    return f;
}

QDialogButtonBox *answer(QDialog *window, const QString &action, QPushButton **ok, const char *icon) {
    auto *box = new QDialogButtonBox(QDialogButtonBox::Cancel, window);
    QPushButton *b = box->addButton(action, QDialogButtonBox::AcceptRole);
    if (icon)
        b->setIcon(QIcon::fromTheme(QString::fromLatin1(icon)));
    b->setDefault(true);
    if (ok)
        *ok = b;
    QObject::connect(box, &QDialogButtonBox::accepted, window, &QDialog::accept);
    QObject::connect(box, &QDialogButtonBox::rejected, window, &QDialog::reject);
    return box;
}

QDialogButtonBox *closing(QDialog *window) {
    auto *box = new QDialogButtonBox(QDialogButtonBox::Close, window);
    // Return in a field confirms the field; Escape closes.
    box->button(QDialogButtonBox::Close)->setAutoDefault(false);
    QObject::connect(box, &QDialogButtonBox::rejected, window, &QDialog::reject);
    return box;
}

QHBoxLayout *bottom(std::initializer_list<QPushButton *> left, QWidget *end) {
    auto *row = new QHBoxLayout();
    for (QPushButton *b : left)
        row->addWidget(b);
    row->addStretch(1);
    if (end)
        row->addWidget(end);
    return row;
}

} // namespace ui
