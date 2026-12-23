#include "connectionwindow.h"

#include <QDir>
#include <QFileDialog>
#include <QHBoxLayout>
#include <QHeaderView>
#include <QLabel>
#include <QLineEdit>
#include <QMenu>
#include <QPushButton>
#include <QScrollBar>
#include <QShortcut>
#include <QSignalBlocker>
#include <QSplitter>
#include <QTimer>
#include <QTreeWidget>
#include <QVBoxLayout>

#include "bridge.h"
#include "filemodel.h"
#include "layout.h"
#include "messagebox.h"
#include "optionrow.h"

namespace {

constexpr QChar RowEnd(0x1e);
constexpr QChar FieldEnd(0x1f);
constexpr int LabelRole = Qt::UserRole + 1;
constexpr int GroupRole = Qt::UserRole + 2;
// After the name.
enum { Colour = 1, Connected, Favorite, Columns };

QByteArray u8(const QString &s) { return s.toUtf8(); }

// Label, title, changed, unsaved, saved.
QStringList state() { return take(shellship_site_state()).split(FieldEnd); }

// Keep the values. Gives the server and the folder for the other pane; empty: `problem` is the row and why.
QStringList store(bool list, QString *problem) {
    char *wrong = nullptr;
    const QStringList done = take(shellship_site_save(list, &wrong)).split(FieldEnd);
    if (wrong)
        *problem = take(wrong);
    return wrong ? QStringList() : done;
}

// Its connection was closed for the new values.
QString closedServer(const QStringList &done) {
    return done.value(2) == QLatin1String("1") ? take(shellship_location_server(u8(done.value(0)).constData())) : QString();
}

} // namespace

QuickConnect::QuickConnect(QWidget *parent) : QDialog(parent) {
    setWindowTitle(tr("Connect to Server"));
    auto *layout = new QVBoxLayout(this);
    m_form = new QWidget(this);
    auto *rows = new QVBoxLayout(m_form);
    rows->setContentsMargins(0, 0, 0, 0);
    layout->addWidget(m_form);
    m_message = ui::problem(this);
    layout->addWidget(m_message);
    shellship_site_begin("");
    for (const QString &line : take(shellship_site_quick_rows()).split(RowEnd, Qt::SkipEmptyParts)) {
        auto *row = new OptionRow(line.split(FieldEnd), OptionRow::Connection, m_form);
        connect(row, &OptionRow::edited, m_message, &QWidget::hide);
        rows->addWidget(row);
    }
    auto *all = ui::button("configure", tr("More Options…"), this);
    connect(all, &QPushButton::clicked, this, [this] {
        accept();
        emit more();
    });
    QPushButton *go;
    QDialogButtonBox *buttons = ui::answer(this, tr("Connect"), &go, "network-connect");
    // It stays open when something is wrong.
    disconnect(buttons, &QDialogButtonBox::accepted, this, nullptr);
    connect(buttons, &QDialogButtonBox::accepted, this, &QuickConnect::connectNow);
    layout->addLayout(ui::bottom({all}, buttons));
    ui::size(this, "answer");
    if (auto *host = m_form->findChild<OptionRow *>(QStringLiteral("host")))
        host->control()->setFocus();
}

void QuickConnect::connectNow() {
    QString problem;
    const QStringList done = store(false, &problem);
    if (!problem.isEmpty()) {
        ui::showProblem(m_message, problem.section(FieldEnd, 1));
        if (auto *row = m_form->findChild<OptionRow *>(problem.section(FieldEnd, 0, 0)))
            row->control()->setFocus();
        return;
    }
    if (const QString server = closedServer(done); !server.isEmpty())
        emit closed(server);
    accept();
    emit connectTo(done.value(0), done.value(1));
}

ConnectionWindow::ConnectionWindow(const QString &label, QWidget *parent) : QDialog(parent) {
    setWindowTitle(tr("Connections"));
    auto *layout = new QVBoxLayout(this);
    auto *sides = new QSplitter(Qt::Horizontal, this);
    sides->setChildrenCollapsible(false);
    sides->addWidget(listSide());
    sides->addWidget(formSide());
    sides->setStretchFactor(1, 1);
    sides->setSizes({ui::chars(32), ui::chars(96)});
    layout->addWidget(sides);
    connect(new QShortcut(QKeySequence::Save, this), &QShortcut::activated, this, &ConnectionWindow::save);
    ui::size(this, "connection");

    if (!label.isNull())
        shellship_site_begin(u8(label).constData());
    fillList();
    fillForm();
    focusRow(QStringLiteral("host"));
}

QWidget *ConnectionWindow::listSide() {
    auto *side = new QWidget(this);
    auto *l = new QVBoxLayout(side);
    l->setContentsMargins(0, 0, ui::unit(), 0);
    m_search = new QLineEdit(side);
    m_search->setPlaceholderText(tr("Search connections"));
    m_search->setClearButtonEnabled(true);
    m_search->addAction(QIcon::fromTheme(QStringLiteral("search")), QLineEdit::LeadingPosition);
    connect(m_search, &QLineEdit::textChanged, this, &ConnectionWindow::fillList);
    l->addWidget(m_search);

    m_list = new QTreeWidget(side);
    m_list->setHeaderHidden(true);
    m_list->setColumnCount(Columns);
    m_list->header()->setStretchLastSection(false);
    m_list->header()->setMinimumSectionSize(ui::icon());
    m_list->header()->setSectionResizeMode(0, QHeaderView::Stretch);
    for (int c = 1; c < Columns; ++c) {
        m_list->header()->setSectionResizeMode(c, QHeaderView::Fixed);
        m_list->setColumnWidth(c, ui::icon() + ui::unit());
    }
    m_list->setIndentation(14);
    m_list->setUniformRowHeights(true);
    m_list->setExpandsOnDoubleClick(false);
    m_list->setContextMenuPolicy(Qt::CustomContextMenu);
    m_list->setAllColumnsShowFocus(true);
    m_list->setIconSize(QSize(ui::icon(), ui::icon()));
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
    // All of a group's line folds it, not only the arrow.
    connect(m_list, &QTreeWidget::itemClicked, this, [](QTreeWidgetItem *i) {
        if (!i->data(0, GroupRole).toString().isEmpty())
            i->setExpanded(!i->isExpanded());
    });
    connect(m_list, &QTreeWidget::itemExpanded, this, &ConnectionWindow::fold);
    connect(m_list, &QTreeWidget::itemCollapsed, this, &ConnectionWindow::fold);
    connect(m_list, &QWidget::customContextMenuRequested, this, &ConnectionWindow::siteMenu);
    l->addWidget(m_list, 1);

    auto *row = new QHBoxLayout();
    auto *add = ui::button("list-add", tr("New"), side);
    connect(add, &QPushButton::clicked, this, [this] { showSite(QString()); });
    auto *import = ui::button("document-import", tr("Import"), side);
    auto *menu = new QMenu(import);
    connect(menu->addAction(tr("From a File of WinSCP, PuTTY or FileZilla…")), &QAction::triggered, this, [this] { importFrom(false); });
    connect(menu->addAction(tr("From PuTTY’s Sessions Folder…")), &QAction::triggered, this, [this] { importFrom(true); });
    import->setMenu(menu);
    row->addWidget(add);
    row->addWidget(import);
    l->addLayout(row);
    return side;
}

QWidget *ConnectionWindow::formSide() {
    auto *side = new QWidget(this);
    auto *l = new QVBoxLayout(side);
    l->setContentsMargins(ui::unit(), 0, 0, 0);
    m_title = ui::title(QString(), side);
    l->addWidget(m_title);
    m_form = new ui::ScrollArea(side);
    l->addWidget(m_form, 1);
    m_message = ui::problem(side);
    l->addWidget(m_message);

    m_delete = ui::button("edit-delete", tr("Delete"), side);
    auto *copy = ui::button("edit-copy", tr("Duplicate"), side);
    auto *buttons = ui::closing(this);
    QPushButton *go = buttons->addButton(tr("Connect"), QDialogButtonBox::AcceptRole);
    go->setIcon(QIcon::fromTheme(QStringLiteral("network-connect")));
    go->setDefault(true);
    m_save = buttons->addButton(tr("Save"), QDialogButtonBox::ApplyRole);
    m_save->setIcon(QIcon::fromTheme(QStringLiteral("document-save")));
    m_save->setAutoDefault(false);
    l->addLayout(ui::bottom({m_delete, copy}, buttons));
    connect(m_delete, &QPushButton::clicked, this, &ConnectionWindow::remove);
    connect(copy, &QPushButton::clicked, this, &ConnectionWindow::duplicate);
    connect(m_save, &QPushButton::clicked, this, &ConnectionWindow::save);
    connect(go, &QPushButton::clicked, this, &ConnectionWindow::connectNow);
    return side;
}

// The list, with the connection of the form selected.
void ConnectionWindow::fillList() {
    const QSignalBlocker block(m_list);
    const QString at = m_list->currentItem() ? m_list->currentItem()->data(0, GroupRole).toString() : QString();
    const int top = m_list->verticalScrollBar()->value();
    m_list->clear();
    const QString shown = state().value(0);
    QTreeWidgetItem *current = nullptr, *selected = nullptr;
    QList<QTreeWidgetItem *> parents;
    bool used[Columns] = {};
    const QStringList lines = take(shellship_sites(u8(m_search->text()).constData())).split(RowEnd, Qt::SkipEmptyParts);
    for (const QString &line : lines) {
        // Depth, title, label, group, open, color, tip, connected, favorite.
        const QStringList s = line.split(FieldEnd);
        const int depth = s.value(0).toInt();
        parents.resize(depth);
        auto *i = depth ? new QTreeWidgetItem(parents.last(), {s.value(1)}) : new QTreeWidgetItem(m_list, {s.value(1)});
        parents << i;
        const QString label = s.value(2);
        if (label.isEmpty()) {
            i->setFlags(Qt::ItemIsEnabled);
            i->setData(0, GroupRole, s.value(3));
            i->setChildIndicatorPolicy(QTreeWidgetItem::ShowIndicator);
            i->setExpanded(s.value(4) == QLatin1String("1"));
            if (s.value(3) == at)
                current = i;
            continue;
        }
        i->setIcon(0, QIcon::fromTheme(QStringLiteral("network-server")));
        i->setData(0, LabelRole, label);
        i->setToolTip(0, s.value(6));
        if (!s.value(5).isEmpty())
            i->setIcon(Colour, FileModel::tagDots({s.value(5)}));
        if (s.value(7) == QLatin1String("1")) {
            i->setIcon(Connected, QIcon::fromTheme(QStringLiteral("network-connect")));
            i->setToolTip(Connected, tr("Connected"));
        }
        if (s.value(8) == QLatin1String("1")) {
            i->setIcon(Favorite, QIcon::fromTheme(QStringLiteral("starred")));
            i->setToolTip(Favorite, tr("Favorite"));
        }
        for (int c = 1; c < Columns; ++c)
            used[c] |= !i->icon(c).isNull();
        if (label == shown)
            selected = i;
    }
    for (int c = 1; c < Columns; ++c)
        m_list->setColumnHidden(c, !used[c]);
    m_list->verticalScrollBar()->setValue(top);
    if (selected)
        m_list->setCurrentItem(selected);
    // A group that was folded with the keys.
    if (current)
        m_list->setCurrentItem(current, 0, QItemSelectionModel::NoUpdate);
    if (lines.isEmpty()) {
        auto *i = new QTreeWidgetItem(m_list, {m_search->text().trimmed().isEmpty() ? tr("No connections yet") : tr("Nothing found")});
        i->setFlags(Qt::NoItemFlags);
    }
    m_list->setRootIsDecorated(!lines.isEmpty());
}

void ConnectionWindow::fold(QTreeWidgetItem *group) {
    // A search shows all groups open.
    if (!m_search->text().trimmed().isEmpty())
        return;
    shellship_site_fold(u8(group->data(0, GroupRole).toString()).constData(), !group->isExpanded());
    // Later: this runs from the item, which goes.
    QTimer::singleShot(0, this, &ConnectionWindow::fillList);
}

void ConnectionWindow::siteMenu(const QPoint &pos) {
    QTreeWidgetItem *i = m_list->itemAt(pos);
    const QString label = i ? i->data(0, LabelRole).toString() : QString();
    if (label.isEmpty())
        return;
    m_list->setCurrentItem(i);
    const bool favorite = !i->icon(Favorite).isNull();
    QMenu menu(this);
    menu.addAction(QIcon::fromTheme(QStringLiteral("network-connect")), tr("Connect"), this, &ConnectionWindow::connectNow);
    menu.addAction(QIcon::fromTheme(favorite ? QStringLiteral("non-starred") : QStringLiteral("starred")), favorite ? tr("Remove from Favorites") : tr("Add to Favorites"), this,
                   [this, label, favorite] {
                       shellship_site_favorite(u8(label).constData(), !favorite);
                       fillList();
                       showState();
                   });
    menu.addSeparator();
    menu.addAction(QIcon::fromTheme(QStringLiteral("edit-copy")), tr("Duplicate"), this, &ConnectionWindow::duplicate);
    menu.addAction(QIcon::fromTheme(QStringLiteral("edit-delete")), tr("Delete…"), this, &ConnectionWindow::remove)->setEnabled(m_delete->isEnabled());
    menu.exec(m_list->viewport()->mapToGlobal(pos));
}

void ConnectionWindow::duplicate() {
    shellship_site_duplicate();
    fillList();
    fillForm();
    focusRow(QStringLiteral("host"));
}

void ConnectionWindow::fillForm() {
    auto *content = new QWidget(m_form);
    auto *l = new QVBoxLayout(content);
    QString last;
    for (const QString &line : take(shellship_site_rows()).split(RowEnd, Qt::SkipEmptyParts)) {
        const QStringList r = line.split(FieldEnd);
        const QString section = r.value(OptionRow::Section);
        if (section != last) {
            l->addWidget(ui::heading(section, content, last.isEmpty()));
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
    m_form->setContent(content);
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
    QString problem;
    *done = ::store(list, &problem);
    if (!problem.isEmpty()) {
        ui::showProblem(m_message, problem.section(FieldEnd, 1));
        focusRow(problem.section(FieldEnd, 0, 0));
        return false;
    }
    if (const QString server = closedServer(*done); !server.isEmpty())
        emit closed(server);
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
    if (shellship_setting_bool("confirm-remove")) {
        MessageBox ask(QMessageBox::Warning, tr("Delete Connection"), tr("Delete “%1”?").arg(m_title->text()), QMessageBox::Cancel, this);
        ask.setInformativeText(tr("Its settings are deleted. Files on the server stay as they are."));
        QPushButton *yes = ask.addButton(tr("Delete"), QMessageBox::DestructiveRole);
        ask.setDefaultButton(QMessageBox::Cancel);
        ask.exec();
        if (ask.clickedButton() != yes)
            return;
    }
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
    ui::showProblem(m_message, text);
}

void ConnectionWindow::reject() {
    if (state().value(3) == QLatin1String("1")) {
        MessageBox ask(QMessageBox::Question, tr("Discard Changes"), tr("Discard changes?"), QMessageBox::NoButton, this);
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
