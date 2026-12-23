#include "commands.h"

#include <QClipboard>
#include <QFontDatabase>
#include <QGuiApplication>
#include <QHBoxLayout>
#include <QHeaderView>
#include <QIcon>
#include <QLabel>
#include <QPlainTextEdit>
#include <QPushButton>
#include <QScrollBar>
#include <QSignalBlocker>
#include <QTextCursor>
#include <QTreeWidget>
#include <QVBoxLayout>

#include "bridge.h"
#include "hub.h"
#include "layout.h"
#include "optionrow.h"

namespace {

constexpr QChar RowEnd(0x1e);
constexpr QChar FieldEnd(0x1f);

QByteArray u8(const QString &s) { return s.toUtf8(); }

} // namespace

// ---- the list -----------------------------------------------------------------------------

CommandList::CommandList(const char *list, QWidget *parent) : QWidget(parent), m_what(list) {
    const bool editors = qstrcmp(list, "editors") == 0;
    auto *l = new QVBoxLayout(this);
    l->setContentsMargins(0, 0, 0, 0);
    m_tree = new QTreeWidget(this);
    m_tree->setRootIsDecorated(false);
    m_tree->setAllColumnsShowFocus(true);
    m_tree->setMinimumHeight(6 * (ui::icon() + ui::unit()));
    QStringList titles{editors ? tr("File Types") : tr("Name"), tr("Command")};
    if (!editors)
        titles << tr("Shortcut");
    m_tree->setHeaderLabels(titles);
    m_tree->header()->setStretchLastSection(false);
    m_tree->header()->setSectionResizeMode(QHeaderView::ResizeToContents);
    m_tree->header()->setSectionResizeMode(1, QHeaderView::Stretch);
    m_tree->setAccessibleName(editors ? tr("Editors for file types") : tr("Your commands"));
    l->addWidget(m_tree, 1);

    auto *row = new QHBoxLayout();
    auto button = [this, row](const char *icon, const QString &text) {
        auto *b = ui::button(icon, text, this);
        row->addWidget(b);
        return b;
    };
    auto *add = button("list-add", tr("Add…"));
    m_edit = button("document-edit", tr("Edit…"));
    m_delete = button("edit-delete", tr("Delete"));
    m_up = button("go-up", tr("Move Up"));
    m_down = button("go-down", tr("Move Down"));
    row->addStretch(1);
    l->addLayout(row);

    connect(add, &QPushButton::clicked, this, [this] { edit(QString()); });
    connect(m_edit, &QPushButton::clicked, this, [this] { edit(current()); });
    connect(m_tree, &QTreeWidget::itemActivated, this, [this] { edit(current()); });
    connect(m_delete, &QPushButton::clicked, this, [this] { shellship_command_remove(m_what, u8(current()).constData()); });
    connect(m_up, &QPushButton::clicked, this, [this] { shellship_command_shift(m_what, u8(current()).constData(), -1); });
    connect(m_down, &QPushButton::clicked, this, [this] { shellship_command_shift(m_what, u8(current()).constData(), 1); });
    auto enable = [this] {
        const int at = m_tree->indexOfTopLevelItem(m_tree->currentItem());
        m_edit->setEnabled(at >= 0);
        m_delete->setEnabled(at >= 0);
        m_up->setEnabled(at > 0);
        m_down->setEnabled(at >= 0 && at < m_tree->topLevelItemCount() - 1);
    };
    connect(m_tree, &QTreeWidget::currentItemChanged, this, enable);
    connect(Hub::instance(), &Hub::settingsChanged, this, [this, enable](const QString &kind) {
        if (kind == QLatin1String("Commands")) {
            fill();
            enable();
        }
    });
    fill();
    enable();
}

QString CommandList::current() const {
    const QTreeWidgetItem *i = m_tree->currentItem();
    return i ? i->data(0, Qt::UserRole).toString() : QString();
}

void CommandList::fill() {
    const QString shown = current();
    const int at = m_tree->indexOfTopLevelItem(m_tree->currentItem());
    const QSignalBlocker block(m_tree);
    m_tree->clear();
    for (const QString &line : take(shellship_commands(m_what)).split(RowEnd, Qt::SkipEmptyParts)) {
        const QStringList f = line.split(FieldEnd);
        QStringList texts{f.value(1), f.value(2)};
        if (m_tree->columnCount() > 2)
            texts << f.value(3);
        auto *i = new QTreeWidgetItem(m_tree, texts);
        i->setData(0, Qt::UserRole, f.value(0));
        i->setToolTip(1, f.value(2));
        if (f.value(0) == shown)
            m_tree->setCurrentItem(i);
    }
    // After Delete, the next one.
    if (!m_tree->currentItem() && at >= 0)
        m_tree->setCurrentItem(m_tree->topLevelItem(qMin(at, m_tree->topLevelItemCount() - 1)));
}

void CommandList::edit(const QString &id) {
    auto *d = new CommandForm(m_what, id, this);
    d->setAttribute(Qt::WA_DeleteOnClose);
    d->open();
}

// ---- the form -----------------------------------------------------------------------------

CommandForm::CommandForm(const char *list, const QString &id, QWidget *parent) : QDialog(parent) {
    setWindowTitle(take(shellship_command_begin(list, u8(id).constData())));
    auto *l = new QVBoxLayout(this);
    m_message = ui::problem(this);
    auto *content = new QWidget(this);
    auto *rows = new QVBoxLayout(content);
    for (const QString &line : take(shellship_command_rows()).split(RowEnd, Qt::SkipEmptyParts)) {
        auto *row = new OptionRow(line.split(FieldEnd), OptionRow::Command, content);
        connect(row, &OptionRow::edited, this, [this] {
            m_message->hide();
            for (OptionRow *r : findChildren<OptionRow *>(QStringLiteral("example")))
                r->reload();
        });
        rows->addWidget(row);
    }
    rows->addStretch(1);
    l->addWidget(ui::scrolled(content, this), 1);
    l->addWidget(m_message);
    auto *buttons = ui::answer(this, tr("Save"), nullptr, "document-save");
    // It stays open when something is wrong.
    disconnect(buttons, &QDialogButtonBox::accepted, nullptr, nullptr);
    connect(buttons, &QDialogButtonBox::accepted, this, &CommandForm::save);
    l->addWidget(buttons);
    ui::size(this, "command");
}

void CommandForm::save() {
    const QString problem = take(shellship_command_save());
    if (problem.isEmpty()) {
        accept();
        return;
    }
    ui::showProblem(m_message, problem.section(FieldEnd, 1));
    for (OptionRow *r : findChildren<OptionRow *>(problem.section(FieldEnd, 0, 0)))
        r->control()->setFocus();
}

// ---- the output ---------------------------------------------------------------------------

namespace {
QHash<quint64, OutputWindow *> windows;
}

void OutputWindow::event(int kind, quint64 number, const QString &text, QWidget *parent) {
    if (kind == SHELLSHIP_EVENT_OUTPUT_OPENS) {
        windows.insert(number, new OutputWindow(number, text, parent));
        windows[number]->show();
    } else if (OutputWindow *w = windows.value(number)) {
        if (kind == SHELLSHIP_EVENT_OUTPUT)
            w->add(text);
        else
            w->finished(text);
    }
}

OutputWindow::OutputWindow(quint64 number, const QString &title, QWidget *parent) : QDialog(parent), m_number(number) {
    setAttribute(Qt::WA_DeleteOnClose);
    setWindowTitle(title);
    auto *l = new QVBoxLayout(this);
    m_text = new QPlainTextEdit(this);
    m_text->setReadOnly(true);
    m_text->setFont(QFontDatabase::systemFont(QFontDatabase::FixedFont));
    m_text->setMaximumBlockCount(50000);
    m_text->setAccessibleName(tr("Output"));
    l->addWidget(m_text, 1);
    auto *row = new QHBoxLayout();
    m_status = new QLabel(tr("Running…"), this);
    m_status->setWordWrap(true);
    auto *copy = ui::button("edit-copy", tr("Copy All"), this);
    row->addWidget(copy);
    row->addWidget(m_status, 1);
    m_stop = ui::button("process-stop", tr("Stop"), this);
    row->addWidget(m_stop);
    l->addLayout(row);
    connect(copy, &QPushButton::clicked, this, [this] { QGuiApplication::clipboard()->setText(m_text->toPlainText()); });
    connect(m_stop, &QPushButton::clicked, this, [this] {
        if (!m_running) {
            close();
            return;
        }
        m_stop->setEnabled(false);
        shellship_command_stop(m_number);
    });
    connect(this, &QObject::destroyed, [number] { windows.remove(number); });
    ui::size(this, "output");
}

// Also the close button of the window: nobody can stop the command once it is gone.
void OutputWindow::reject() {
    if (m_running)
        shellship_command_stop(m_number);
    QDialog::reject();
}

void OutputWindow::add(const QString &text) {
    QScrollBar *bar = m_text->verticalScrollBar();
    const bool atEnd = bar->value() >= bar->maximum() - 1;
    QTextCursor c(m_text->document());
    c.movePosition(QTextCursor::End);
    c.insertText(text);
    if (atEnd)
        bar->setValue(bar->maximum());
}

void OutputWindow::finished(const QString &how) {
    m_running = false;
    m_status->setText(how);
    m_stop->setText(tr("Close"));
    m_stop->setIcon(QIcon::fromTheme(QStringLiteral("dialog-close")));
    m_stop->setEnabled(true);
}
