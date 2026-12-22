#include "connectionwindow.h"

#include <QDir>
#include <QFileDialog>
#include <QHBoxLayout>
#include <QHeaderView>
#include <QLabel>
#include <QLineEdit>
#include <QMenu>
#include <QMessageBox>
#include <QPushButton>
#include <QScreen>
#include <QScrollArea>
#include <QShortcut>
#include <QSignalBlocker>
#include <QSplitter>
#include <QTreeWidget>
#include <QVBoxLayout>

#include "bridge.h"
#include "filemodel.h"
#include "optionrow.h"

namespace {

constexpr QChar RowEnd(0x1e);
constexpr QChar FieldEnd(0x1f);
constexpr int LabelRole = Qt::UserRole + 1;

QByteArray u8(const QString &s) { return s.toUtf8(); }

QLabel *heading(const QString &text, QWidget *parent) {
    auto *l = new QLabel(text, parent);
    QFont f = l->font();
    f.setBold(true);
    l->setFont(f);
    return l;
}

// Label, title, changed, unsaved, saved.
QStringList state() { return take(shellship_site_state()).split(FieldEnd); }

} // namespace

ConnectionWindow::ConnectionWindow(const QString &label, QWidget *parent) : QDialog(parent) {
    setWindowTitle(tr("Connect to Server"));
    auto *layout = new QVBoxLayout(this);
    auto *sides = new QSplitter(Qt::Horizontal, this);
    sides->setChildrenCollapsible(false);
    sides->addWidget(listSide());
    sides->addWidget(formSide());
    sides->setStretchFactor(1, 1);
    sides->setSizes({250, 650});
    layout->addWidget(sides);
    connect(new QShortcut(QKeySequence::Save, this), &QShortcut::activated, this, &ConnectionWindow::save);
    const QSize screen = this->screen()->availableGeometry().size();
    resize(qMin(920, screen.width() * 9 / 10), qMin(680, screen.height() * 9 / 10));

    shellship_site_begin(u8(label).constData());
    fillList();
    fillForm();
    focusRow(QStringLiteral("host"));
}

QWidget *ConnectionWindow::listSide() {
    auto *side = new QWidget(this);
    auto *l = new QVBoxLayout(side);
    l->setContentsMargins(0, 0, 4, 0);
    m_search = new QLineEdit(side);
    m_search->setPlaceholderText(tr("Search connections"));
    m_search->setClearButtonEnabled(true);
    m_search->addAction(QIcon::fromTheme(QStringLiteral("search")), QLineEdit::LeadingPosition);
    connect(m_search, &QLineEdit::textChanged, this, &ConnectionWindow::fillList);
    l->addWidget(m_search);

    m_list = new QTreeWidget(side);
    m_list->setHeaderHidden(true);
    m_list->setColumnCount(3);
    m_list->header()->setStretchLastSection(false);
    m_list->header()->setMinimumSectionSize(20);
    m_list->header()->setSectionResizeMode(0, QHeaderView::Stretch);
    for (const int c : {1, 2}) {
        m_list->header()->setSectionResizeMode(c, QHeaderView::Fixed);
        m_list->setColumnWidth(c, 26);
    }
    m_list->setRootIsDecorated(false);
    m_list->setIndentation(0);
    m_list->setAllColumnsShowFocus(true);
    m_list->setIconSize(QSize(22, 22));
    m_list->setAccessibleName(tr("Connections"));
    connect(m_list, &QTreeWidget::currentItemChanged, this, [this](QTreeWidgetItem *now) {
        const QString label = now ? now->data(0, LabelRole).toString() : QString();
        if (label.isEmpty())
            return;
        shellship_site_show(u8(label).constData());
        fillForm();
    });
    connect(m_list, &QTreeWidget::itemActivated, this, [this](QTreeWidgetItem *i) {
        if (!i->data(0, LabelRole).toString().isEmpty())
            connectNow();
    });
    l->addWidget(m_list, 1);

    auto *row = new QHBoxLayout();
    auto *add = new QPushButton(QIcon::fromTheme(QStringLiteral("list-add")), tr("New"), side);
    connect(add, &QPushButton::clicked, this, [this] { showSite(QString()); });
    auto *import = new QPushButton(QIcon::fromTheme(QStringLiteral("document-import")), tr("Import"), side);
    auto *menu = new QMenu(import);
    connect(menu->addAction(tr("From a File of WinSCP, PuTTY or FileZilla…")), &QAction::triggered, this, [this] { importFrom(false); });
    connect(menu->addAction(tr("From PuTTY’s Sessions Folder…")), &QAction::triggered, this, [this] { importFrom(true); });
    import->setMenu(menu);
    for (QPushButton *b : {add, import}) {
        b->setAutoDefault(false);
        row->addWidget(b);
    }
    l->addLayout(row);
    return side;
}

QWidget *ConnectionWindow::formSide() {
    auto *side = new QWidget(this);
    auto *l = new QVBoxLayout(side);
    l->setContentsMargins(4, 0, 0, 0);
    m_title = heading(QString(), side);
    QFont f = m_title->font();
    f.setPointSizeF(f.pointSizeF() * 1.25);
    m_title->setFont(f);
    // A name is not a program for the label.
    m_title->setTextFormat(Qt::PlainText);
    l->addWidget(m_title);
    m_form = new QScrollArea(side);
    m_form->setFrameShape(QFrame::NoFrame);
    m_form->setWidgetResizable(true);
    m_form->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    m_form->viewport()->setAutoFillBackground(false);
    l->addWidget(m_form, 1);
    m_message = new QLabel(side);
    m_message->setWordWrap(true);
    m_message->setTextFormat(Qt::PlainText);
    m_message->hide();
    l->addWidget(m_message);

    auto *row = new QHBoxLayout();
    m_delete = new QPushButton(QIcon::fromTheme(QStringLiteral("edit-delete")), tr("Delete"), side);
    auto *copy = new QPushButton(QIcon::fromTheme(QStringLiteral("edit-copy")), tr("Duplicate"), side);
    m_save = new QPushButton(QIcon::fromTheme(QStringLiteral("document-save")), tr("Save"), side);
    auto *close = new QPushButton(QIcon::fromTheme(QStringLiteral("dialog-close")), tr("Close"), side);
    auto *go = new QPushButton(QIcon::fromTheme(QStringLiteral("network-connect")), tr("Connect"), side);
    for (QPushButton *b : {m_delete, copy, m_save, close})
        b->setAutoDefault(false);
    go->setDefault(true);
    row->addWidget(m_delete);
    row->addWidget(copy);
    row->addStretch(1);
    row->addWidget(m_save);
    row->addWidget(close);
    row->addWidget(go);
    l->addLayout(row);
    connect(m_delete, &QPushButton::clicked, this, &ConnectionWindow::remove);
    connect(copy, &QPushButton::clicked, this, [this] {
        shellship_site_duplicate();
        fillList();
        fillForm();
        focusRow(QStringLiteral("host"));
    });
    connect(m_save, &QPushButton::clicked, this, &ConnectionWindow::save);
    connect(close, &QPushButton::clicked, this, &ConnectionWindow::reject);
    connect(go, &QPushButton::clicked, this, &ConnectionWindow::connectNow);
    return side;
}

// The list, with the connection of the form selected.
void ConnectionWindow::fillList() {
    const QSignalBlocker block(m_list);
    m_list->clear();
    const QString shown = state().value(0);
    QString group;
    const QStringList sites = take(shellship_sites(u8(m_search->text()).constData())).split(RowEnd, Qt::SkipEmptyParts);
    for (const QString &line : sites) {
        const QStringList s = line.split(FieldEnd);
        const QString label = s.value(0), title = s.value(1), name = s.value(2);
        if (name != group) {
            auto *h = new QTreeWidgetItem(m_list, {name});
            // A click leaves the selection where it is.
            h->setFlags(Qt::NoItemFlags);
            h->setForeground(0, palette().text());
            QFont f = h->font(0);
            f.setBold(true);
            h->setFont(0, f);
            group = name;
        }
        auto *i = new QTreeWidgetItem(m_list, {title == label ? label : title + QLatin1Char('\n') + label});
        i->setIcon(0, QIcon::fromTheme(QStringLiteral("network-server")));
        i->setData(0, LabelRole, label);
        if (!s.value(4).isEmpty())
            i->setToolTip(0, QStringLiteral("<p>%1</p>").arg(s.value(4).toHtmlEscaped()));
        if (!s.value(3).isEmpty())
            i->setIcon(1, FileModel::tagDots({s.value(3)}));
        if (s.value(5) == QLatin1String("1")) {
            i->setIcon(2, QIcon::fromTheme(QStringLiteral("network-connect")));
            i->setToolTip(2, tr("Connected"));
        }
        if (label == shown)
            m_list->setCurrentItem(i);
    }
    if (sites.isEmpty()) {
        auto *i = new QTreeWidgetItem(m_list, {m_search->text().trimmed().isEmpty() ? tr("No connections yet") : tr("Nothing found")});
        i->setFlags(Qt::NoItemFlags);
    }
}

void ConnectionWindow::fillForm() {
    auto *content = new QWidget(m_form);
    auto *l = new QVBoxLayout(content);
    l->setSpacing(0);
    QString last;
    for (const QString &line : take(shellship_site_rows()).split(RowEnd, Qt::SkipEmptyParts)) {
        const QStringList r = line.split(FieldEnd);
        const QString section = r.value(OptionRow::Section);
        if (section != last) {
            QLabel *h = heading(section, content);
            h->setContentsMargins(0, last.isEmpty() ? 4 : 16, 0, 2);
            l->addWidget(h);
        }
        last = section;
        auto *row = new OptionRow(r, OptionRow::Connection, content);
        connect(row, &OptionRow::edited, this, [this] {
            m_message->hide();
            showState();
        });
        l->addWidget(row);
    }
    l->addStretch(1);
    m_form->setWidget(content);
    content->setAutoFillBackground(false);
    m_message->hide();
    showState();
}

// Title and buttons.
void ConnectionWindow::showState() {
    const QStringList s = state();
    m_title->setText(s.value(1));
    m_save->setEnabled(s.value(2) == QLatin1String("1"));
    m_delete->setEnabled(s.value(4) == QLatin1String("1"));
}

void ConnectionWindow::showSite(const QString &label) {
    shellship_site_show(u8(label).constData());
    fillList();
    fillForm();
    focusRow(QStringLiteral("host"));
}

void ConnectionWindow::focusRow(const QString &id) {
    for (OptionRow *r : m_form->widget()->findChildren<OptionRow *>(id)) {
        r->control()->setFocus();
        // Before the window is shown nothing has its place yet, and the form is at its top.
        if (isVisible())
            m_form->ensureWidgetVisible(r);
    }
}

// False: something in the form is wrong, and shown.
bool ConnectionWindow::store(bool list, QStringList *done) {
    char *problem = nullptr;
    *done = take(shellship_site_save(list, &problem)).split(FieldEnd);
    if (problem) {
        const QString text = take(problem);
        QPalette p = m_message->palette();
        p.setColor(QPalette::WindowText, QColor(0xda, 0x44, 0x53));
        m_message->setPalette(p);
        m_message->setText(text.section(FieldEnd, 1));
        m_message->show();
        focusRow(text.section(FieldEnd, 0, 0));
        return false;
    }
    if (done->value(2) == QLatin1String("1"))
        emit closed(take(shellship_location_server(u8(done->value(0)).constData())));
    return true;
}

void ConnectionWindow::save() {
    QStringList done;
    if (!m_save->isEnabled() || !store(true, &done))
        return;
    fillList();
    fillForm();
}

void ConnectionWindow::connectNow() {
    QStringList done;
    if (!store(false, &done))
        return;
    accept();
    emit connectTo(done.value(0), done.value(1));
}

void ConnectionWindow::remove() {
    QMessageBox ask(QMessageBox::Warning, tr("Delete Connection"), tr("Delete “%1”?").arg(m_title->text()), QMessageBox::Cancel, this);
    ask.setTextFormat(Qt::PlainText);
    ask.setInformativeText(tr("Its settings are deleted. Files on the server stay as they are."));
    QPushButton *yes = ask.addButton(tr("Delete"), QMessageBox::DestructiveRole);
    ask.setDefaultButton(QMessageBox::Cancel);
    ask.exec();
    if (ask.clickedButton() != yes)
        return;
    shellship_site_remove();
    fillList();
    fillForm();
}

void ConnectionWindow::importFrom(bool folder) {
    const QString title = tr("Import Connections");
    const QString putty = QDir::home().filePath(QStringLiteral(".putty/sessions"));
    const QString path = folder ? QFileDialog::getExistingDirectory(this, title, QDir(putty).exists() ? putty : QDir::homePath())
                                : QFileDialog::getOpenFileName(this, title, QDir::homePath());
    if (path.isEmpty())
        return;
    const QString text = take(shellship_sites_import(u8(path).constData()));
    fillList();
    showState();
    m_message->setPalette(QPalette());
    m_message->setText(text);
    m_message->show();
}

void ConnectionWindow::reject() {
    if (state().value(3) == QLatin1String("1")) {
        QMessageBox ask(QMessageBox::Question, tr("Discard Changes"), tr("Discard changes?"), QMessageBox::NoButton, this);
        ask.setInformativeText(tr("Changes to a connection are not saved."));
        QPushButton *discard = ask.addButton(tr("Discard"), QMessageBox::DestructiveRole);
        QPushButton *stay = ask.addButton(tr("Keep Editing"), QMessageBox::RejectRole);
        ask.setDefaultButton(stay);
        ask.exec();
        if (ask.clickedButton() != discard)
            return;
    }
    QDialog::reject();
}
