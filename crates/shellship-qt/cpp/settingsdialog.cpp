#include "settingsdialog.h"

#include <QCheckBox>
#include <QComboBox>
#include <QDialogButtonBox>
#include <QFormLayout>
#include <QGroupBox>
#include <QLabel>
#include <QLineEdit>
#include <QListWidget>
#include <QPushButton>
#include <QHBoxLayout>
#include <QSpinBox>
#include <QTabWidget>
#include <QVBoxLayout>

#include "bridge.h"

namespace {

QString get(const char *name) { return take(shellship_setting(name)); }
void set(const char *name, const QString &value) { shellship_set_setting(name, value.toUtf8().constData()); }

QCheckBox *check(const QString &text, const char *name, QWidget *parent, std::function<void()> after = {}) {
    auto *c = new QCheckBox(text, parent);
    c->setChecked(get(name) == QLatin1String("true"));
    QObject::connect(c, &QCheckBox::toggled, parent, [name, after](bool on) {
        set(name, on ? QStringLiteral("true") : QStringLiteral("false"));
        if (after)
            after();
    });
    return c;
}

// A combo of (value, label) pairs bound to a setting.
QComboBox *choice(const QList<QPair<QString, QString>> &options, const char *name, QWidget *parent, std::function<void(const QString &)> after = {}) {
    auto *c = new QComboBox(parent);
    const QString current = get(name);
    for (const auto &[value, label] : options) {
        c->addItem(label, value);
        if (value == current)
            c->setCurrentIndex(c->count() - 1);
    }
    QObject::connect(c, &QComboBox::currentIndexChanged, parent, [c, name, after](int) {
        const QString v = c->currentData().toString();
        set(name, v);
        if (after)
            after(v);
    });
    return c;
}

QSpinBox *number(int min, int max, const char *name, const QString &special, const QString &suffix, QWidget *parent) {
    auto *s = new QSpinBox(parent);
    s->setRange(min, max);
    s->setValue(get(name).toInt());
    if (!special.isEmpty())
        s->setSpecialValueText(special);
    s->setSuffix(suffix);
    QObject::connect(s, &QSpinBox::valueChanged, parent, [name](int v) { set(name, QString::number(v)); });
    return s;
}

QLineEdit *text(const char *name, const QString &placeholder, const QString &autoValue, QWidget *parent) {
    auto *e = new QLineEdit(parent);
    const QString v = get(name);
    e->setText(v == autoValue ? QString() : v);
    e->setPlaceholderText(placeholder);
    QObject::connect(e, &QLineEdit::editingFinished, parent, [e, name, autoValue] {
        const QString t = e->text().trimmed();
        set(name, t.isEmpty() ? autoValue : t);
    });
    return e;
}

} // namespace

SettingsDialog::SettingsDialog(QWidget *parent) : QDialog(parent) {
    setWindowTitle(tr("Settings"));
    auto *layout = new QVBoxLayout(this);
    auto *tabs = new QTabWidget(this);
    tabs->setDocumentMode(true);
    layout->addWidget(tabs);
    auto browsing = [this] { emit browsingChanged(); };

    // General.
    auto *general = new QWidget(tabs);
    auto *g = new QVBoxLayout(general);
    auto *start = new QGroupBox(tr("Start and Quit"), general);
    auto *sf = new QFormLayout(start);
    sf->addRow(tr("Interface:"), choice({{QStringLiteral("auto"), tr("Match the desktop (Qt on Plasma)")}, {QStringLiteral("gtk"), tr("GTK")}, {QStringLiteral("qt"), tr("Qt")}},
                                        "front-end", start));
    auto *note = new QLabel(tr("Takes effect when ShellShip starts again."), start);
    note->setEnabled(false);
    sf->addRow(QString(), note);
    sf->addRow(QString(), check(tr("Reopen the last tabs"), "restore-session", start));
    sf->addRow(QString(), check(tr("Ask before quitting during transfers"), "confirm-quit", start));
    g->addWidget(start);
    auto *files = new QGroupBox(tr("Files"), general);
    auto *ff = new QFormLayout(files);
    ff->addRow(QString(), check(tr("Show hidden files"), "show-hidden", files, browsing));
    ff->addRow(QString(), check(tr("Show “..” at the top, for the enclosing folder"), "parent-row", files, browsing));
    ff->addRow(QString(), check(tr("Folders first"), "folders-first", files, browsing));
    ff->addRow(QString(), check(tr("Relative dates (Today, Yesterday)"), "relative-dates", files, browsing));
    ff->addRow(tr("Sizes:"), choice({{QStringLiteral("false"), tr("KB, MB (1000)")}, {QStringLiteral("true"), tr("KiB, MiB (1024)")}}, "binary-sizes", files,
                                     [browsing](const QString &) { browsing(); }));
    g->addWidget(files);
    g->addStretch(1);
    tabs->addTab(general, QIcon::fromTheme(QStringLiteral("preferences-system")), tr("General"));

    // Transfers.
    auto *transfers = new QWidget(tabs);
    auto *t = new QVBoxLayout(transfers);
    auto *queue = new QGroupBox(tr("Queue"), transfers);
    auto *qf = new QFormLayout(queue);
    qf->addRow(tr("Transfers at once:"), number(1, 8, "at-once", QString(), QString(), queue));
    qf->addRow(tr("Retries after a dropped connection:"), number(0, 10, "retries", tr("None"), QString(), queue));
    qf->addRow(tr("Upload limit:"), number(0, 1000000, "upload-limit", tr("No limit"), tr(" KB/s"), queue));
    qf->addRow(tr("Download limit:"), number(0, 1000000, "download-limit", tr("No limit"), tr(" KB/s"), queue));
    qf->addRow(QString(), check(tr("Send folders as one tar stream (faster for many small files)"), "tar-folders", queue));
    qf->addRow(QString(), check(tr("Ask before moving to the Trash"), "confirm-delete", queue));
    t->addWidget(queue);
    t->addStretch(1);
    tabs->addTab(transfers, QIcon::fromTheme(QStringLiteral("folder-sync")), tr("Transfers"));

    // Editing.
    auto *editing = new QWidget(tabs);
    auto *e = new QVBoxLayout(editing);
    auto *open = new QGroupBox(tr("Opening Files"), editing);
    auto *of = new QFormLayout(open);
    of->setFieldGrowthPolicy(QFormLayout::AllNonFixedFieldsGrow);
    of->addRow(tr("Double-click:"), choice({{QStringLiteral("edit"), tr("Edit in the editor")}, {QStringLiteral("open"), tr("Open with the default application")}}, "double-click", open));
    of->addRow(tr("Editor command:"), text("editor", tr("Automatic: VS Code if installed, else the default application"), QStringLiteral("auto"), open));
    auto *help = new QLabel(tr("For example: kate {file}. {file} is the file; it is added at the end when left out."), open);
    help->setWordWrap(true);
    help->setEnabled(false);
    of->addRow(QString(), help);
    of->addRow(QString(), check(tr("Upload server files when they are saved"), "upload-on-save", open));
    e->addWidget(open);
    auto *term = new QGroupBox(tr("Terminal"), editing);
    auto *tf = new QFormLayout(term);
    tf->setFieldGrowthPolicy(QFormLayout::AllNonFixedFieldsGrow);
    QList<QPair<QString, QString>> terminals{{QStringLiteral("auto"), tr("Automatic")}};
    for (const QString &line : take(shellship_terminals()).split(QLatin1Char('\n'), Qt::SkipEmptyParts)) {
        const QStringList f = line.split(QLatin1Char('\t'));
        if (f.size() == 2)
            terminals << qMakePair(f[0], f[1]);
    }
    terminals << qMakePair(QStringLiteral("custom"), tr("Custom command"));
    auto *custom = text("terminal-custom", tr("e.g. konsole --workdir {dir} -e {cmd}"), QString(), term);
    custom->setEnabled(get("terminal") == QLatin1String("custom"));
    tf->addRow(tr("Terminal:"), choice(terminals, "terminal", term, [custom](const QString &v) { custom->setEnabled(v == QLatin1String("custom")); }));
    tf->addRow(tr("Command:"), custom);
    e->addWidget(term);
    e->addStretch(1);
    tabs->addTab(editing, QIcon::fromTheme(QStringLiteral("document-edit")), tr("Editing"));

    // Columns: which, and in what order, for local folders and for servers.
    auto *columns = new QWidget(tabs);
    auto *cl = new QHBoxLayout(columns);
    for (const bool remote : {false, true}) {
        auto *box = new QGroupBox(remote ? tr("On Servers") : tr("In Local Folders"), columns);
        auto *bl = new QVBoxLayout(box);
        auto *list = new QListWidget(box);
        bl->addWidget(list);
        auto *moves = new QHBoxLayout();
        auto *upButton = new QPushButton(QIcon::fromTheme(QStringLiteral("go-up")), tr("Move Up"), box);
        auto *downButton = new QPushButton(QIcon::fromTheme(QStringLiteral("go-down")), tr("Move Down"), box);
        moves->addWidget(upButton);
        moves->addWidget(downButton);
        bl->addLayout(moves);
        cl->addWidget(box);
        auto fill = [list, remote](const QString &select) {
            list->blockSignals(true);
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
            list->blockSignals(false);
        };
        fill(QString());
        connect(list, &QListWidget::itemChanged, this, [this, remote](QListWidgetItem *i) {
            shellship_column_show(i->data(Qt::UserRole).toString().toUtf8().constData(), remote, i->checkState() == Qt::Checked);
            emit columnsChanged();
        });
        auto move = [this, list, remote, fill](int step) {
            QListWidgetItem *i = list->currentItem();
            if (!i)
                return;
            const QString id = i->data(Qt::UserRole).toString();
            // Moves are among the shown columns: show it first.
            if (i->checkState() != Qt::Checked)
                return;
            shellship_column_move(id.toUtf8().constData(), remote, step);
            fill(id);
            emit columnsChanged();
        };
        connect(upButton, &QPushButton::clicked, this, [move] { move(-1); });
        connect(downButton, &QPushButton::clicked, this, [move] { move(1); });
    }
    tabs->addTab(columns, QIcon::fromTheme(QStringLiteral("view-file-columns")), tr("Columns"));

    auto *buttons = new QDialogButtonBox(QDialogButtonBox::Close, this);
    connect(buttons, &QDialogButtonBox::rejected, this, &QDialog::accept);
    layout->addWidget(buttons);
    resize(620, 520);
}
