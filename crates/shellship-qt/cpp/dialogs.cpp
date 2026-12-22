#include "dialogs.h"

#include <QAction>
#include <QApplication>
#include <QCheckBox>
#include <QClipboard>
#include <QComboBox>
#include <QDialogButtonBox>
#include <QFormLayout>
#include <QGridLayout>
#include <QGroupBox>
#include <QHeaderView>
#include <QImageReader>
#include <QInputDialog>
#include <QKeyEvent>
#include <QLabel>
#include <QLineEdit>
#include <QListWidget>
#include <QMessageBox>
#include <QMimeDatabase>
#include <QPlainTextEdit>
#include <QPushButton>
#include <QScrollArea>
#include <QStackedWidget>
#include <QTreeWidget>
#include <QVBoxLayout>

#include <memory>

#include "bridge.h"
#include "hub.h"
#include "tabview.h"

namespace {
QByteArray u8(const QString &s) { return s.toUtf8(); }

QString child(const QString &dir, const QString &name) { return take(shellship_location_join(u8(dir).constData(), u8(name).constData())); }

QLabel *selectable(const QString &text, QWidget *parent) {
    auto *l = new QLabel(text, parent);
    l->setTextInteractionFlags(Qt::TextSelectableByMouse);
    l->setWordWrap(true);
    return l;
}
} // namespace

// ---- Get Info -----------------------------------------------------------------------------------

InfoDialog::InfoDialog(TabView *view, QWidget *parent) : QDialog(parent) {
    const QString dir = view->encoded();
    QVector<FileItem> items = view->selectedItems();
    const bool thisFolder = items.isEmpty();
    QStringList targets;
    if (thisFolder) {
        FileItem f;
        const QString pair = take(shellship_location_parent(u8(dir).constData()));
        f.name = pair.isEmpty() ? view->display() : pair.section(QLatin1Char('\t'), 1);
        f.isDir = true;
        items << f;
        targets << dir;
    } else {
        for (const FileItem &f : items)
            targets << child(dir, f.name);
    }
    setWindowTitle(items.size() == 1 ? items.first().name : tr("%1 items").arg(items.size()));
    auto *layout = new QVBoxLayout(this);
    auto *general = new QFormLayout();
    general->setFieldGrowthPolicy(QFormLayout::AllNonFixedFieldsGrow);
    const QString parentPair = take(shellship_location_parent(u8(dir).constData()));
    general->addRow(tr("Where:"), selectable(thisFolder ? take(shellship_location_display(u8(parentPair.section(QLatin1Char('\t'), 0, 0)).constData())) : view->display(), this));
    if (items.size() == 1 && !thisFolder) {
        const FileItem &one = items.first();
        general->addRow(tr("Type:"), selectable(one.kind, this));
        if (!one.timeText.isEmpty())
            general->addRow(tr("Modified:"), selectable(one.timeText, this));
        if (!one.createdText.isEmpty())
            general->addRow(tr("Created:"), selectable(one.createdText, this));
        if (!one.accessedText.isEmpty())
            general->addRow(tr("Accessed:"), selectable(one.accessedText, this));
        if (!one.owner.isEmpty())
            general->addRow(tr("Owner:"), selectable(one.owner + (one.group.isEmpty() ? QString() : QStringLiteral(" : ") + one.group), this));
    }
    auto *size = selectable(tr("Counting…"), this);
    general->addRow(tr("Size:"), size);
    layout->addLayout(general);
    // Size in the background (folders can be large).
    QStringList sizeLines;
    for (int i = 0; i < items.size(); ++i)
        sizeLines << targets[i] + QLatin1Char('\t') + (items[i].isDir ? QLatin1Char('1') : QLatin1Char('0')) + QLatin1Char('\t') + QString::number(items[i].size);
    const quint64 sreq = Hub::instance()->request(size, [size](const QString &result) {
        bool ok = false;
        const quint64 n = result.toULongLong(&ok);
        size->setText(ok ? tr("%1 (%2 bytes)").arg(take(shellship_format_size(n))).arg(n) : tr("Unknown (the server has no du)"));
    });
    shellship_total_size(sreq, u8(sizeLines.join(QLatin1Char('\n'))).constData());

    // Permissions grid.
    auto *perms = new QGroupBox(tr("Permissions"), this);
    auto *grid = new QGridLayout(perms);
    quint32 start = 0;
    bool known = false;
    for (const FileItem &f : items)
        if (f.hasMode) {
            start = f.mode;
            known = true;
            break;
        }
    if (!known)
        start = thisFolder ? 0755 : 0644;
    auto mode = std::make_shared<quint32>(start & 07777);
    const QStringList columns{tr("Read"), tr("Write"), tr("Execute")};
    for (int c = 0; c < 3; ++c) {
        auto *h = new QLabel(columns[c], perms);
        h->setEnabled(false);
        grid->addWidget(h, 0, c + 1, Qt::AlignCenter);
    }
    auto *octal = new QLabel(perms);
    QFont mono(QStringLiteral("monospace"));
    mono.setStyleHint(QFont::Monospace);
    octal->setFont(mono);
    auto showOctal = [octal, mode] { octal->setText(QStringLiteral("%1  %2").arg(QString::number(*mode & 0777, 8).rightJustified(3, QLatin1Char('0')), take(shellship_mode_string(*mode)))); };
    const QStringList who{tr("Owner"), tr("Group"), tr("Others")};
    for (int r = 0; r < 3; ++r) {
        grid->addWidget(new QLabel(who[r], perms), r + 1, 0);
        for (int c = 0; c < 3; ++c) {
            const quint32 bit = 1u << (8 - (r * 3 + c));
            auto *check = new QCheckBox(perms);
            check->setChecked(*mode & bit);
            connect(check, &QCheckBox::toggled, this, [mode, bit, showOctal](bool on) {
                *mode = on ? (*mode | bit) : (*mode & ~bit);
                showOctal();
            });
            grid->addWidget(check, r + 1, c + 1, Qt::AlignCenter);
        }
    }
    showOctal();
    grid->addWidget(octal, 4, 0, 1, 4);
    auto *recursive = new QCheckBox(tr("Apply to enclosed items (folders keep their search permission)"), perms);
    bool anyDir = false;
    for (const FileItem &f : items)
        anyDir |= f.isDir;
    recursive->setVisible(anyDir);
    grid->addWidget(recursive, 5, 0, 1, 4);
    if (!known) {
        auto *note = new QLabel(tr("The current permissions are not known; choose them and Apply."), perms);
        note->setEnabled(false);
        grid->addWidget(note, 6, 0, 1, 4);
    }
    layout->addWidget(perms);
    auto *error = new QLabel(this);
    error->setWordWrap(true);
    error->hide();
    layout->addWidget(error);
    layout->addStretch(1);

    auto *buttons = new QDialogButtonBox(QDialogButtonBox::Close, this);
    QPushButton *apply = buttons->addButton(QDialogButtonBox::Apply);
    layout->addWidget(buttons);
    connect(buttons, &QDialogButtonBox::rejected, this, &QDialog::reject);
    connect(apply, &QPushButton::clicked, this, [this, apply, error, targets, mode, recursive] {
        apply->setEnabled(false);
        const quint64 req = Hub::instance()->request(this, [this, apply, error](const QString &errors) {
            apply->setEnabled(true);
            if (errors.isEmpty()) {
                emit applied();
                accept();
            } else {
                error->setText(errors);
                error->show();
            }
        });
        shellship_chmod(req, u8(targets.join(QLatin1Char('\n'))).constData(), *mode & 07777, recursive->isChecked());
    });
    resize(460, sizeHint().height());
}

// ---- Server Information --------------------------------------------------------------------------

ServerInfoDialog::ServerInfoDialog(TabView *view, QWidget *parent) : QDialog(parent) {
    setWindowTitle(tr("Information about %1").arg(view->device()));
    auto *layout = new QVBoxLayout(this);
    auto *scroll = new QScrollArea(this);
    scroll->setFrameShape(QFrame::NoFrame);
    scroll->setWidgetResizable(true);
    auto *busy = new QLabel(tr("Asking the server…"), scroll);
    busy->setAlignment(Qt::AlignCenter);
    scroll->setWidget(busy);
    scroll->viewport()->setAutoFillBackground(false);
    layout->addWidget(scroll, 1);
    auto *buttons = new QDialogButtonBox(QDialogButtonBox::Close, this);
    QPushButton *copy = buttons->addButton(tr("Copy All"), QDialogButtonBox::ActionRole);
    copy->setIcon(QIcon::fromTheme(QStringLiteral("edit-copy")));
    copy->setEnabled(false);
    connect(buttons, &QDialogButtonBox::rejected, this, &QDialog::reject);
    layout->addWidget(buttons);
    const quint64 req = Hub::instance()->request(this, [scroll, busy, copy](const QString &result) {
        if (result.startsWith(QLatin1Char('!'))) {
            busy->setTextFormat(Qt::PlainText);
            busy->setWordWrap(true);
            busy->setText(result.mid(1));
            return;
        }
        auto *content = new QWidget(scroll);
        auto *form = new QFormLayout(content);
        form->setFieldGrowthPolicy(QFormLayout::AllNonFixedFieldsGrow);
        QString last, text;
        for (const QString &line : result.split(QChar(0x1e))) {
            const QString section = line.section(QChar(0x1f), 0, 0), title = line.section(QChar(0x1f), 1, 1), value = line.section(QChar(0x1f), 2);
            if (section != last) {
                auto *h = new QLabel(section, content);
                QFont f = h->font();
                f.setBold(true);
                h->setFont(f);
                h->setContentsMargins(0, last.isEmpty() ? 0 : 12, 0, 2);
                form->addRow(h);
                text += (last.isEmpty() ? QString() : QStringLiteral("\n")) + section + QLatin1Char('\n');
                last = section;
            }
            QLabel *v = selectable(value, content);
            v->setTextFormat(Qt::PlainText);
            form->addRow(title + QLatin1Char(':'), v);
            text += QStringLiteral("  %1: %2\n").arg(title, value);
        }
        scroll->setWidget(content);
        content->setAutoFillBackground(false);
        copy->setEnabled(true);
        connect(copy, &QPushButton::clicked, copy, [text] { QApplication::clipboard()->setText(text); });
    });
    shellship_server_info(req, u8(view->encoded()).constData());
    resize(600, 620);
}

// ---- Preview ---------------------------------------------------------------------------------------

PreviewDialog::PreviewDialog(const QString &encoded, const FileItem &item, const QString &place, QWidget *parent) : QDialog(parent) {
    setWindowTitle(item.name);
    auto *layout = new QVBoxLayout(this);
    auto *title = new QLabel(QStringLiteral("<b>%1</b> — %2 · %3").arg(item.name.toHtmlEscaped(), place.toHtmlEscaped(), item.sizeText), this);
    title->setTextFormat(Qt::RichText);
    layout->addWidget(title);
    auto *pages = new QStackedWidget(this);
    auto *busy = new QLabel(tr("Loading…"), pages);
    busy->setAlignment(Qt::AlignCenter);
    busy->setEnabled(false);
    pages->addWidget(busy);
    layout->addWidget(pages, 1);
    const QString name = item.name;
    const QIcon icon = item.icon;
    const QString details = tr("%1 · no preview for this kind of file").arg(item.sizeText);
    const quint64 req = Hub::instance()->request(this, [pages, busy, name, icon, details](const QString &result) {
        if (result.startsWith(QLatin1Char('!'))) {
            busy->setText(result.mid(1));
            return;
        }
        if (shellship_is_image(u8(name).constData())) {
            QImageReader reader(result);
            reader.setAutoTransform(true);
            const QImage img = reader.read();
            if (!img.isNull()) {
                auto *scroll = new QScrollArea(pages);
                auto *label = new QLabel(scroll);
                label->setAlignment(Qt::AlignCenter);
                const QSize box(860, 600);
                label->setPixmap(QPixmap::fromImage(img.size().boundedTo(box) == img.size() ? img : img.scaled(box, Qt::KeepAspectRatio, Qt::SmoothTransformation)));
                scroll->setWidget(label);
                scroll->setWidgetResizable(true);
                pages->addWidget(scroll);
                pages->setCurrentWidget(scroll);
                return;
            }
        }
        bool cut = false;
        char *text = shellship_text_of(u8(result).constData(), &cut);
        if (text) {
            auto *view = new QPlainTextEdit(pages);
            view->setReadOnly(true);
            QFont mono(QStringLiteral("monospace"));
            mono.setStyleHint(QFont::Monospace);
            view->setFont(mono);
            QString t = take(text);
            if (cut)
                t += tr("\n… (showing the first 512 KB)");
            view->setPlainText(t);
            pages->addWidget(view);
            pages->setCurrentWidget(view);
            return;
        }
        auto *info = new QWidget(pages);
        auto *il = new QVBoxLayout(info);
        il->addStretch(1);
        auto *pic = new QLabel(info);
        pic->setPixmap(icon.pixmap(96));
        pic->setAlignment(Qt::AlignCenter);
        il->addWidget(pic);
        auto *n = new QLabel(QStringLiteral("<b>%1</b><br>%2").arg(name.toHtmlEscaped(), details), info);
        n->setTextFormat(Qt::RichText);
        n->setAlignment(Qt::AlignCenter);
        il->addWidget(n);
        il->addStretch(1);
        pages->addWidget(info);
        pages->setCurrentWidget(info);
    });
    shellship_preview_fetch(req, u8(encoded).constData(), item.size);
    resize(900, 680);
}

// Space closes again, as in Finder, ForkLift and Dolphin.
void PreviewDialog::keyPressEvent(QKeyEvent *event) {
    if (event->key() == Qt::Key_Space) {
        accept();
        return;
    }
    QDialog::keyPressEvent(event);
}

// ---- Workspaces ----------------------------------------------------------------------------------

WorkspacesDialog::WorkspacesDialog(QWidget *parent) : QDialog(parent) {
    setWindowTitle(tr("Workspaces"));
    auto *layout = new QVBoxLayout(this);
    auto *intro = new QLabel(tr("A workspace is both panes' tabs, saved under a name."), this);
    intro->setWordWrap(true);
    layout->addWidget(intro);
    m_list = new QListWidget(this);
    layout->addWidget(m_list, 1);
    auto *row = new QHBoxLayout();
    auto *save = new QPushButton(QIcon::fromTheme(QStringLiteral("document-save")), tr("Save Current Tabs…"), this);
    auto *open = new QPushButton(QIcon::fromTheme(QStringLiteral("document-open")), tr("Open"), this);
    auto *remove = new QPushButton(QIcon::fromTheme(QStringLiteral("edit-delete")), tr("Delete"), this);
    row->addWidget(save);
    row->addStretch(1);
    row->addWidget(remove);
    row->addWidget(open);
    layout->addLayout(row);
    auto *buttons = new QDialogButtonBox(QDialogButtonBox::Close, this);
    layout->addWidget(buttons);
    connect(buttons, &QDialogButtonBox::rejected, this, &QDialog::reject);
    connect(save, &QPushButton::clicked, this, [this] {
        bool ok = false;
        const QString name = QInputDialog::getText(this, tr("Save Workspace"), tr("Name:"), QLineEdit::Normal, QString(), &ok).trimmed();
        if (!ok || name.isEmpty())
            return;
        emit saveRequested(name);
        fill();
    });
    auto openCurrent = [this] {
        if (QListWidgetItem *i = m_list->currentItem()) {
            emit openRequested(i->text());
            accept();
        }
    };
    connect(open, &QPushButton::clicked, this, openCurrent);
    connect(m_list, &QListWidget::itemActivated, this, openCurrent);
    connect(remove, &QPushButton::clicked, this, [this] {
        QListWidgetItem *i = m_list->currentItem();
        if (!i)
            return;
        if (QMessageBox::question(this, tr("Delete Workspace"), tr("Delete the workspace “%1”?").arg(i->text())) != QMessageBox::Yes)
            return;
        shellship_delete_workspace(u8(i->text()).constData());
        fill();
    });
    fill();
    resize(420, 380);
}

void WorkspacesDialog::fill() {
    m_list->clear();
    for (const QString &name : take(shellship_workspaces()).split(QLatin1Char('\n'), Qt::SkipEmptyParts))
        new QListWidgetItem(QIcon::fromTheme(QStringLiteral("project-development")), name, m_list);
    if (m_list->count() > 0)
        m_list->setCurrentRow(0);
}

// ---- Keyboard Shortcuts --------------------------------------------------------------------------------

ShortcutsDialog::ShortcutsDialog(const QList<QAction *> &actions, QWidget *parent) : QDialog(parent) {
    setWindowTitle(tr("Keyboard Shortcuts"));
    auto *layout = new QVBoxLayout(this);
    auto *tree = new QTreeWidget(this);
    tree->setHeaderLabels({tr("Action"), tr("Keys")});
    tree->setRootIsDecorated(false);
    tree->header()->setSectionResizeMode(0, QHeaderView::Stretch);
    tree->header()->setSectionResizeMode(1, QHeaderView::ResizeToContents);
    for (QAction *a : actions) {
        if (a->shortcuts().isEmpty() || a->text().isEmpty())
            continue;
        QStringList keys;
        for (const QKeySequence &k : a->shortcuts())
            keys << k.toString(QKeySequence::NativeText);
        auto *i = new QTreeWidgetItem(tree, {QString(a->text()).remove(QLatin1Char('&')), keys.join(QStringLiteral(", "))});
        i->setIcon(0, a->icon());
    }
    // Keys that are not actions.
    new QTreeWidgetItem(tree, {tr("Switch pane"), QStringLiteral("Tab")});
    new QTreeWidgetItem(tree, {tr("Up one folder"), QStringLiteral("Backspace")});
    new QTreeWidgetItem(tree, {tr("Open"), QStringLiteral("Return")});
    tree->sortItems(0, Qt::AscendingOrder);
    layout->addWidget(tree);
    auto *buttons = new QDialogButtonBox(QDialogButtonBox::Close, this);
    connect(buttons, &QDialogButtonBox::rejected, this, &QDialog::reject);
    layout->addWidget(buttons);
    resize(520, 600);
}

// ---- Quick Select, Edit Favorite --------------------------------------------------------------------

void quickSelect(TabView *view, QWidget *parent) {
    QDialog d(parent);
    d.setWindowTitle(QObject::tr("Quick Select"));
    auto *layout = new QVBoxLayout(&d);
    auto *pattern = new QLineEdit(&d);
    pattern->setPlaceholderText(QObject::tr("e.g. *.php *.js, README*"));
    auto *mode = new QComboBox(&d);
    mode->addItems({QObject::tr("Select only these"), QObject::tr("Add to the selection"), QObject::tr("Remove from the selection")});
    auto *form = new QFormLayout();
    form->setFieldGrowthPolicy(QFormLayout::AllNonFixedFieldsGrow);
    form->addRow(QObject::tr("Pattern:"), pattern);
    form->addRow(QObject::tr("Selection:"), mode);
    layout->addLayout(form);
    auto *count = new QLabel(&d);
    count->setEnabled(false);
    layout->addWidget(count);
    auto *buttons = new QDialogButtonBox(QDialogButtonBox::Cancel, &d);
    buttons->addButton(QObject::tr("Select"), QDialogButtonBox::AcceptRole);
    layout->addWidget(buttons);
    QObject::connect(buttons, &QDialogButtonBox::accepted, &d, &QDialog::accept);
    QObject::connect(buttons, &QDialogButtonBox::rejected, &d, &QDialog::reject);
    const QVector<FileItem> items = view->shownItems();
    auto matching = [&] {
        QStringList names;
        for (const FileItem &f : items)
            if (shellship_pattern_matches(u8(pattern->text()).constData(), u8(f.name).constData()))
                names << f.name;
        return names;
    };
    QObject::connect(pattern, &QLineEdit::textChanged, &d, [&] {
        const int n = matching().size();
        count->setText(n == 1 ? QObject::tr("1 item matches") : QObject::tr("%1 items match").arg(n));
    });
    d.resize(420, d.sizeHint().height());
    if (d.exec() != QDialog::Accepted)
        return;
    view->selectNames(matching(), mode->currentIndex());
}

bool editFavoriteDialog(const QString &encoded, QWidget *parent) {
    const QStringList f = take(shellship_favorite(u8(encoded).constData())).split(QLatin1Char('\t'));
    if (f.size() < 4)
        return false;
    QDialog d(parent);
    d.setWindowTitle(QObject::tr("Edit Favorite"));
    auto *layout = new QVBoxLayout(&d);
    auto *form = new QFormLayout();
    form->setFieldGrowthPolicy(QFormLayout::AllNonFixedFieldsGrow);
    auto *name = new QLineEdit(f[0], &d);
    auto *kind = new QComboBox(&d);
    kind->addItems({QObject::tr("This computer"), QObject::tr("Server")});
    kind->setCurrentIndex(f[1].isEmpty() ? 0 : 1);
    auto *server = new QLineEdit(f[1], &d);
    server->setPlaceholderText(QObject::tr("alias, host or user@host"));
    auto *port = new QLineEdit(f[2], &d);
    port->setPlaceholderText(QObject::tr("optional"));
    auto *folder = new QLineEdit(f[3], &d);
    form->addRow(QObject::tr("&Name:"), name);
    form->addRow(QObject::tr("&Where:"), kind);
    form->addRow(QObject::tr("&Server:"), server);
    form->addRow(QObject::tr("&Port:"), port);
    form->addRow(QObject::tr("&Folder:"), folder);
    layout->addLayout(form);
    auto sync = [&] {
        const bool remote = kind->currentIndex() == 1;
        for (QWidget *w : {server, port})
            form->setRowVisible(w, remote);
        folder->setPlaceholderText(remote ? QObject::tr("empty: login folder") : QString());
    };
    sync();
    QObject::connect(kind, &QComboBox::currentIndexChanged, &d, sync);
    auto *error = new QLabel(&d);
    error->setWordWrap(true);
    error->hide();
    layout->addWidget(error);
    auto *buttons = new QDialogButtonBox(QDialogButtonBox::Save | QDialogButtonBox::Cancel, &d);
    layout->addWidget(buttons);
    QObject::connect(buttons, &QDialogButtonBox::rejected, &d, &QDialog::reject);
    QObject::connect(buttons, &QDialogButtonBox::accepted, &d, [&] {
        const QString wrong = take(shellship_edit_favorite(u8(encoded).constData(), u8(name->text()).constData(), kind->currentIndex() == 1,
                                                       u8(server->text()).constData(), u8(port->text()).constData(), u8(folder->text()).constData()));
        if (wrong.isEmpty())
            return d.accept();
        error->setText(wrong);
        error->show();
    });
    d.resize(460, d.sizeHint().height());
    return d.exec() == QDialog::Accepted;
}
