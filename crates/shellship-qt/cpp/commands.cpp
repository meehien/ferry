#include "commands.h"

#include <QClipboard>
#include <QEvent>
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
    auto *about = new QLabel(editors ? tr("The first one that fits a file is used in place of the editor above")
                                     : tr("They are in the menu Tools › Commands, for the files that are selected"), this);
    about->setWordWrap(true);
    about->setForegroundRole(QPalette::PlaceholderText);
    l->addWidget(about);
    m_tree = new QTreeWidget(this);
    m_tree->setRootIsDecorated(false);
    m_tree->setAllColumnsShowFocus(true);
    m_tree->setMinimumHeight(140);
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
        auto *b = new QPushButton(QIcon::fromTheme(QString::fromLatin1(icon)), text, this);
        b->setAutoDefault(false);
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
    m_message = new QLabel(this);
    m_message->setWordWrap(true);
    m_message->hide();
    QPalette p = m_message->palette();
    p.setColor(QPalette::WindowText, QColor(0xda, 0x44, 0x53));
    m_message->setPalette(p);
    for (const QString &line : take(shellship_command_rows()).split(RowEnd, Qt::SkipEmptyParts)) {
        auto *row = new OptionRow(line.split(FieldEnd), OptionRow::Command, this);
        connect(row, &OptionRow::edited, this, [this] {
            m_message->hide();
            for (OptionRow *r : findChildren<OptionRow *>(QStringLiteral("example")))
                r->reload();
        });
        l->addWidget(row);
    }
    l->addStretch(1);
    l->addWidget(m_message);
    auto *row = new QHBoxLayout();
    auto *cancel = new QPushButton(QIcon::fromTheme(QStringLiteral("dialog-cancel")), tr("Cancel"), this);
    auto *save = new QPushButton(QIcon::fromTheme(QStringLiteral("document-save")), tr("Save"), this);
    cancel->setAutoDefault(false);
    save->setDefault(true);
    row->addStretch(1);
    row->addWidget(cancel);
    row->addWidget(save);
    l->addLayout(row);
    connect(cancel, &QPushButton::clicked, this, &QDialog::reject);
    connect(save, &QPushButton::clicked, this, &CommandForm::save);
    resize(680, l->totalHeightForWidth(680));
}

// Qt does not give a window more height when its texts need more lines.
bool CommandForm::event(QEvent *e) {
    const bool done = QDialog::event(e);
    if ((e->type() == QEvent::LayoutRequest || e->type() == QEvent::Resize) && layout())
        setMinimumHeight(layout()->totalHeightForWidth(width()));
    return done;
}

void CommandForm::save() {
    const QString problem = take(shellship_command_save());
    if (problem.isEmpty()) {
        accept();
        return;
    }
    m_message->setText(problem.section(FieldEnd, 1));
    m_message->show();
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
    row->addWidget(m_status, 1);
    auto *copy = new QPushButton(QIcon::fromTheme(QStringLiteral("edit-copy")), tr("Copy All"), this);
    copy->setAutoDefault(false);
    row->addWidget(copy);
    m_stop = new QPushButton(QIcon::fromTheme(QStringLiteral("process-stop")), tr("Stop"), this);
    m_stop->setAutoDefault(false);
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
    resize(760, 480);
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
