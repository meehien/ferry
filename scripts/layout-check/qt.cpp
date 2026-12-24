// Loaded into shellship-qt with LD_PRELOAD (how: docs/layout.md): writes what is wrong with
// the layout of the windows that are shown to the file $LAYOUT_CHECK.
#include <QAbstractButton>
#include <QAbstractScrollArea>
#include <QAbstractSpinBox>
#include <QApplication>
#include <QCheckBox>
#include <QComboBox>
#include <QEvent>
#include <QFile>
#include <QHeaderView>
#include <QLabel>
#include <QLineEdit>
#include <QMainWindow>
#include <QMenu>
#include <QScreen>
#include <QSet>
#include <QSplitter>
#include <QStackedWidget>
#include <QStyle>
#include <QTabBar>
#include <QTimer>
#include <QToolBar>
#include <QToolButton>

#include <algorithm>

namespace {

class Check : public QObject {
public:
    Check() : m_out(qEnvironmentVariable("LAYOUT_CHECK")) {
        m_out.open(QIODevice::Append | QIODevice::Text);
        m_soon.setSingleShot(true);
        m_soon.setInterval(100); // what changes together is looked at once
        connect(&m_soon, &QTimer::timeout, this, [this] {
            for (QWidget *w : QApplication::topLevelWidgets())
                if (w->isVisible() && !w->inherits("QTipLabel"))
                    window(w);
        });
        qApp->installEventFilter(this);
    }

    bool eventFilter(QObject *o, QEvent *e) override {
        if (o->isWidgetType() && (e->type() == QEvent::Show || e->type() == QEvent::Resize || e->type() == QEvent::LayoutRequest))
            m_soon.start();
        return false;
    }

private:
    void say(const char *what, const QString &detail) {
        const QString line = m_title + QStringLiteral("\t") + QLatin1String(what) + QStringLiteral("\t") + detail;
        if (m_said.contains(line))
            return;
        m_said.insert(line);
        m_out.write(line.toUtf8() + '\n');
        m_out.flush();
    }

    static QString name(const QWidget *w) {
        QString text;
        if (auto *l = qobject_cast<const QLabel *>(w))
            text = l->text();
        else if (auto *b = qobject_cast<const QAbstractButton *>(w))
            text = b->text();
        if (text.isEmpty())
            text = w->accessibleName().isEmpty() ? w->objectName() : w->accessibleName();
        return QLatin1String(w->metaObject()->className()) + QStringLiteral(" “") + text.left(50).replace(QLatin1Char('\n'), QLatin1Char(' ')) + QStringLiteral("”");
    }

    static bool control(const QWidget *w) {
        return qobject_cast<const QLineEdit *>(w) || qobject_cast<const QComboBox *>(w) || qobject_cast<const QAbstractSpinBox *>(w) || qobject_cast<const QAbstractButton *>(w);
    }

    void window(QWidget *w) {
        m_title = w->windowTitle().isEmpty() ? QLatin1String(w->metaObject()->className()) : w->windowTitle();
        const QRect screen = w->screen()->availableGeometry();
        if (w->width() > screen.width() || w->height() > screen.height())
            say("larger than the screen", QStringLiteral("%1 x %2").arg(w->width()).arg(w->height()));
        m_edges.clear();
        inside(w);
        if (!qobject_cast<QMainWindow *>(w) && !qobject_cast<QMenu *>(w))
            edges();
    }

    // The rule for buttons (docs/layout.md): in the middle of the line, and as far from its end as from its top and bottom.
    void line(const QRect &all, QList<QRect> buttons, const QString &of) {
        if (buttons.isEmpty() || all.isEmpty())
            return;
        std::sort(buttons.begin(), buttons.end(), [](const QRect &a, const QRect &b) { return a.left() < b.left(); });
        say("measured", of);
        for (const QRect &b : std::as_const(buttons)) {
            const int above = b.top() - all.top(), below = all.bottom() - b.bottom();
            if (qAbs(above - below) > 1 || above < 3)
                say("a button that is not in the middle of its line", of + QStringLiteral(" %1 above, %2 below").arg(above).arg(below));
        }
        const int end = all.right() - buttons.last().right(), above = buttons.last().top() - all.top();
        if (qAbs(end - above) > 1)
            say("a button that is not at the end of its line", of + QStringLiteral(" %1 to the end, %2 above").arg(end).arg(above));
        for (int i = 1; i < buttons.size(); ++i)
            if (buttons[i].left() - buttons[i - 1].right() < 3 || buttons[i].size() != buttons[i - 1].size())
                say("buttons side by side", of);
    }

    void lines(QWidget *w) {
        if (auto *bar = qobject_cast<QTabBar *>(w); bar && bar->property("used").isValid()) {
            for (int i = 0; i < bar->count(); ++i) {
                QWidget *b = bar->tabButton(i, QTabBar::RightSide);
                QRect shape;
                QMetaObject::invokeMethod(bar->parentWidget()->parentWidget(), "tabShape", Qt::DirectConnection, Q_RETURN_ARG(QRect, shape), Q_ARG(int, i));
                if (b && b->isVisible())
                    line(shape, {b->geometry()}, QStringLiteral("tab ") + bar->tabText(i));
            }
        } else if (auto *menu = qobject_cast<QMenu *>(w); menu && menu->inherits("ButtonMenu")) {
            for (QAction *a : menu->actions()) {
                QList<QRect> places; // the line itself is the first one
                QMetaObject::invokeMethod(menu, "places", Qt::DirectConnection, Q_RETURN_ARG(QList<QRect>, places), Q_ARG(QAction *, a));
                const QRect all = places.isEmpty() ? QRect() : places.takeFirst();
                if (!places.isEmpty())
                    line(all, places, QStringLiteral("menu line ") + a->text().section(QLatin1Char('\t'), 0, 0));
            }
        }
    }

    void inside(QWidget *w) {
        text(w);
        lines(w);
        // These lay out their own parts.
        const bool own = qobject_cast<QAbstractSpinBox *>(w) || qobject_cast<QLineEdit *>(w) || qobject_cast<QComboBox *>(w) || qobject_cast<QTabBar *>(w) || qobject_cast<QHeaderView *>(w) || qobject_cast<QMenu *>(w);
        if (own)
            return;
        auto *area = qobject_cast<QAbstractScrollArea *>(w->parentWidget());
        const bool scrolls = area && area->viewport() == w;
        const bool loose = scrolls || qobject_cast<QAbstractScrollArea *>(w) || qobject_cast<QSplitter *>(w) || qobject_cast<QStackedWidget *>(w) || qobject_cast<QMainWindow *>(w);
        QList<QWidget *> parts;
        for (QObject *o : w->children())
            if (auto *c = qobject_cast<QWidget *>(o); c && c->isVisible() && !c->isWindow() && !c->size().isEmpty() && !c->testAttribute(Qt::WA_TransparentForMouseEvents) && !c->inherits("QFocusFrame") && !c->inherits("QRubberBand"))
                parts << c;
        for (int i = 0; i < parts.size(); ++i) {
            QWidget *c = parts[i];
            if (!loose && !w->rect().contains(c->geometry()))
                say("outside of its place", name(c) + QStringLiteral(" in ") + name(w));
            for (int j = i + 1; !loose && j < parts.size(); ++j) {
                const QRect both = c->geometry().intersected(parts[j]->geometry());
                if (both.width() > 1 && both.height() > 1)
                    say("overlap", name(c) + QStringLiteral(" and ") + name(parts[j]));
            }
            if (control(c) && !qobject_cast<QToolBar *>(w)) {
                if (qMin(c->width(), c->height()) < 20)
                    say("small to click", name(c) + QStringLiteral(" %1 x %2").arg(c->width()).arg(c->height()));
                const QPoint at = c->mapTo(c->window(), QPoint(0, 0));
                m_edges << Edge{at.x(), at.x() + c->width(), c->metaObject()->className(), name(c)};
            }
            inside(c);
        }
    }

    void text(QWidget *w) {
        const QFontMetrics fm = w->fontMetrics();
        const auto widest = [&fm](const QString &t) {
            int most = 0;
            for (const QString &l : t.split(QLatin1Char('\n')))
                most = qMax(most, fm.size(Qt::TextShowMnemonic, l).width());
            return most;
        };
        if (auto *l = qobject_cast<QLabel *>(w); l && !l->text().isEmpty()) {
            if (l->wordWrap() ? l->heightForWidth(l->width()) > l->height() + 1 : widest(l->text()) > l->contentsRect().width() + 1)
                say("text is cut", name(w));
        } else if (auto *b = qobject_cast<QAbstractButton *>(w); b && !b->text().isEmpty()) {
            if (b->minimumSizeHint().width() > b->width() + 1 && !(qobject_cast<QToolButton *>(b) && static_cast<QToolButton *>(b)->toolButtonStyle() == Qt::ToolButtonIconOnly))
                say("text is cut", name(w));
        } else if (auto *e = qobject_cast<QLineEdit *>(w); e && e->text().isEmpty()) {
            if (widest(e->placeholderText()) + 8 > e->contentsRect().width())
                say("text is cut", name(w) + QStringLiteral(": ") + e->placeholderText());
        } else if (auto *c = qobject_cast<QComboBox *>(w); c && !c->isEditable()) {
            if (widest(c->currentText()) + 24 > c->width())
                say("text is cut", name(w) + QStringLiteral(": ") + c->currentText());
        } else if (auto *h = qobject_cast<QHeaderView *>(w); h && h->orientation() == Qt::Horizontal && h->model()) {
            for (int i = 0; i < h->count(); ++i)
                if (!h->isSectionHidden(i) && widest(h->model()->headerData(i, Qt::Horizontal).toString()) + 8 > h->sectionSize(i))
                    say("text is cut", QStringLiteral("column ") + h->model()->headerData(i, Qt::Horizontal).toString());
        }
    }

    // Edges that are nearly at the same place were meant to be there.
    void edges() {
        for (int i = 0; i < m_edges.size(); ++i)
            for (int j = i + 1; j < m_edges.size(); ++j) {
                const auto near = [](int a, int b) { return a != b && qAbs(a - b) <= 6; };
                const Edge &a = m_edges[i], &b = m_edges[j];
                // A button of one row and a field of another are only near by chance.
                if (a.kind == b.kind && near(a.left, b.left) && a.right != b.right)
                    say("left edges differ", QStringLiteral("%1 %2 / %3 %4").arg(a.name).arg(a.left).arg(b.name).arg(b.left));
                if (a.kind != "QCheckBox" && b.kind != "QCheckBox" && near(a.right, b.right) && a.left != b.left)
                    say("right edges differ", QStringLiteral("%1 %2 / %3 %4").arg(a.name).arg(a.right).arg(b.name).arg(b.right));
            }
    }

    struct Edge {
        int left, right;
        QByteArray kind;
        QString name;
    };
    QFile m_out;
    QTimer m_soon;
    QString m_title;
    QSet<QString> m_said;
    QList<Edge> m_edges;
};

void start() {
    if (qApp && qobject_cast<QApplication *>(qApp) && qEnvironmentVariableIsSet("LAYOUT_CHECK"))
        new Check;
}

} // namespace

Q_COREAPP_STARTUP_FUNCTION(start)
