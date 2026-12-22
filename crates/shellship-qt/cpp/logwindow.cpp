#include "logwindow.h"

#include <QClipboard>
#include <QDir>
#include <QFileDialog>
#include <QFontDatabase>
#include <QGuiApplication>
#include <QHBoxLayout>
#include <QLabel>
#include <QPlainTextEdit>
#include <QPointer>
#include <QPushButton>
#include <QScrollBar>
#include <QStackedLayout>
#include <QTabWidget>
#include <QTextBlock>
#include <QVBoxLayout>

#include "bridge.h"
#include "hub.h"
#include "messagebox.h"
#include "optionrow.h"

namespace {
constexpr QChar RowEnd(0x1e);
constexpr QChar FieldEnd(0x1f);
QPointer<LogWindow> shown;
} // namespace

void LogWindow::present(QWidget *parent) {
    if (!shown)
        shown = new LogWindow(parent);
    shown->show();
    shown->raise();
    shown->activateWindow();
}

LogWindow::LogWindow(QWidget *parent) : QDialog(parent) {
    setAttribute(Qt::WA_DeleteOnClose);
    setWindowTitle(tr("Log"));
    auto *l = new QVBoxLayout(this);
    m_tabs = new QTabWidget(this);
    l->addWidget(m_tabs, 1);
    const QString titles[2] = {tr("Transfers"), tr("Connections")};
    for (int i = 0; i < 2; ++i) {
        auto *page = new QWidget(m_tabs);
        auto *pl = new QVBoxLayout(page);
        auto *stack = new QStackedLayout();
        stack->setStackingMode(QStackedLayout::StackAll);
        pl->addLayout(stack, 1);
        m_note[i] = new QLabel(take(shellship_log_note(i)), page);
        m_note[i]->setAlignment(Qt::AlignCenter);
        m_note[i]->setWordWrap(true);
        m_note[i]->setMargin(24);
        m_note[i]->setForegroundRole(QPalette::PlaceholderText);
        m_note[i]->setAttribute(Qt::WA_TransparentForMouseEvents);
        m_text[i] = new QPlainTextEdit(page);
        m_text[i]->setReadOnly(true);
        m_text[i]->setFont(QFontDatabase::systemFont(QFontDatabase::FixedFont));
        m_text[i]->setMaximumBlockCount(10000);
        m_text[i]->setAccessibleName(titles[i]);
        stack->addWidget(m_text[i]);
        stack->addWidget(m_note[i]);
        stack->setCurrentWidget(m_note[i]);
        if (i == 1) {
            const QString row = take(shellship_option("log-level"));
            pl->addWidget(new OptionRow(row.split(FieldEnd), OptionRow::Settings, page));
        }
        m_tabs->addTab(page, titles[i]);
        fill(i);
        shellship_log_follow(i, true);
    }
    connect(Hub::instance(), &Hub::logChanged, this, &LogWindow::fill);

    auto *row = new QHBoxLayout();
    const auto button = [this, row](const char *icon, const QString &text, auto fn) {
        auto *b = new QPushButton(QIcon::fromTheme(QString::fromLatin1(icon)), text, this);
        b->setAutoDefault(false);
        connect(b, &QPushButton::clicked, this, fn);
        row->addWidget(b);
    };
    button("edit-copy", tr("Copy All"), [this] { QGuiApplication::clipboard()->setText(take(shellship_log_text(m_tabs->currentIndex()))); });
    button("document-save-as", tr("Save As…"), [this] { save(); });
    button("edit-clear-history", tr("Clear"), [this] { shellship_log_clear(m_tabs->currentIndex()); });
    row->addStretch(1);
    button("dialog-close", tr("Close"), [this] { close(); });
    l->addLayout(row);
    resize(860, 520);
}

LogWindow::~LogWindow() {
    shellship_log_follow(0, false);
    shellship_log_follow(1, false);
}

void LogWindow::fill(int which) {
    QPlainTextEdit *t = m_text[which];
    const bool empty = shellship_log_is_empty(which);
    m_note[which]->setVisible(empty);
    if (empty) {
        t->clear();
        return;
    }
    const QString lines = take(shellship_log_lines(which, m_last[which]));
    if (lines.isEmpty())
        return;
    QScrollBar *bar = t->verticalScrollBar();
    const bool atEnd = bar->value() >= bar->maximum() - 1;
    QTextCursor c(t->document());
    c.movePosition(QTextCursor::End);
    c.beginEditBlock();
    QTextCharFormat plain, error;
    error.setForeground(QColor(0xda, 0x44, 0x53));
    for (const QString &line : lines.split(RowEnd)) {
        m_last[which] = line.section(FieldEnd, 0, 0).toULongLong();
        if (!t->document()->isEmpty())
            c.insertBlock();
        c.insertText(line.section(FieldEnd, 2), line.section(FieldEnd, 1, 1) == QLatin1String("1") ? error : plain);
    }
    c.endEditBlock();
    if (atEnd)
        bar->setValue(bar->maximum());
}

void LogWindow::save() {
    const int which = m_tabs->currentIndex();
    const QString name = which == 1 ? QStringLiteral("shellship-connections.log") : QStringLiteral("shellship-transfers.log");
    const QString file = QFileDialog::getSaveFileName(this, tr("Save the Log"), QDir::home().filePath(name));
    if (file.isEmpty())
        return;
    const QString error = take(shellship_log_save(which, file.toUtf8().constData()));
    if (!error.isEmpty())
        MessageBox::warning(this, tr("The Log Was Not Saved"), error);
}
