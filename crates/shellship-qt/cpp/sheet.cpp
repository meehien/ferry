#include "sheet.h"

#include <QAbstractButton>
#include <QDialogButtonBox>
#include <QFontDatabase>
#include <QFormLayout>
#include <QGroupBox>
#include <QHeaderView>
#include <QImageReader>
#include <QKeyEvent>
#include <QLabel>
#include <QLineEdit>
#include <QListWidget>
#include <QMessageBox>
#include <QPlainTextEdit>
#include <QProgressBar>
#include <QScrollBar>
#include <QSplitter>
#include <QStackedLayout>
#include <QStyleOptionButton>
#include <QTabWidget>
#include <QTreeView>
#include <QTreeWidget>
#include <QVBoxLayout>

#include "formrow.h"
#include "layout.h"
#include "look.h"
#include "rows.h"
#include "window.h"

// ---- parts --------------------------------------------------------------------------------

void Button::set(QAbstractButton *b, const bridge::Btn &from) {
    b->setText(from.label);
    b->setIcon(from.icon.empty() ? QIcon() : look::button(from.icon));
    b->setToolTip(from.tip);
    b->setEnabled(from.enabled);
    b->setProperty("id", from.id.bytes());
    if (b->text().isEmpty())
        b->setAccessibleName(from.tip);
    if (auto *mine = dynamic_cast<Button *>(b); mine && std::exchange(mine->m_opens, from.opens) != from.opens)
        mine->updateGeometry();
}

void Button::tells(QAbstractButton *b, const Told &told) {
    QObject::connect(b, &QAbstractButton::clicked, b, [b, told] { told(b->property("id").toByteArray(), MainWindow::at(b, QPoint(0, b->height()))); });
}

void Button::initStyleOption(QStyleOptionButton *option) const {
    QPushButton::initStyleOption(option);
    option->features.setFlag(QStyleOptionButton::HasMenu, m_opens);
}

namespace {

// One text that grows at its end.
class LogText : public QPlainTextEdit {
public:
    explicit LogText(QWidget *parent) : QPlainTextEdit(parent), m_lines(RowsModel::Of::Lines, this) {
        setReadOnly(true);
        setFont(QFontDatabase::systemFont(QFontDatabase::FixedFont));
        setMaximumBlockCount(50000);
        connect(&m_lines, &QAbstractItemModel::dataChanged, this, [this] { more(); });
        connect(&m_lines, &QAbstractItemModel::rowsRemoved, this, [this] { more(); });
    }
    void setList(quint64 list) { m_lines.setList(list); }

private:
    void more() {
        const int count = m_lines.rowCount();
        if (count < m_count || (m_count && m_lines.row(0).detail != m_first)) {
            clear();
            m_count = 0;
        }
        if (count == m_count)
            return;
        m_first = m_lines.row(0).detail;
        // It follows the end only if the user is there.
        QScrollBar *bar = verticalScrollBar();
        const bool atEnd = bar->value() >= bar->maximum() - 1;
        QTextCursor c(document());
        c.movePosition(QTextCursor::End);
        c.beginEditBlock();
        QTextCharFormat plain, problem;
        problem.setForeground(QColor(0xda, 0x44, 0x53));
        for (; m_count < count; ++m_count) {
            const RowsModel::Row r = m_lines.row(m_count);
            if (m_count)
                c.insertBlock();
            c.insertText(r.detail, r.mark == bridge::Mark::Problem ? problem : plain);
        }
        c.endEditBlock();
        if (atEnd)
            bar->setValue(bar->maximum());
    }

    RowsModel m_lines;
    int m_count = 0;
    QString m_first;
};

QStringList idsOf(const bridge::List<bridge::Btn> &a, const bridge::List<bridge::Btn> &b) {
    QStringList l;
    for (const bridge::Btn &x : a)
        l << QString(x.id);
    l << QString();
    for (const bridge::Btn &x : b)
        l << QString(x.id);
    return l;
}

// "Close", "Cancel", "OK", "Yes" and "Apply" are the same in all programs of the desktop: their icons, and the letter to press.
void likeOthers(QPushButton *b) {
    struct Known {
        QString text;
        QIcon icon;
    };
    static const QList<Known> known = [] {
        QList<Known> l;
        const QDialogButtonBox box(QDialogButtonBox::Ok | QDialogButtonBox::Cancel | QDialogButtonBox::Close | QDialogButtonBox::Yes | QDialogButtonBox::Apply);
        for (const QAbstractButton *o : box.buttons())
            l.append({o->text(), o->icon()});
        return l;
    }();
    for (const Known &k : known)
        if (QString(k.text).remove(QLatin1Char('&')) == b->text()) {
            b->setText(k.text);
            b->setIcon(k.icon);
            return;
        }
}

QLabel *plain(QWidget *parent) {
    auto *l = new QLabel(parent);
    l->setTextFormat(Qt::PlainText);
    l->setWordWrap(true);
    l->setTextInteractionFlags(Qt::TextSelectableByMouse);
    return l;
}

bool isGroup(const QTreeWidgetItem *i) { return i->childIndicatorPolicy() == QTreeWidgetItem::ShowIndicator; }

QString signs(const bridge::Side &s) {
    QString t = s.title;
    for (const bridge::Text &more : {s.sign, s.detail})
        if (!more.empty())
            t += QStringLiteral("  ") + more;
    return t;
}

bool isHeld(const QMouseEvent *e, Qt::KeyboardModifier m) { return e->modifiers().testFlag(m); }

// What all windows tell shellship-ui, which closes them.
template <class Window> class Heard : public Window {
public:
    Heard(const bridge::Sheet &s, QWidget *parent) : Window(parent), m_id(s.id.bytes()) {
        this->setAttribute(Qt::WA_DeleteOnClose);
        this->setWindowModality(s.beside ? Qt::NonModal : Qt::WindowModal);
    }
    void reject() override { bridge::user_close(); }

protected:
    bool event(QEvent *event) override {
        if (event->type() == QEvent::WindowActivate)
            bridge::user_front(m_id);
        if (event->type() == QEvent::WindowDeactivate && this->parentWidget()->isActiveWindow())
            bridge::user_front({});
        return Window::event(event);
    }
    // All that has no use here is known there: Enter, Escape, and the arrow keys for the lines.
    void keyPressEvent(QKeyEvent *event) override {
        if (!MainWindow::key(event))
            event->ignore();
    }
    void closeEvent(QCloseEvent *event) override {
        event->ignore();
        bridge::user_front(m_id);
        bridge::user_close();
    }

    const QByteArray m_id;
};

// ---- a few words, and answers ----------------------------------------------------------------

class QuestionBox : public Heard<QMessageBox> {
public:
    QuestionBox(const bridge::Sheet &s, QWidget *parent);
    void show(const bridge::Sheet &s);
    // Shellship-ui closes it.
    void done(int) override {}

protected:
    void keyPressEvent(QKeyEvent *event) override {
        // Its whole text, as in all of these.
        if (event->matches(QKeySequence::Copy))
            QMessageBox::keyPressEvent(event);
        else
            Heard::keyPressEvent(event);
    }

private:
    QHash<QByteArray, QPushButton *> m_buttons;
};

// Whether nothing is to be filled in.
bool onlyAsks(const bridge::Sheet &s) {
    if (s.stand == bridge::Stand::About)
        return true;
    bool fields = false;
    for (const bridge::Row &r : s.rows)
        fields = fields || r.kind != bridge::RowKind::Code;
    return s.stand == bridge::Stand::Question && !fields;
}

QuestionBox::QuestionBox(const bridge::Sheet &s, QWidget *parent) : Heard(s, parent) {
    setOption(Option::DontUseNativeDialog);
    if (s.icon.bytes() == "question")
        setIcon(Question);
    else if (s.icon.bytes() == "warning")
        setIcon(Warning);
    else if (s.icon.bytes() == "information")
        setIcon(Information);
    else
        setIconPixmap(windowIcon().pixmap(style()->pixelMetric(QStyle::PM_MessageBoxIconSize, nullptr, this)));
    int n = 0;
    QPushButton *usual = nullptr;
    for (const bridge::Btn &b : s.right) {
        // The first one changes nothing.
        const bool out = n++ == 0 && s.right.size > 1;
        const ButtonRole role = out ? RejectRole : b.kind == bridge::BtnKind::Danger ? DestructiveRole : b.kind == bridge::BtnKind::Primary ? AcceptRole : ActionRole;
        QPushButton *mine = addButton(b.label, role);
        m_buttons.insert(b.id.bytes(), mine);
        if (b.usual || (!usual && b.kind != bridge::BtnKind::Plain))
            usual = mine;
    }
    setDefaultButton(usual);
    connect(this, &QMessageBox::buttonClicked, this, [](const QAbstractButton *b) { bridge::user_button(b->property("id").toByteArray(), {}); });
    show(s);
}

void QuestionBox::show(const bridge::Sheet &s) {
    setWindowTitle(s.title);
    QString text = s.text;
    if (s.stand == bridge::Stand::About) {
        text = text.toHtmlEscaped();
        for (const bridge::Btn &b : s.left)
            text.replace(b.label, QStringLiteral("<a href=\"%1\">%2</a>").arg(b.tip, b.label));
        text = QStringLiteral("<h3>%1</h3><p>%2<br>Qt %3</p>").arg(QString(s.heading).toHtmlEscaped(), text.replace(QLatin1String("\n\n"), QLatin1String("</p><p>")).replace(QLatin1Char('\n'), QLatin1String("<br>")), QString::fromLatin1(qVersion()));
    } else if (!s.heading.empty()) {
        setInformativeText(text);
        text = QStringLiteral("<b>%1</b>").arg(QString(s.heading).toHtmlEscaped());
    }
    if (this->text() != text) {
        setTextFormat(s.heading.empty() ? Qt::PlainText : Qt::RichText);
        setText(text);
    }
    for (const bridge::Row &r : s.rows)
        setDetailedText(r.detail.empty() ? r.value : r.detail);
    for (const bridge::Btn &b : s.right)
        if (QPushButton *mine = m_buttons.value(b.id.bytes())) {
            ::Button::set(mine, b);
            likeOthers(mine);
        }
}

// ---- a window -----------------------------------------------------------------------------

class SheetWindow : public Heard<QDialog> {
public:
    SheetWindow(const bridge::Sheet &s, QWidget *parent);
    void show(const bridge::Sheet &s);

protected:
    bool eventFilter(QObject *watched, QEvent *event) override;

private:
    void build(const bridge::Sheet &s);
    void showSide(const bridge::Sheet &s);
    void showTexts(const bridge::Sheet &s);
    void showNone(const bridge::Sheet &s);
    // Whether there are others now, or in another order.
    bool showRows(const bridge::List<bridge::Row> &rows, QList<FormRow *> *mine, QWidget *in, const bridge::Sheet &s, bridge::Form form);
    void placeRows(const bridge::Sheet &s);
    void showTable(const bridge::Sheet &s);
    void giveFocus(const bridge::Sheet &s);
    void arrangeColumns();
    void showTree(const bridge::List<bridge::Side> &all);
    // Those of the row at the bottom, or beside the list at the left, with what they are now.
    void show(const bridge::List<bridge::Btn> &left, const bridge::List<bridge::Btn> &right, QBoxLayout *in, QStringList *now);
    QLineEdit *searchField(void (*told)(bridge::Text), bool sign);

    const bridge::Stand m_stand;
    // `m_tools`: the buttons of a tab, when they are not those of the window.
    QBoxLayout *m_body = nullptr, *m_tools = nullptr, *m_foot = nullptr;
    QLabel *m_icon = nullptr, *m_heading = nullptr, *m_text = nullptr, *m_none = nullptr, *m_noneSign = nullptr, *m_status = nullptr, *m_problem = nullptr;
    QProgressBar *m_busy = nullptr;
    QLineEdit *m_find = nullptr, *m_sideFind = nullptr;
    QTabWidget *m_tabs = nullptr;
    QWidget *m_inside = nullptr;
    QListWidget *m_pages = nullptr;
    QTreeWidget *m_tree = nullptr;
    QStringList m_treeNow;
    QList<QTreeWidgetItem *> m_treeItems;
    QBoxLayout *m_sideButtons = nullptr;
    QStringList m_sideNow;
    ui::ScrollArea *m_scroll = nullptr;
    QWidget *m_form = nullptr, *m_under = nullptr;
    QList<FormRow *> m_rows, m_below;
    QPlainTextEdit *m_page = nullptr;
    LogText *m_log = nullptr;
    QTreeView *m_table = nullptr;
    RowsModel *m_lines = nullptr;
    RowDelegate *m_delegate = nullptr;
    QList<float> m_widths;
    QStringList m_buttons, m_toolsNow;
    int m_focusTick = 0, m_scrollTick = 0;
};

SheetWindow::SheetWindow(const bridge::Sheet &s, QWidget *parent) : Heard(s, parent), m_stand(s.stand) {
    build(s);
    show(s);
    ui::size(this, qRound(s.width), qRound(s.height));
}

QLineEdit *SheetWindow::searchField(void (*told)(bridge::Text), bool sign) {
    auto *e = new QLineEdit(this);
    e->setClearButtonEnabled(true);
    if (sign)
        e->addAction(look::button(QStringLiteral("search")), QLineEdit::LeadingPosition);
    connect(e, &QLineEdit::textEdited, this, [told](const QString &text) { told(text.toUtf8()); });
    // The sign that empties it is not typing.
    connect(e, &QLineEdit::textChanged, this, [e, told](const QString &text) {
        if (text.isEmpty() && e->isModified())
            told({});
    });
    return e;
}

// What it has from its start; which rows, lines and buttons there are changes later.
void SheetWindow::build(const bridge::Sheet &s) {
    auto *all = new QVBoxLayout(this);
    // Where the content and the buttons are.
    QVBoxLayout *main = all;
    auto *sides = new QHBoxLayout();
    sides->setSpacing(2 * ui::unit());
    all->addLayout(sides, 1);
    m_body = new QVBoxLayout();
    // Not the one between the sides, which it would take over.
    m_body->setSpacing(all->spacing());

    if (s.side.there() && !s.tabs) {
        auto *left = new QVBoxLayout();
        left->setSpacing(s.side_tree ? ui::unit() : 2 * ui::unit());
        if (s.side_find) {
            m_sideFind = searchField(bridge::user_side_find, true);
            left->addWidget(m_sideFind);
        }
        QAbstractItemView *view;
        if (s.side_tree) {
            view = m_tree = new QTreeWidget(this);
            m_tree->setHeaderHidden(true);
            // Two signs stand behind the name.
            m_tree->setColumnCount(3);
            m_tree->header()->setStretchLastSection(false);
            m_tree->header()->setMinimumSectionSize(ui::icon());
            m_tree->header()->setSectionResizeMode(0, QHeaderView::Stretch);
            for (const int c : {1, 2}) {
                m_tree->header()->setSectionResizeMode(c, QHeaderView::Fixed);
                m_tree->setColumnWidth(c, ui::icon() + ui::unit());
            }
            m_tree->setIndentation(14);
            m_tree->setUniformRowHeights(true);
            m_tree->setExpandsOnDoubleClick(false);
            m_tree->setAllColumnsShowFocus(true);
            m_tree->setAccessibleName(s.title);
            const auto tell = [](void (*told)(uintptr_t), bool groups) {
                return [told, groups](QTreeWidgetItem *i) {
                    if (i && isGroup(i) == groups)
                        told(i->data(0, Qt::UserRole).toUInt());
                };
            };
            connect(m_tree, &QTreeWidget::currentItemChanged, this, tell(bridge::user_side, false));
            connect(m_tree, &QTreeWidget::itemActivated, this, tell(bridge::user_side_open, false));
            connect(m_tree, &QTreeWidget::itemExpanded, this, tell(bridge::user_side, true));
            connect(m_tree, &QTreeWidget::itemCollapsed, this, tell(bridge::user_side, true));
            // All of a group's line folds it, not only the arrow.
            connect(m_tree, &QTreeWidget::itemClicked, this, [](QTreeWidgetItem *i) {
                if (isGroup(i))
                    i->setExpanded(!i->isExpanded());
            });
        } else {
            view = m_pages = new QListWidget(this);
            m_pages->setObjectName(QStringLiteral("settings-pages"));
            m_pages->setAccessibleName(s.title);
            connect(m_pages, &QListWidget::currentRowChanged, this, [](int row) {
                if (row >= 0)
                    bridge::user_side(row);
            });
        }
        view->setIconSize(QSize(ui::icon(), ui::icon()));
        view->setContextMenuPolicy(Qt::CustomContextMenu);
        connect(view, &QWidget::customContextMenuRequested, this, [this, view](const QPoint &pos) {
            const QModelIndex i = view->indexAt(pos);
            if (i.isValid())
                bridge::user_side_menu(m_tree ? i.data(Qt::UserRole).toInt() : i.row(), MainWindow::at(view->viewport(), pos));
        });
        left->addWidget(view, 1);
        m_sideButtons = new QHBoxLayout();
        left->addLayout(m_sideButtons);
        if (s.side_tree) {
            // Their names can be long: the user shares out the width. The buttons of the window belong to the right side.
            auto *split = new QSplitter(Qt::Horizontal, this);
            split->setChildrenCollapsible(false);
            auto *side = new QWidget(split), *rest = new QWidget(split);
            side->setLayout(left);
            left->setContentsMargins(0, 0, ui::unit(), 0);
            main = new QVBoxLayout(rest);
            main->setContentsMargins(ui::unit(), 0, 0, 0);
            split->setStretchFactor(1, 1);
            split->setSizes({qRound(s.side_width), qRound(s.width - s.side_width)});
            sides->addWidget(split);
        } else {
            view->setFixedWidth(qRound(s.side_width));
            sides->addLayout(left);
        }
    }
    if (s.tabs) {
        // Each tab is a page with nothing in it: what is shown stands in the one in front.
        m_tabs = new QTabWidget(this);
        m_tabs->setDocumentMode(!s.log);
        m_inside = new QWidget(m_tabs);
        m_inside->setLayout(m_body);
        for (qsizetype i = 0; i < qsizetype(s.side.size); ++i) {
            auto *page = new QWidget(m_tabs);
            auto *l = new QVBoxLayout(page);
            l->setContentsMargins(0, 0, 0, 0);
            m_tabs->addTab(page, {});
        }
        connect(m_tabs, &QTabWidget::currentChanged, this, [](int i) { bridge::user_side(i); });
        sides->addWidget(m_tabs, 1);
    } else if (main != all) {
        main->addLayout(m_body, 1);
    } else {
        sides->addLayout(m_body, 1);
    }
    // The name of what is read stands in one line with the facts about it.
    m_heading = m_stand == bridge::Stand::Reader ? new QLabel(this) : ui::title({}, this);
    m_body->addWidget(m_heading);

    auto *said = new QHBoxLayout();
    said->setSpacing(2 * ui::unit());
    m_icon = new QLabel(this);
    said->addWidget(m_icon, 0, Qt::AlignTop);
    m_text = plain(this);
    said->addWidget(m_text, 1);
    m_body->addLayout(said);

    m_form = new QWidget(this);
    m_scroll = ui::scrolled(m_form, this);

    if (s.log) {
        auto *stack = new QStackedLayout();
        stack->setStackingMode(QStackedLayout::StackAll);
        m_log = new LogText(this);
        m_log->setAccessibleName(s.title);
        m_none = ui::empty({}, this);
        m_none->setAttribute(Qt::WA_TransparentForMouseEvents);
        stack->addWidget(m_log);
        stack->addWidget(m_none);
        stack->setCurrentWidget(m_none);
        m_body->addLayout(stack, 1);
    }
    m_body->addWidget(m_scroll, m_log || s.table ? 0 : 1);
    m_under = new QWidget(this);
    (new QVBoxLayout(m_under))->setContentsMargins(0, 0, 0, 0);
    m_body->addWidget(m_under);
    if (m_tabs && !m_log) {
        m_tools = new QHBoxLayout();
        m_body->addLayout(m_tools);
    }

    m_status = ui::note({}, this);
    m_problem = ui::problem(this);
    m_busy = new QProgressBar(this);
    m_busy->setRange(0, 0);
    m_busy->setTextVisible(false);
    for (QWidget *w : std::initializer_list<QWidget *>{m_status, m_problem, m_busy})
        m_body->addWidget(w);

    m_foot = new QHBoxLayout();
    main->addLayout(m_foot);
}

void SheetWindow::show(const bridge::Sheet &s) {
    setWindowTitle(s.title);
    showSide(s);
    showTexts(s);
    if (showRows(s.rows, &m_rows, m_form, s, s.form))
        placeRows(s);
    m_scroll->setVisible(!m_rows.isEmpty() || (!m_log && !s.table && !s.text.there() && s.picture.empty() && s.empty.empty()));
    if (showRows(s.below, &m_below, m_under, s, bridge::Form::Rows))
        for (FormRow *r : std::as_const(m_below))
            m_under->layout()->addWidget(r);
    m_under->setVisible(!m_below.isEmpty());
    showTable(s);
    if (m_sideButtons)
        show(s.side_buttons, {}, m_sideButtons, &m_sideNow);
    if (m_tools)
        show(s.left, {}, m_tools, &m_toolsNow);
    show(m_tools ? bridge::List<bridge::Btn>{} : s.left, s.right, m_foot, &m_buttons);
    giveFocus(s);
}

// ---- its parts ----------------------------------------------------------------------------

void SheetWindow::showSide(const bridge::Sheet &s) {
    if (m_sideFind && s.side_find) {
        m_sideFind->setPlaceholderText(s.side_find->hint);
        if (m_sideFind->text() != QString(s.side_find->text))
            m_sideFind->setText(s.side_find->text);
    }
    int n = 0;
    if (m_tabs) {
        const QSignalBlocker quiet(m_tabs);
        for (const bridge::Side &x : s.side) {
            m_tabs->setTabText(n, x.title);
            m_tabs->setTabIcon(n, x.icon.empty() ? QIcon() : look::named(x.icon));
            if (x.on) {
                m_tabs->setCurrentIndex(n);
                m_tabs->widget(n)->layout()->addWidget(m_inside);
                m_inside->show();
            }
            ++n;
        }
    }
    if (m_pages) {
        const QSignalBlocker quiet(m_pages);
        while (m_pages->count() > int(s.side.size))
            delete m_pages->takeItem(m_pages->count() - 1);
        for (const bridge::Side &x : s.side) {
            QListWidgetItem *i = m_pages->item(n);
            if (!i)
                i = new QListWidgetItem(m_pages);
            i->setText(signs(x));
            i->setIcon(x.icon.empty() ? QIcon() : look::named(x.icon, look::colour(x.colour)));
            i->setToolTip(x.tip);
            i->setSizeHint(QSize(0, ui::icon() + 2 * ui::unit()));
            QFont f = m_pages->font();
            f.setBold(x.header);
            i->setFont(f);
            i->setFlags(x.header ? Qt::NoItemFlags : Qt::ItemIsEnabled | Qt::ItemIsSelectable);
            if (x.on)
                m_pages->setCurrentRow(n);
            ++n;
        }
    }
    if (m_tree)
        showTree(s.side);
}

void SheetWindow::showTree(const bridge::List<bridge::Side> &all) {
    const QSignalBlocker quiet(m_tree);
    QStringList lines;
    for (const bridge::Side &x : all)
        lines << QString::number(x.depth) + (x.fold == bridge::Fold::None ? QLatin1Char('-') : QLatin1Char('+')) + x.title;
    // The items stay as long as there are the same lines.
    if (lines != m_treeNow) {
        QTreeWidgetItem *now = m_tree->currentItem();
        const QString group = now && isGroup(now) ? m_treeNow.value(now->data(0, Qt::UserRole).toInt()) : QString();
        const int top = m_tree->verticalScrollBar()->value();
        m_treeNow = lines;
        m_treeItems.clear();
        m_tree->clear();
        now = nullptr;
        // Those that what follows can be in.
        QList<QTreeWidgetItem *> in;
        for (const bridge::Side &x : all) {
            in.resize(qMin(in.size(), qsizetype(x.depth)));
            auto *i = in.isEmpty() ? new QTreeWidgetItem(m_tree) : new QTreeWidgetItem(in.last());
            in << i;
            if (!group.isEmpty() && lines[m_treeItems.size()] == group)
                now = i;
            i->setData(0, Qt::UserRole, int(m_treeItems.size()));
            m_treeItems << i;
            i->setText(0, x.title);
            i->setFlags(x.header ? Qt::NoItemFlags : x.fold == bridge::Fold::None ? Qt::ItemIsEnabled | Qt::ItemIsSelectable : Qt::ItemIsEnabled);
            i->setChildIndicatorPolicy(x.fold == bridge::Fold::None ? QTreeWidgetItem::DontShowIndicator : QTreeWidgetItem::ShowIndicator);
        }
        m_tree->setRootIsDecorated(all.size && !all.begin()->header);
        m_tree->doItemsLayout();
        m_tree->verticalScrollBar()->setValue(top);
        // A group that was folded with the keys.
        if (now)
            m_tree->setCurrentItem(now, 0, QItemSelectionModel::NoUpdate);
    }
    // Only a group that the user opens moves.
    const bool animated = m_tree->isAnimated();
    m_tree->setAnimated(false);
    bool connected = false, pinned = false;
    QTreeWidgetItem *on = nullptr;
    int n = 0;
    for (const bridge::Side &x : all) {
        QTreeWidgetItem *i = m_treeItems[n++];
        i->setIcon(0, look::named(x.icon, look::colour(x.colour)));
        i->setToolTip(0, x.tip);
        i->setIcon(1, x.sign.empty() ? QIcon() : look::button(x.sign));
        i->setToolTip(1, x.sign.empty() ? QString() : word::CONNECTED);
        i->setIcon(2, x.pinned ? QIcon::fromTheme(QStringLiteral("window-pin")) : QIcon());
        i->setToolTip(2, x.pinned ? word::PINNED_TO_MENU : QString());
        connected = connected || !x.sign.empty();
        pinned = pinned || x.pinned;
        // Not what the user folded in a list that a search shows whole.
        if (i->data(1, Qt::UserRole) != int(x.fold)) {
            i->setData(1, Qt::UserRole, int(x.fold));
            i->setExpanded(x.fold == bridge::Fold::Open);
        }
        if (x.on)
            on = i;
    }
    m_tree->setAnimated(animated);
    m_tree->setColumnHidden(1, !connected);
    m_tree->setColumnHidden(2, !pinned);
    // The keys can be on a group while another line is the one that is shown.
    if (!m_tree->currentItem() || !isGroup(m_tree->currentItem()))
        m_tree->setCurrentItem(on);
    else if (on)
        on->setSelected(true);
}

void SheetWindow::showTexts(const bridge::Sheet &s) {
    const bool named = m_stand == bridge::Stand::Reader && !s.heading.empty();
    m_heading->setTextFormat(named ? Qt::RichText : Qt::PlainText);
    m_heading->setText(named ? QStringLiteral("<b>%1</b> — %2").arg(QString(s.heading).toHtmlEscaped(), QString(s.status).toHtmlEscaped()) : QString(s.heading));
    m_heading->setVisible(!s.heading.empty());
    m_heading->setToolTip(s.info);
    if (s.find && !m_find) {
        m_find = searchField(bridge::user_find, m_stand == bridge::Stand::Palette);
        m_body->insertWidget(m_body->indexOf(m_scroll), m_find);
    }
    if (m_find)
        m_find->setVisible(s.find);
    if (s.find) {
        m_find->setPlaceholderText(s.find->hint);
        if (m_find->text() != QString(s.find->text))
            m_find->setText(s.find->text);
    }

    QPixmap picture;
    if (!s.picture.empty()) {
        // As large as the window; a small one keeps its size.
        QImageReader r{QString(s.picture)};
        r.setAutoTransform(true);
        const QSize room(qRound(s.width) - 4 * ui::unit(), qRound(s.height ? s.height : s.width) - 12 * ui::unit());
        if (r.size().width() > room.width() || r.size().height() > room.height())
            r.setScaledSize(r.size().scaled(room, Qt::KeepAspectRatio));
        picture = QPixmap::fromImageReader(&r);
    } else if (!s.icon.empty()) {
        const int size = style()->pixelMetric(QStyle::PM_MessageBoxIconSize, nullptr, this);
        picture = (m_stand == bridge::Stand::About ? windowIcon() : look::button(s.icon)).pixmap(size);
    }
    m_icon->setPixmap(picture);
    m_icon->setVisible(!picture.isNull());

    // A long text of a file has the room of the window; what is said stands beside its picture.
    const bool page = s.text.there() && (s.mono || m_stand == bridge::Stand::Reader);
    if (page && !m_page) {
        m_page = new QPlainTextEdit(this);
        m_page->setReadOnly(true);
        m_page->setAccessibleName(s.title);
        if (named)
            m_page->setFrameShape(QFrame::NoFrame);
        m_body->insertWidget(m_body->indexOf(m_scroll), m_page, 1);
    }
    if (m_page) {
        m_page->setVisible(page);
        m_page->setFont(s.mono ? QFontDatabase::systemFont(QFontDatabase::FixedFont) : font());
        if (m_page->toPlainText() != QString(s.text))
            m_page->setPlainText(s.text);
    }
    if (m_log) {
        m_none->setText(s.empty);
        m_none->setVisible(!s.empty.empty());
    } else if (!s.table && !s.empty.empty()) {
        showNone(s);
    } else if (m_none) {
        m_none->hide();
        m_noneSign->hide();
    }
    m_text->setText(s.text);
    m_text->setVisible(!page && !m_log && !s.text.empty());

    m_status->setText(s.status);
    // What is said about the fields has its place from the start.
    m_status->setVisible(!named && !s.bad && (!s.status.empty() || (m_stand == bridge::Stand::Question && s.form == bridge::Form::Fields && !m_page)));
    ui::showProblem(m_problem, s.bad ? QString(s.status) : QString());
    m_busy->setVisible(s.busy);
}

// In the middle of the window: there is nothing yet, or nothing that can be shown.
void SheetWindow::showNone(const bridge::Sheet &s) {
    if (!m_none) {
        m_noneSign = new QLabel(this);
        m_body->insertWidget(m_body->indexOf(m_scroll), m_noneSign, 1, Qt::AlignHCenter | Qt::AlignBottom);
        m_none = ui::empty({}, this);
        m_body->insertWidget(m_body->indexOf(m_scroll), m_none, 1);
    }
    const bool sign = !s.icon.empty();
    const QString text = QString(s.empty).toHtmlEscaped();
    m_none->setTextFormat(sign ? Qt::RichText : Qt::PlainText);
    m_none->setForegroundRole(sign ? QPalette::WindowText : QPalette::PlaceholderText);
    m_none->setAlignment(Qt::AlignHCenter | (sign ? Qt::AlignTop : Qt::AlignVCenter));
    m_none->setMargin(sign ? 0 : 4 * ui::unit());
    m_none->setText(sign ? QStringLiteral("<b>%1</b><br>%2").arg(text.section(QLatin1Char('\n'), 0, 0), text.section(QLatin1Char('\n'), 1)) : QString(s.empty));
    m_none->show();
    if (sign)
        m_noneSign->setPixmap(look::named(s.icon).pixmap(4 * ui::icon()));
    m_noneSign->setVisible(sign);
}

bool SheetWindow::showRows(const bridge::List<bridge::Row> &rows, QList<FormRow *> *mine, QWidget *in, const bridge::Sheet &s, bridge::Form form) {
    QList<FormRow *> left = *mine, now;
    bool other = left.size() != qsizetype(rows.size), headed = false;
    for (const bridge::Row &r : rows) {
        const bool first = !headed || (s.halves && now.size() < 2);
        const QByteArray key = FormRow::key(r, first);
        FormRow *row = nullptr;
        for (int i = 0; i < left.size() && !row; ++i)
            if (left[i]->key() == key) {
                other = other || i > 0;
                row = left.takeAt(i);
            }
        if (row)
            row->show(r);
        else {
            other = true;
            row = new FormRow(m_id, r, form, first, s.resets, in);
        }
        headed = headed || r.kind == bridge::RowKind::Heading;
        now << row;
    }
    // Not at once: one of them may be the one that told what changed all this.
    for (FormRow *r : left)
        r->leave();
    *mine = now;
    return other;
}

void SheetWindow::placeRows(const bridge::Sheet &s) {
    // The rows stay, in other places.
    delete m_form->layout();
    if (s.form == bridge::Form::Rows) {
        auto *grid = new QGridLayout(m_form);
        grid->setContentsMargins(0, 0, 0, 0);
        grid->setHorizontalSpacing((s.side.there() ? 2 : 4) * ui::unit());
        const int columns = s.halves ? 2 : 1;
        for (int c = 0; c < columns; ++c)
            grid->setColumnStretch(c, 1);
        int at = 0;
        for (FormRow *r : std::as_const(m_rows)) {
            if (r->title())
                grid->addWidget(r->title(), at++, 0);
            grid->addWidget(r, at / columns, at % columns, r->fills() ? Qt::Alignment() : Qt::AlignTop);
            if (r->fills())
                grid->setRowStretch(at / columns, 8);
            ++at;
        }
        // What is too little for the window stands at its top.
        if (!s.halves || !m_rows.value(0) || !m_rows[0]->fills())
            grid->setRowStretch(grid->rowCount(), 1);
        return;
    }
    auto *all = new QVBoxLayout(m_form);
    all->setContentsMargins(0, 0, 0, 0);
    QBoxLayout *in = all;
    // Rows that follow each other share their columns.
    QFormLayout *fields = nullptr;
    QGridLayout *cells = nullptr;
    for (FormRow *r : std::as_const(m_rows)) {
        if (QGroupBox *box = r->box()) {
            all->addWidget(r);
            delete box->layout();
            in = new QVBoxLayout(box);
            fields = nullptr;
            cells = nullptr;
        } else if (r->cells().isEmpty()) {
            if (!fields) {
                fields = new QFormLayout();
                fields->setFieldGrowthPolicy(s.table ? QFormLayout::FieldsStayAtSizeHint : QFormLayout::AllNonFixedFieldsGrow);
                in->addLayout(fields);
                cells = nullptr;
            }
            if (r->title())
                fields->addRow(r->title(), r);
            else if (r->isField() && fields->rowCount())
                fields->addRow(QString(), r);
            else
                fields->addRow(r);
        } else {
            if (!cells) {
                cells = new QGridLayout();
                in->addLayout(cells);
                fields = nullptr;
            }
            const int row = cells->rowCount();
            int column = 0;
            for (QWidget *w : r->cells()) {
                cells->addWidget(w, row, column, column == 0 ? Qt::Alignment() : column == 4 ? Qt::AlignLeft | Qt::AlignVCenter : Qt::AlignCenter);
                ++column;
            }
        }
    }
    all->addStretch(1);
}

void SheetWindow::showTable(const bridge::Sheet &s) {
    if (m_log)
        m_log->setList(s.lines);
    if (!s.table) {
        if (m_table)
            m_table->hide();
        return;
    }
    if (!m_table) {
        m_table = new QTreeView(this);
        m_lines = new RowsModel(RowsModel::Of::Lines, m_table);
        m_table->setModel(m_lines);
        m_table->setRootIsDecorated(false);
        m_table->setItemsExpandable(false);
        m_table->setAllColumnsShowFocus(true);
        m_table->setTextElideMode(m_stand == bridge::Stand::Palette ? Qt::ElideRight : Qt::ElideMiddle);
        RowDelegate::selects(m_table);
        m_table->setAccessibleName(s.title);
        m_delegate = new RowDelegate(m_table);
        m_table->setItemDelegate(m_delegate);
        m_table->header()->setSectionsMovable(false);
        m_table->viewport()->installEventFilter(this);
        m_body->insertWidget(m_body->indexOf(m_scroll) + 1, m_table, 1);
    }
    m_table->show();
    m_table->setHeaderHidden(!s.heads);
    m_table->header()->setMinimumSectionSize(s.heads ? -1 : 0);
    // A line can have more below its name.
    const bool tall = s.line_height > 26 && s.columns.size > 1;
    m_table->setUniformRowHeights(!tall);
    m_table->setIconSize(tall || m_stand == bridge::Stand::Palette ? QSize(ui::icon(), ui::icon()) : QSize(ui::icon() - 4, ui::icon() - 4));
    m_table->setAlternatingRowColors(s.zebra);
    m_delegate->setHeight(m_stand == bridge::Stand::Task || m_stand == bridge::Stand::Palette ? ui::icon() + 8 : 0);
    m_lines->setColumns(s.columns);
    m_lines->setNone(s.empty);
    m_lines->setList(s.lines);
    if (m_stand == bridge::Stand::Reader)
        for (int i = 0; i < m_lines->rowCount(); ++i)
            m_table->setFirstColumnSpanned(i, {}, m_lines->row(i).header);
    m_widths.clear();
    for (const bridge::Column &c : s.columns)
        m_widths << c.width;
    arrangeColumns();
    if (std::exchange(m_scrollTick, s.scroll_tick) != s.scroll_tick)
        m_table->scrollTo(m_lines->index(s.scroll_line, 0));
}

// Those without a part of the width get what their texts need, the others share the rest.
void SheetWindow::arrangeColumns() {
    QList<int> now;
    float all = 0;
    int room = m_table->viewport()->width();
    for (int i = 0; i < m_widths.size(); ++i) {
        const int need = m_widths[i] > 0 ? 0 : qMax(m_table->header()->minimumSectionSize(), qMax(m_table->header()->sectionSizeHint(i), static_cast<QAbstractItemView *>(m_table)->sizeHintForColumn(i)));
        now << need;
        room -= need;
        all += m_widths[i];
    }
    int left = room;
    for (int i = 0; i < now.size(); ++i)
        if (m_widths[i] > 0)
            left -= now[i] = int(room * m_widths[i] / all);
    for (int i = 0; i < now.size(); ++i) {
        if (m_widths[i] > 0 && left > 0)
            now[i] += left-- > 0;
        if (m_table->columnWidth(i) != now[i])
            m_table->setColumnWidth(i, now[i]);
    }
}

void SheetWindow::show(const bridge::List<bridge::Btn> &left, const bridge::List<bridge::Btn> &right, QBoxLayout *in, QStringList *now) {
    const QStringList ids = idsOf(left, right);
    if (ids != *now) {
        *now = ids;
        while (QLayoutItem *i = in->takeAt(0)) {
            if (i->widget())
                i->widget()->deleteLater();
            delete i;
        }
        for (qsizetype i = 0; i < ids.size(); ++i) {
            // What closes the window is the last one at the right.
            const QString id = i <= qsizetype(left.size) ? ids[i] : ids[ids.size() - (i - left.size)];
            if (i == qsizetype(left.size)) {
                // Those of the side share its width.
                if (in != m_sideButtons)
                    in->addStretch(1);
                continue;
            }
            auto *b = new Button(this);
            b->setAutoDefault(m_stand == bridge::Stand::Reader && i < qsizetype(left.size));
            b->setProperty("id", id.toUtf8());
            Button::tells(b, [](const QByteArray &id, bridge::At at) { bridge::user_button(id, at); });
            in->addWidget(b);
        }
    }
    const auto set = [in](const bridge::Btn &x) {
        for (int i = 0; i < in->count(); ++i)
            if (auto *b = qobject_cast<QPushButton *>(in->itemAt(i)->widget()); b && b->property("id").toByteArray() == x.id.bytes()) {
                Button::set(b, x);
                // The one of a task window says only what it does there.
                if (QString(x.id) != QLatin1String("go"))
                    likeOthers(b);
                b->setDefault(x.kind != bridge::BtnKind::Plain);
            }
    };
    for (const bridge::Btn &x : left)
        set(x);
    for (const bridge::Btn &x : right)
        set(x);
}

void SheetWindow::giveFocus(const bridge::Sheet &s) {
    if (std::exchange(m_focusTick, s.focus_tick) == s.focus_tick)
        return;
    const QByteArray id = s.focus.bytes();
    if (id == "find" && m_find) {
        m_find->setFocus();
        m_find->selectAll();
    } else if (id == "side" && m_sideFind) {
        m_sideFind->setFocus();
    } else if (id.isEmpty()) {
        raise();
        activateWindow();
    }
    for (int i = 0; i < m_rows.size(); ++i)
        if (!id.isEmpty() && m_rows[i]->id() == id)
            m_rows[i]->giveFocus(s.rows[i].part);
    for (FormRow *r : std::as_const(m_below))
        if (!id.isEmpty() && r->id() == id)
            r->giveFocus(0);
}

// ---- what the user does -------------------------------------------------------------------

bool SheetWindow::eventFilter(QObject *watched, QEvent *event) {
    if (!m_table || watched != m_table->viewport())
        return QDialog::eventFilter(watched, event);
    switch (event->type()) {
    case QEvent::Resize:
        arrangeColumns();
        break;
    case QEvent::MouseButtonPress:
    case QEvent::MouseButtonDblClick: {
        const auto *e = static_cast<QMouseEvent *>(event);
        const QModelIndex i = m_table->indexAt(e->position().toPoint());
        if (e->button() != Qt::LeftButton || !i.flags().testFlag(Qt::ItemIsEnabled))
            break;
        m_table->setFocus();
        QStyleOptionViewItem o;
        o.initFrom(m_table);
        o.rect = m_table->visualRect(i);
        o.features = QStyleOptionViewItem::HasCheckIndicator;
        const bool box = i.column() == 0 && i.data(Qt::CheckStateRole).isValid() && style()->subElementRect(QStyle::SE_ItemViewItemCheckIndicator, &o, m_table).contains(e->position().toPoint());
        if (box)
            bridge::user_line_check(i.row());
        else if (event->type() == QEvent::MouseButtonDblClick)
            bridge::user_line_open(i.row());
        else
            bridge::user_line(i.row(), isHeld(e, Qt::ControlModifier), isHeld(e, Qt::ShiftModifier));
        return true;
    }
    case QEvent::ContextMenu: {
        const QPoint pos = static_cast<QContextMenuEvent *>(event)->pos();
        const QModelIndex i = m_table->indexAt(pos);
        bridge::user_line_menu(i.flags().testFlag(Qt::ItemIsEnabled) ? i.row() : -1, MainWindow::at(m_table->viewport(), pos));
        return true;
    }
    default:
        break;
    }
    return QDialog::eventFilter(watched, event);
}

} // namespace

// ---- all of them --------------------------------------------------------------------------

void Sheets::show(const bridge::List<bridge::Sheet> &all) {
    QList<Open> gone = m_open, now;
    const auto open = [this, &now](auto *w) {
        now.append({{}, w, [w](const bridge::Sheet &s) { w->show(s); }});
        w->QDialog::show();
    };
    for (const bridge::Sheet &s : all) {
        const auto known = std::find_if(gone.begin(), gone.end(), [&s](const Open &o) { return o.id == s.id.bytes(); });
        if (known != gone.end()) {
            known->show(s);
            now << *known;
            gone.erase(known);
            continue;
        }
        QWidget *under = now.isEmpty() || s.beside ? m_main : now.last().window;
        if (onlyAsks(s))
            open(new QuestionBox(s, under));
        else
            open(new SheetWindow(s, under));
        now.last().id = s.id.bytes();
    }
    m_open = now;
    // The last one first: it may stand on another one of them.
    while (!gone.isEmpty()) {
        QDialog *w = gone.takeLast().window;
        w->hide();
        w->deleteLater();
    }
}
