#include "settingsdialog.h"

#include <QApplication>
#include <QCheckBox>
#include <QColorDialog>
#include <QComboBox>
#include <QCoreApplication>
#include <QDialogButtonBox>
#include <QDir>
#include <QFileDialog>
#include <QHBoxLayout>
#include <QHash>
#include <QLabel>
#include <QLineEdit>
#include <QListWidget>
#include <QMessageBox>
#include <QPainter>
#include <QPixmap>
#include <QPushButton>
#include <QScreen>
#include <QScrollArea>
#include <QScrollBar>
#include <QSignalBlocker>
#include <QSpinBox>
#include <QStackedWidget>
#include <QToolButton>
#include <QVBoxLayout>

#include <functional>

#include "bridge.h"
#include "hub.h"
#include "optionrow.h"
#include "style.h"

namespace {

constexpr QChar RowEnd(0x1e);
constexpr QChar FieldEnd(0x1f);

QByteArray u8(const QString &s) { return s.toUtf8(); }

QLabel *heading(const QString &text, QWidget *parent) {
    auto *l = new QLabel(text, parent);
    QFont f = l->font();
    f.setBold(true);
    l->setFont(f);
    l->setContentsMargins(0, 10, 0, 2);
    return l;
}

QLabel *note(const QString &text, QWidget *parent) {
    auto *l = new QLabel(text, parent);
    l->setWordWrap(true);
    l->setForegroundRole(QPalette::PlaceholderText);
    return l;
}

// A page in a scroll area: a small screen scrolls it instead of squashing it.
QScrollArea *scrolled(QWidget *content, QWidget *parent) {
    auto *a = new QScrollArea(parent);
    a->setFrameShape(QFrame::NoFrame);
    a->setWidgetResizable(true);
    a->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    a->setWidget(content);
    a->viewport()->setAutoFillBackground(false);
    content->setAutoFillBackground(false);
    return a;
}

} // namespace

SettingsDialog::SettingsDialog(QWidget *parent) : QDialog(parent) {
    setWindowTitle(tr("Settings"));
    auto *layout = new QVBoxLayout(this);
    auto *sides = new QHBoxLayout();
    layout->addLayout(sides, 1);

    auto *left = new QVBoxLayout();
    sides->addLayout(left);
    m_search = new QLineEdit(this);
    m_search->setPlaceholderText(tr("Search settings"));
    m_search->setClearButtonEnabled(true);
    m_search->addAction(QIcon::fromTheme(QStringLiteral("search")), QLineEdit::LeadingPosition);
    left->addWidget(m_search);
    m_list = new QListWidget(this);
    m_list->setIconSize(QSize(22, 22));
    m_list->setObjectName(QStringLiteral("settings-pages"));
    left->addWidget(m_list, 1);
    m_stack = new QStackedWidget(this);
    sides->addWidget(m_stack, 1);

    fillPages();
    const int wide = m_list->sizeHintForColumn(0) + 2 * m_list->frameWidth() + m_list->verticalScrollBar()->sizeHint().width() + 16;
    m_list->setFixedWidth(qMax(190, wide));
    m_search->setFixedWidth(m_list->width());

    auto *buttons = new QDialogButtonBox(QDialogButtonBox::Close, this);
    connect(buttons, &QDialogButtonBox::rejected, this, &QDialog::accept);
    // Return in a field confirms the field; it does not close the window.
    for (QAbstractButton *b : buttons->buttons())
        if (auto *p = qobject_cast<QPushButton *>(b))
            p->setAutoDefault(false);
    layout->addWidget(buttons);

    connect(m_list, &QListWidget::currentRowChanged, this, [this](int row) {
        if (row < 0)
            return;
        const QSignalBlocker block(m_search);
        m_search->clear();
        m_page = row;
        m_stack->setCurrentIndex(row);
    });
    connect(m_search, &QLineEdit::textChanged, this, &SettingsDialog::search);
    connect(Hub::instance(), &Hub::settingsChanged, this, &SettingsDialog::refresh);
    m_list->setCurrentRow(0);
    m_search->setFocus();
    const QSize screen = this->screen()->availableGeometry().size();
    resize(qMin(840, screen.width() * 9 / 10), qMin(620, screen.height() * 9 / 10));
}

void SettingsDialog::fillPages() {
    const QSignalBlocker block(m_list);
    m_list->clear();
    while (m_stack->count() > 0) {
        QWidget *w = m_stack->widget(0);
        m_stack->removeWidget(w);
        w->deleteLater();
    }
    for (const QString &line : take(shellship_option_pages()).split(RowEnd)) {
        const QStringList p = line.split(FieldEnd);
        const QString id = p.value(0);
        auto *item = new QListWidgetItem(QIcon::fromTheme(p.value(2)), p.value(1), m_list);
        item->setData(Qt::UserRole, id);
        item->setSizeHint(QSize(0, 32));
        if (id == QLatin1String("servers")) {
            m_stack->addWidget(serversPage());
            continue;
        }
        if (id == QLatin1String("columns")) {
            m_stack->addWidget(columnsPage());
            continue;
        }
        auto *content = new QWidget(m_stack);
        auto *l = new QVBoxLayout(content);
        addRows(l, take(shellship_options(u8(id).constData())), false);
        if (id == QLatin1String("toolbar")) {
            l->addWidget(heading(tr("Items"), content));
            auto *b = new QPushButton(QIcon::fromTheme(QStringLiteral("configure-toolbars")), tr("Customize Toolbar…"), content);
            b->setAutoDefault(false);
            l->addWidget(b, 0, Qt::AlignLeft);
            connect(b, &QPushButton::clicked, this, [this] {
                accept();
                emit customizeToolbar();
            });
        }
        if (id == QLatin1String("general")) {
            l->addWidget(heading(tr("All Settings"), content));
            auto *row = new QHBoxLayout();
            auto *out = new QPushButton(QIcon::fromTheme(QStringLiteral("document-export")), tr("Export…"), content);
            auto *in = new QPushButton(QIcon::fromTheme(QStringLiteral("document-import")), tr("Import…"), content);
            for (QPushButton *b : {out, in}) {
                b->setAutoDefault(false);
                row->addWidget(b);
            }
            row->addStretch(1);
            l->addLayout(row);
            l->addWidget(note(tr("The file has favorites and server options too. Passwords and keys are not in it."), content));
            connect(out, &QPushButton::clicked, this, &SettingsDialog::exportSettings);
            connect(in, &QPushButton::clicked, this, &SettingsDialog::importSettings);
        }
        l->addStretch(1);
        m_stack->addWidget(scrolled(content, m_stack));
    }
    m_found = new QWidget(m_stack);
    new QVBoxLayout(m_found);
    m_stack->addWidget(m_found);
}

OptionRow *SettingsDialog::addRow(QVBoxLayout *layout, const QStringList &row, const QString &server) {
    auto *w = new OptionRow(row, server, layout->parentWidget());
    connect(w, &OptionRow::serverChanged, this, &SettingsDialog::serverChanged);
    layout->addWidget(w);
    return w;
}

// Rows with a heading wherever the section changes; for search results it names the page too.
void SettingsDialog::addRows(QVBoxLayout *layout, const QString &rows, bool found) {
    QString last;
    for (const QString &line : rows.split(RowEnd, Qt::SkipEmptyParts)) {
        const QStringList r = line.split(FieldEnd);
        const QString section = found ? tr("%1 › %2").arg(r.value(OptionRow::PageTitle), r.value(OptionRow::Section)) : r.value(OptionRow::Section);
        if (section != last)
            layout->addWidget(heading(section, layout->parentWidget()));
        last = section;
        addRow(layout, r);
    }
}

void SettingsDialog::search() {
    const QString text = m_search->text().trimmed();
    if (text.isEmpty()) {
        m_list->setCurrentRow(m_page);
        return;
    }
    {
        const QSignalBlocker block(m_list);
        m_list->setCurrentRow(-1);
    }
    const QString rows = take(shellship_option_search(u8(text).constData()));
    const QStringList pages = take(shellship_option_search_pages(u8(text).constData())).split(RowEnd, Qt::SkipEmptyParts);
    delete m_found;
    auto *content = new QWidget(m_stack);
    auto *l = new QVBoxLayout(content);
    addRows(l, rows, true);
    if (!pages.isEmpty())
        l->addWidget(heading(tr("Pages"), content));
    for (int i = 0; i < m_list->count(); ++i) {
        const QListWidgetItem *item = m_list->item(i);
        if (!pages.contains(item->data(Qt::UserRole).toString()))
            continue;
        auto *b = new QPushButton(item->icon(), item->text(), content);
        b->setAutoDefault(false);
        l->addWidget(b, 0, Qt::AlignLeft);
        connect(b, &QPushButton::clicked, this, [this, i] { m_list->setCurrentRow(i); }, Qt::QueuedConnection);
    }
    if (rows.isEmpty() && pages.isEmpty())
        l->addWidget(note(tr("Nothing found for “%1”").arg(text), content));
    l->addStretch(1);
    m_found = scrolled(content, m_stack);
    m_stack->addWidget(m_found);
    m_stack->setCurrentWidget(m_found);
}

void SettingsDialog::refresh() {
    for (OptionRow *r : findChildren<OptionRow *>())
        r->reload();
}

// The options of one server; the rest follow the other pages.
QWidget *SettingsDialog::serversPage() {
    auto *content = new QWidget(m_stack);
    auto *l = new QVBoxLayout(content);
    const QStringList servers = take(shellship_option_servers()).split(RowEnd, Qt::SkipEmptyParts);
    if (servers.isEmpty()) {
        l->addWidget(note(tr("No servers yet. Hosts from ~/.ssh/config and servers among the favorites appear here."), content));
        l->addStretch(1);
        return scrolled(content, m_stack);
    }
    auto *chooser = new QComboBox(content);
    chooser->setObjectName(QStringLiteral("server"));
    chooser->addItems(servers);
    chooser->setMaxVisibleItems(20);
    auto *line = new QHBoxLayout();
    auto *label = new QLabel(tr("&Server:"), content);
    label->setBuddy(chooser);
    line->addWidget(label);
    line->addWidget(chooser, 1);
    l->addLayout(line);
    auto *rows = new QWidget(content);
    auto *rl = new QVBoxLayout(rows);
    rl->setContentsMargins(0, 8, 0, 0);
    l->addWidget(rows);
    l->addStretch(1);
    auto fill = [this, chooser, rows, rl] {
        qDeleteAll(rows->findChildren<OptionRow *>(QString(), Qt::FindDirectChildrenOnly));
        const QString server = chooser->currentText();
        for (const QString &r : take(shellship_server_options(u8(server).constData())).split(RowEnd, Qt::SkipEmptyParts))
            addRow(rl, r.split(FieldEnd), server);
    };
    fill();
    connect(chooser, &QComboBox::currentIndexChanged, content, fill);
    return scrolled(content, m_stack);
}

// Which columns, and in what order, for local folders and for servers.
QWidget *SettingsDialog::columnsPage() {
    auto *columns = new QWidget(m_stack);
    auto *cl = new QHBoxLayout(columns);
    for (const bool remote : {false, true}) {
        auto *bl = new QVBoxLayout();
        cl->addLayout(bl);
        bl->addWidget(heading(remote ? tr("On Servers") : tr("In Local Folders"), columns));
        auto *list = new QListWidget(columns);
        bl->addWidget(list);
        auto *moves = new QHBoxLayout();
        auto *upButton = new QPushButton(QIcon::fromTheme(QStringLiteral("go-up")), tr("Move Up"), columns);
        auto *downButton = new QPushButton(QIcon::fromTheme(QStringLiteral("go-down")), tr("Move Down"), columns);
        upButton->setAutoDefault(false);
        downButton->setAutoDefault(false);
        moves->addWidget(upButton);
        moves->addWidget(downButton);
        bl->addLayout(moves);
        auto fill = [list, remote](const QString &select) {
            const QSignalBlocker block(list);
            list->clear();
            for (const QString &line : take(shellship_columns(remote)).split(QLatin1Char('\n'), Qt::SkipEmptyParts)) {
                const QStringList f = line.split(QLatin1Char('\t'));
                if (f.size() < 3 || f[0] == QLatin1String("name"))
                    continue;
                auto *i = new QListWidgetItem(f[1], list);
                i->setData(Qt::UserRole, f[0]);
                i->setFlags(Qt::ItemIsEnabled | Qt::ItemIsSelectable | Qt::ItemIsUserCheckable);
                i->setCheckState(f[2] == QLatin1String("1") ? Qt::Checked : Qt::Unchecked);
                if (f[0] == select)
                    list->setCurrentItem(i);
            }
        };
        fill(QString());
        connect(list, &QListWidget::itemChanged, this, [this, remote](QListWidgetItem *i) {
            shellship_column_show(u8(i->data(Qt::UserRole).toString()).constData(), remote, i->checkState() == Qt::Checked);
            emit columnsChanged();
        });
        auto move = [this, list, remote, fill](int step) {
            const QListWidgetItem *i = list->currentItem();
            // Moves are among the shown columns.
            if (!i || i->checkState() != Qt::Checked)
                return;
            const QString id = i->data(Qt::UserRole).toString();
            shellship_column_move(u8(id).constData(), remote, step);
            fill(id);
            emit columnsChanged();
        };
        connect(upButton, &QPushButton::clicked, this, [move] { move(-1); });
        connect(downButton, &QPushButton::clicked, this, [move] { move(1); });
    }
    return columns;
}

void SettingsDialog::exportSettings() {
    const QString file = QFileDialog::getSaveFileName(this, tr("Export Settings"), QDir::home().filePath(QStringLiteral("shellship-settings.ini")), tr("ShellShip settings (*.ini)"));
    if (file.isEmpty())
        return;
    const QString error = take(shellship_settings_export(u8(file).constData()));
    if (!error.isEmpty())
        QMessageBox::warning(this, tr("Export Settings"), error);
}

void SettingsDialog::importSettings() {
    const QString file = QFileDialog::getOpenFileName(this, tr("Import Settings"), QDir::homePath(), tr("ShellShip settings (*.ini)"));
    if (file.isEmpty())
        return;
    QMessageBox ask(QMessageBox::Warning, tr("Import Settings"), tr("Replace all settings with those in “%1”?").arg(QFileInfo(file).fileName()), QMessageBox::Cancel, this);
    ask.setInformativeText(tr("The file also sets the editor and terminal commands, which are programs that ShellShip starts. Import only a file you trust. "
                              "The present settings are kept as settings.before-import.ini."));
    QPushButton *yes = ask.addButton(tr("Import"), QMessageBox::AcceptRole);
    ask.setDefaultButton(QMessageBox::Cancel);
    ask.exec();
    if (ask.clickedButton() != yes)
        return;
    const QString error = take(shellship_settings_import(u8(file).constData()));
    if (!error.isEmpty()) {
        QMessageBox::warning(this, tr("Import Settings"), error);
        return;
    }
    emit columnsChanged();
    fillPages();
    m_list->setCurrentRow(0);
}

void applyHighlight() {
    // Only the highlight roles are set: every other colour still resolves to
    // the desktop's palette, and with nothing chosen the palette is all the
    // desktop's (including later colour-scheme changes).
    QPalette p;
    const QColor c(take(shellship_setting("highlight")));
    if (c.isValid()) {
        const QColor text = c.lightnessF() > 0.6 ? QColor(Qt::black) : QColor(Qt::white);
        for (const auto group : {QPalette::Active, QPalette::Inactive}) {
            p.setColor(group, QPalette::Highlight, c);
            p.setColor(group, QPalette::HighlightedText, text);
            p.setColor(group, QPalette::Accent, c);
        }
        p.setColor(QPalette::Disabled, QPalette::Highlight, c.darker(140));
    }
    ShellShipStyle::setHighlight(c);
    QApplication::setPalette(p);
    // Menus and the menu bar have their own palettes from the desktop's
    // theme: the same highlight over their originals.
    static QHash<QByteArray, QPalette> original;
    for (const char *cls : {"QMenuBar", "QMenu"}) {
        if (!original.contains(cls))
            original.insert(cls, QApplication::palette(cls));
        QPalette q = original.value(cls);
        if (c.isValid()) {
            for (const auto group : {QPalette::Active, QPalette::Inactive}) {
                q.setColor(group, QPalette::Highlight, p.color(group, QPalette::Highlight));
                q.setColor(group, QPalette::HighlightedText, p.color(group, QPalette::HighlightedText));
            }
        }
        QApplication::setPalette(q, cls);
    }
}
