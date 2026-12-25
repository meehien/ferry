// Loaded into shellship-qt with LD_PRELOAD (how: docs/layout.md): writes what is wrong with
// the layout of the windows that are shown to the file $LAYOUT_CHECK.
#include <QAbstractButton>
#include <QAbstractScrollArea>
#include <QAbstractSpinBox>
#include <QApplication>
#include <QCheckBox>
#include <QComboBox>
#include <QDialog>
#include <QEvent>
#include <QFile>
#include <QFileDialog>
#include <QHeaderView>
#include <QLabel>
#include <QLineEdit>
#include <QMainWindow>
#include <QMenu>
#include <QPointer>
#include <QPushButton>
#include <QScreen>
#include <QSet>
#include <QSplitter>
#include <QStackedWidget>
#include <QStyle>
#include <QTabBar>
#include <QTabWidget>
#include <QTextDocument>
#include <QTimer>
#include <QToolBar>
#include <QToolButton>

#include <algorithm>
#include <cstdlib>
#include <unistd.h>

// The dialogs of the desktop for files are not ours: with this library they are only asked for, and nobody answers.
#define NO_FILE_DIALOG(result, name, ...) \
    result QFileDialog::name(QWidget *w, const QString &a, const QString &b __VA_ARGS__) { \
        Q_UNUSED(w) Q_UNUSED(a) Q_UNUSED(b) \
        return {}; \
    }
NO_FILE_DIALOG(QString, getOpenFileName, , const QString &, QString *, Options)
NO_FILE_DIALOG(QStringList, getOpenFileNames, , const QString &, QString *, Options)
NO_FILE_DIALOG(QString, getSaveFileName, , const QString &, QString *, Options)
NO_FILE_DIALOG(QString, getExistingDirectory, , Options)

namespace {

class Check : public QObject {
public:
    Check() : m_out(qEnvironmentVariable("LAYOUT_CHECK")) {
        if (!m_out.open(QIODevice::Append | QIODevice::Text))
            qFatal("LAYOUT_CHECK can't be written");
        m_soon.setSingleShot(true);
        m_soon.setInterval(100); // what changes together is looked at once
        connect(&m_soon, &QTimer::timeout, this, &Check::look);
        qApp->installEventFilter(this);
    }

    bool eventFilter(QObject *o, QEvent *e) override {
        if (o->isWidgetType() && (e->type() == QEvent::Show || e->type() == QEvent::Resize || e->type() == QEvent::LayoutRequest))
            m_soon.start();
        return false;
    }

    // The dialog of the desktop for files is not ours.
    static bool ofSystem(const QWidget *w) {
        if (w->inherits("QFileDialog") || w->inherits("KDEPlatformFileDialog"))
            return true;
        const auto parts = w->findChildren<QWidget *>();
        return std::any_of(parts.begin(), parts.end(), [](const QWidget *p) { return p->inherits("KFileWidget"); });
    }

    void look() {
        for (QWidget *w : QApplication::topLevelWidgets())
            if (w->isVisible() && !w->inherits("QTipLabel") && !ofSystem(w))
                window(w);
    }

    void line(const QString &title, const char *what, const QString &detail) {
        m_out.write((title + QStringLiteral("\t") + QLatin1String(what) + QStringLiteral("\t") + detail).toUtf8() + '\n');
        m_out.flush();
    }

private:
    friend class Press;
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
        if (auto *main = qobject_cast<QMainWindow *>(w))
            top(main);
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
                say("a button that is not in the middle of its line", of + QStringLiteral(" %1 above, %2 below; %3 high, the button %4").arg(above).arg(below).arg(all.height()).arg(b.height()));
        }
        const int end = all.right() - buttons.last().right(), above = buttons.last().top() - all.top();
        if (qAbs(end - above) > 1)
            say("a button that is not at the end of its line", of + QStringLiteral(" %1 to the end, %2 above").arg(end).arg(above));
        for (int i = 1; i < buttons.size(); ++i)
            if (buttons[i].left() - buttons[i - 1].right() < 3 || buttons[i].size() != buttons[i - 1].size())
                say("buttons side by side", of);
    }

    // ☰ is at the end of the toolbar, and the program's icon as large as those beside it.
    void top(QMainWindow *w) {
        auto *tools = w->findChild<QToolBar *>(QStringLiteral("main-toolbar"));
        if (!tools || !tools->isVisible())
            return;
        auto *more = tools->findChild<QToolButton *>(QStringLiteral("menu-button"));
        say("measured", QStringLiteral("toolbar"));
        if (!more || !more->isVisible())
            say("no menu button at the end of the toolbar", QString());
        for (QToolButton *b : tools->findChildren<QToolButton *>()) {
            if (!more || !b->isVisible() || !b->property("tbItem").isValid())
                continue;
            const QPoint at = b->mapTo(tools, QPoint()), end = more->mapTo(tools, QPoint());
            if (tools->orientation() == Qt::Horizontal ? at.x() > end.x() : at.y() > end.y())
                say("a button after the menu button", name(b));
        }
        if (auto *icon = tools->findChild<QLabel *>(QStringLiteral("program-icon")); icon && icon->isVisible() && qAbs(icon->pixmap().deviceIndependentSize().height() - tools->iconSize().height()) > 1)
            say("the icon of the program has another size than the others", QStringLiteral("%1 and %2").arg(icon->pixmap().deviceIndependentSize().height()).arg(tools->iconSize().height()));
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
            // "+" is beside the last tab, unless the tabs need more room than there is.
            auto *add = bar->parentWidget()->findChild<QToolButton *>(QStringLiteral("new-tab"));
            const int tabs = bar->count() ? bar->x() + bar->tabRect(bar->count() - 1).right() + 1 : bar->x();
            say("measured", QStringLiteral("new tab"));
            if (!add || !add->isVisible())
                say("no button for a new tab", bar->tabText(0));
            else if (tabs <= bar->geometry().right() + 1 && (add->x() < tabs || add->x() - tabs > 12))
                say("+ is not beside the last tab", QStringLiteral("%1 after it").arg(add->x() - tabs));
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
                // "+" is on the free part of the tab bar, see lines().
                if (both.width() > 1 && both.height() > 1 && parts[j]->objectName() != QLatin1String("new-tab"))
                    say("overlap", name(c) + QStringLiteral(" and ") + name(parts[j]));
            }
            if (control(c) && !qobject_cast<QToolBar *>(w)) {
                if (qMin(c->width(), c->height()) < 20)
                    say("small to click", name(c) + QStringLiteral(" %1 x %2").arg(c->width()).arg(c->height()));
                const QPoint at = c->mapTo(c->window(), QPoint(0, 0));
                m_edges << Edge{page(c), at.x(), at.x() + c->width(), c->metaObject()->className(), name(c)};
            }
            inside(c);
        }
    }

    void text(QWidget *w) {
        const QFontMetrics fm = w->fontMetrics();
        const auto widest = [&fm](QString t) {
            if (Qt::mightBeRichText(t)) {
                QTextDocument plain;
                plain.setHtml(t);
                t = plain.toPlainText();
            }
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
            // A path is as long as it is.
            if (!e->placeholderText().startsWith(QLatin1Char('/')) && widest(e->placeholderText()) + 8 > e->contentsRect().width())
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
                if (a.page != b.page)
                    continue;
                // A button of one row and a field of another are only near by chance.
                if (a.kind == b.kind && near(a.left, b.left) && a.right != b.right)
                    say("left edges differ", QStringLiteral("%1 %2 / %3 %4").arg(a.name).arg(a.left).arg(b.name).arg(b.left));
                if (a.kind != "QCheckBox" && b.kind != "QCheckBox" && near(a.right, b.right) && a.left != b.left)
                    say("right edges differ", QStringLiteral("%1 %2 / %3 %4").arg(a.name).arg(a.right).arg(b.name).arg(b.right));
            }
    }

    // What is on the page of a tab begins and ends inside of its frame.
    static const QWidget *page(const QWidget *w) {
        for (; w; w = w->parentWidget())
            if (qobject_cast<const QTabWidget *>(w))
                return w;
        return nullptr;
    }

    struct Edge {
        const QWidget *page;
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

// With $PRESS_ACTIONS, a file with the names of all actions, one in each line (scripts/press-everything.sh): does each of
// them, and presses everything in the main window and in each window that opens. What there is comes from the windows, so
// that nothing new is forgotten. $PRESS_RESET is a program that brings the files back before each action.
class Press : public QObject {
public:
    explicit Press(Check *check) : m_check(check) {
        QFile f(qEnvironmentVariable("PRESS_ACTIONS"));
        if (f.open(QIODevice::ReadOnly))
            m_targets = QStringList(QString()) + QString::fromUtf8(f.readAll()).trimmed().split(QLatin1Char('\n')); // the first is the main window itself
        m_next.setSingleShot(true);
        connect(&m_next, &QTimer::timeout, this, &Press::step);
        m_next.start(500);
    }

private:
    static QMainWindow *mainWindow() {
        for (QWidget *w : QApplication::topLevelWidgets())
            if (auto *m = qobject_cast<QMainWindow *>(w); m && m->isVisible())
                return m;
        return nullptr;
    }

    // What lies on top: a menu or another window.
    static QWidget *onTop() {
        if (QWidget *p = QApplication::activePopupWidget())
            return p;
        if (QWidget *m = QApplication::activeModalWidget())
            return m;
        QWidget *found = nullptr;
        for (QWidget *w : QApplication::topLevelWidgets())
            if (w->isVisible() && w != mainWindow() && !w->inherits("QTipLabel") && w->windowType() != Qt::ToolTip && w->windowType() != Qt::SplashScreen)
                found = w;
        return found;
    }

    static void closeOne(QWidget *w) {
        if (auto *d = qobject_cast<QDialog *>(w))
            d->reject();
        if (w->isVisible())
            w->close();
        if (w->isVisible())
            w->hide();
    }

    static bool within(const QWidget *w, const char *kind) {
        for (; w; w = w->parentWidget())
            if (w->inherits(kind))
                return true;
        return false;
    }

    static bool canPress(const QWidget *w) {
        // The button that closes the window itself would be the end.
        if (!w->isEnabled() || within(w, "QFileDialog") || w->accessibleName().startsWith(QLatin1String("Close ShellShip")) || w->toolTip().startsWith(QLatin1String("Close ShellShip")) || (w->parentWidget() && (within(w->parentWidget(), "QAbstractSpinBox") || within(w->parentWidget(), "QComboBox") || within(w->parentWidget(), "QLineEdit"))))
            return false;
        return qobject_cast<const QAbstractButton *>(w) || qobject_cast<const QComboBox *>(w) || qobject_cast<const QLineEdit *>(w) || qobject_cast<const QAbstractSpinBox *>(w);
    }

    // The first one that was not pressed yet. Of many alike in one place 25 are enough.
    QWidget *nextIn(QWidget *scope, const QString &where, QString *key) {
        for (QWidget *w : scope->findChildren<QWidget *>()) {
            if (!w->isVisible() || w->window() != scope->window() || w->size().isEmpty() || !canPress(w))
                continue;
            QString name = Check::name(w);
            if (auto *b = qobject_cast<QAbstractButton *>(w); b && b->text().isEmpty())
                name += b->toolTip();
            const QString k = where + QStringLiteral(": ") + name, kind = where + QLatin1String(w->metaObject()->className()) + QLatin1String(w->parentWidget() ? w->parentWidget()->metaObject()->className() : "");
            if (m_pressed.contains(k) || m_kinds.value(kind) >= 25)
                continue;
            ++m_kinds[kind];
            *key = k;
            return w;
        }
        return nullptr;
    }

    struct Heard : QObject {
        using QObject::receivers;
    };

    // A button that nothing listens to does nothing.
    static bool doesSomething(const QAbstractButton *b) {
        if (b->isCheckable() || b->group())
            return true;
        if (auto *t = qobject_cast<const QToolButton *>(b); t && (t->defaultAction() || t->menu()))
            return true;
        if (auto *p = qobject_cast<const QPushButton *>(b); p && p->menu())
            return true;
        auto *h = static_cast<const Heard *>(static_cast<const QObject *>(b));
        return h->receivers(SIGNAL(clicked(bool))) > 0 || h->receivers(SIGNAL(clicked())) > 0 || h->receivers(SIGNAL(pressed())) > 0 || h->receivers(SIGNAL(released())) > 0;
    }

    void press(QWidget *w, const QString &where) {
        if (auto *e = qobject_cast<QLineEdit *>(w)) {
            if (!e->isReadOnly()) {
                e->setFocus();
                e->selectAll();
                e->insert(QStringLiteral("a"));
                emit e->textEdited(e->text());
                emit e->editingFinished();
            }
        } else if (auto *c = qobject_cast<QComboBox *>(w)) {
            if (c->count() > 1) {
                c->setCurrentIndex((c->currentIndex() + 1) % c->count());
                emit c->activated(c->currentIndex());
            }
        } else if (auto *s = qobject_cast<QAbstractSpinBox *>(w)) {
            s->stepUp();
        } else if (auto *b = qobject_cast<QAbstractButton *>(w)) {
            if (!doesSomething(b))
                m_check->line(where, "a button that does nothing", Check::name(b));
            b->click();
        }
    }

    void nextTarget() {
        for (int n = 0; n < 20 && onTop(); ++n)
            closeOne(onTop());
        m_open = m_looked = m_more = false;
        m_opened = 0;
        if (++m_at < m_targets.size())
            return;
        m_check->line(QStringLiteral("all"), "pressed", QStringLiteral("%1 elements and %2 actions").arg(m_pressed.size()).arg(m_targets.size() - 1));
        _exit(0);
    }

    // What is pressed can open a window that comes back only when it is closed. Therefore the timer goes on before that.
    void step() {
        m_next.start(30);
        QMainWindow *window = mainWindow();
        if (!window)
            return;
        const QString action = m_targets.at(m_at);
        if (!m_open) {
            // Back to the files as they were, wherever the last one has gone, and all of them selected.
            const auto run = [window](const char *id) {
                if (auto *a = window->findChild<QAction *>(QLatin1String(id)))
                    a->trigger();
            };
            if (m_phase == 0) {
                if (m_opened++ == 0 && qEnvironmentVariableIsSet("PRESS_RESET"))
                    (void)!system(qgetenv("PRESS_RESET").constData());
                run("go-home");
                run("reload");
            }
            if (++m_phase < 8)
                return;
            if (m_phase == 8)
                return run("select-all");
            m_phase = 0;
            m_open = true;
            m_looked = m_more = false;
            m_waits = 0;
            if (action.isEmpty())
                return;
            m_check->line(QStringLiteral("action"), "press", action);
            QAction *a = window->findChild<QAction *>(action);
            if (!a) {
                m_check->line(QStringLiteral("action"), "an action that is not there", action);
                return nextTarget();
            }
            if (a->isEnabled())
                a->trigger();
            else
                m_check->line(QStringLiteral("action"), "disabled", action);
            return;
        }
        QPointer<QWidget> top = onTop();
        if (!top && !action.isEmpty()) {
            // It takes a moment, and some have no window. One that was closed by a button is opened again for the others.
            if (++m_waits < 5)
                return;
            if (!m_more || m_opened > 60)
                return nextTarget();
            m_open = false;
            return;
        }
        QWidget *scope = top ? top.data() : window;
        if (!m_looked) {
            if (++m_waits < 4)
                return;
            m_check->look();
            m_looked = true;
        }
        const QString where = scope->windowTitle().isEmpty() ? QLatin1String(scope->metaObject()->className()) : scope->windowTitle();
        QString key;
        // The entries of a menu are actions, and they are done as such. The window is what else there is.
        QWidget *w = qobject_cast<QMenu *>(scope) || Check::ofSystem(scope) ? nullptr : nextIn(scope, where, &key);
        if (w) {
            m_check->line(where, "press", key);
            m_pressed.insert(key);
            m_more = true;
            m_waits = 0;
            press(w, where);
            m_looked = onTop() == top;
            return;
        }
        if (top) {
            m_looked = m_more = false;
            m_waits = 0;
            return closeOne(top);
        }
        nextTarget();
    }

    Check *m_check;
    QTimer m_next;
    QStringList m_targets;
    int m_at = 0, m_waits = 0, m_opened = 0, m_phase = 0;
    bool m_open = false, m_looked = false, m_more = false;
    QSet<QString> m_pressed;
    QHash<QString, int> m_kinds;
};

void start() {
    if (!qApp || !qobject_cast<QApplication *>(qApp) || !qEnvironmentVariableIsSet("LAYOUT_CHECK"))
        return;
    auto *check = new Check;
    if (qEnvironmentVariableIsSet("PRESS_ACTIONS"))
        new Press(check);
}

} // namespace

Q_COREAPP_STARTUP_FUNCTION(start)
