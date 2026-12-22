#include "syncdialog.h"

#include <QCheckBox>
#include <QComboBox>
#include <QDialogButtonBox>
#include <QHBoxLayout>
#include <QHeaderView>
#include <QLabel>
#include <QPushButton>
#include <QStackedWidget>
#include <QTreeWidget>
#include <QVBoxLayout>

#include "bridge.h"
#include "hub.h"

namespace {
enum Page { Start, Busy, List, Same };
constexpr int IndexRole = Qt::UserRole + 1;
constexpr int ActionRole = Qt::UserRole + 2;
constexpr int SizeRole = Qt::UserRole + 3;

QLabel *centred(const QString &text, QWidget *parent) {
    auto *l = new QLabel(text, parent);
    l->setAlignment(Qt::AlignCenter);
    l->setWordWrap(true);
    l->setEnabled(false);
    return l;
}
} // namespace

SyncDialog::SyncDialog(quint64 left, quint64 right, const QString &leftName, const QString &rightName, bool hidden, QWidget *parent)
    : QDialog(parent), m_left(left), m_right(right) {
    setWindowTitle(tr("Compare and Sync"));
    auto *layout = new QVBoxLayout(this);

    auto *paths = new QHBoxLayout();
    auto side = [this](const QString &label, const QString &where) {
        auto *w = new QWidget(this);
        auto *l = new QVBoxLayout(w);
        l->setContentsMargins(0, 0, 0, 0);
        auto *cap = new QLabel(label, w);
        cap->setEnabled(false);
        l->addWidget(cap);
        auto *name = new QLabel(QStringLiteral("<b>%1</b>").arg(where.toHtmlEscaped()), w);
        name->setTextFormat(Qt::RichText);
        name->setTextInteractionFlags(Qt::TextSelectableByMouse);
        l->addWidget(name);
        return w;
    };
    paths->addWidget(side(tr("Left"), leftName), 1);
    auto *arrow = new QLabel(this);
    arrow->setPixmap(QIcon::fromTheme(QStringLiteral("folder-sync")).pixmap(32));
    paths->addWidget(arrow);
    paths->addWidget(side(tr("Right"), rightName), 1);
    layout->addLayout(paths);

    auto *opts = new QHBoxLayout();
    m_mode = new QComboBox(this);
    m_mode->addItems({tr("Left → Right (mirror)"), tr("Left ← Right (mirror)"), tr("Both ways (newer wins)")});
    m_subfolders = new QCheckBox(tr("Subfolders"), this);
    m_subfolders->setChecked(true);
    m_hidden = new QCheckBox(tr("Hidden files"), this);
    m_hidden->setChecked(hidden);
    m_orphans = new QCheckBox(tr("Delete items missing from the source"), this);
    m_sizeOnly = new QCheckBox(tr("Compare size only"), this);
    m_sizeOnly->setToolTip(tr("Ignore modification times"));
    m_compare = new QPushButton(QIcon::fromTheme(QStringLiteral("view-refresh")), tr("Compare"), this);
    m_compare->setDefault(true);
    for (QWidget *w : std::initializer_list<QWidget *>{m_mode, m_subfolders, m_hidden, m_orphans, m_sizeOnly})
        opts->addWidget(w);
    opts->addStretch(1);
    opts->addWidget(m_compare);
    layout->addLayout(opts);
    connect(m_mode, &QComboBox::currentIndexChanged, this, [this](int m) { m_orphans->setEnabled(m != 2); });

    m_pages = new QStackedWidget(this);
    m_pages->addWidget(centred(tr("Choose a direction and press Compare. Nothing changes until you press Sync."), m_pages));
    m_pages->addWidget(centred(tr("Comparing…"), m_pages));
    m_list = new QTreeWidget(m_pages);
    m_list->setHeaderLabels({tr("Item"), tr("Action"), tr("Left"), tr("Right")});
    m_list->setRootIsDecorated(false);
    m_list->header()->setSectionResizeMode(0, QHeaderView::Stretch);
    for (int c = 1; c < 4; ++c)
        m_list->header()->setSectionResizeMode(c, QHeaderView::ResizeToContents);
    m_pages->addWidget(m_list);
    m_pages->addWidget(centred(tr("In sync: nothing to copy or delete."), m_pages));
    layout->addWidget(m_pages, 1);
    connect(m_list, &QTreeWidget::itemChanged, this, &SyncDialog::updateSummary);

    auto *foot = new QHBoxLayout();
    m_summary = new QLabel(this);
    m_summary->setEnabled(false);
    foot->addWidget(m_summary, 1);
    auto *buttons = new QDialogButtonBox(QDialogButtonBox::Close, this);
    m_sync = buttons->addButton(tr("Sync"), QDialogButtonBox::AcceptRole);
    m_sync->setIcon(QIcon::fromTheme(QStringLiteral("folder-sync")));
    m_sync->setEnabled(false);
    foot->addWidget(buttons);
    layout->addLayout(foot);
    connect(buttons, &QDialogButtonBox::rejected, this, &QDialog::reject);
    connect(m_sync, &QPushButton::clicked, this, [this] {
        QVector<quint32> idx;
        for (int r = 0; r < m_list->topLevelItemCount(); ++r) {
            QTreeWidgetItem *i = m_list->topLevelItem(r);
            if (i->checkState(0) == Qt::Checked)
                idx << i->data(0, IndexRole).toUInt();
        }
        shellship_sync_run(idx.constData(), idx.size());
        emit synced();
        accept();
    });
    connect(m_compare, &QPushButton::clicked, this, &SyncDialog::compare);
    connect(Hub::instance(), &Hub::syncDone, this, &SyncDialog::showResult);
    resize(980, 640);
}

void SyncDialog::compare() {
    m_pages->setCurrentIndex(Busy);
    m_summary->setText(tr("Comparing…"));
    m_compare->setEnabled(false);
    m_sync->setEnabled(false);
    shellship_sync_compare(m_left, m_right, m_mode->currentIndex(), m_subfolders->isChecked(), m_hidden->isChecked(), m_orphans->isChecked(), m_sizeOnly->isChecked());
}

void SyncDialog::showResult(const QString &error) {
    m_compare->setEnabled(true);
    if (!error.isEmpty()) {
        m_pages->setCurrentIndex(Start);
        m_summary->setText(error);
        return;
    }
    m_list->blockSignals(true);
    m_list->clear();
    const quint32 n = shellship_sync_count();
    for (quint32 i = 0; i < n; ++i) {
        const QStringList f = take(shellship_sync_item(i)).split(QLatin1Char('\t'));
        if (f.size() < 6)
            continue;
        const QString action = f[1];
        QString icon, text;
        if (action == QLatin1String("copy-right"))
            icon = QStringLiteral("go-next"), text = tr("Copy to the right");
        else if (action == QLatin1String("copy-left"))
            icon = QStringLiteral("go-previous"), text = tr("Copy to the left");
        else if (action == QLatin1String("delete-right"))
            icon = QStringLiteral("edit-delete"), text = tr("Delete on the right");
        else if (action == QLatin1String("delete-left"))
            icon = QStringLiteral("edit-delete"), text = tr("Delete on the left");
        else
            icon = QStringLiteral("dialog-warning"), text = tr("Conflict: left alone");
        auto *item = new QTreeWidgetItem(m_list, {f[0], text + QStringLiteral(" (") + f[2] + QLatin1Char(')'), f[3], f[4]});
        item->setIcon(1, QIcon::fromTheme(icon));
        item->setData(0, IndexRole, i);
        item->setData(0, ActionRole, action);
        item->setData(0, SizeRole, f[5].toULongLong());
        const bool conflict = action == QLatin1String("conflict");
        item->setFlags(conflict ? Qt::ItemIsEnabled : Qt::ItemIsEnabled | Qt::ItemIsUserCheckable);
        item->setCheckState(0, conflict ? Qt::Unchecked : Qt::Checked);
    }
    m_list->blockSignals(false);
    m_pages->setCurrentIndex(n == 0 ? Same : List);
    updateSummary();
}

void SyncDialog::updateSummary() {
    int copies = 0, deletes = 0, conflicts = 0;
    quint64 bytes = 0;
    for (int r = 0; r < m_list->topLevelItemCount(); ++r) {
        QTreeWidgetItem *i = m_list->topLevelItem(r);
        const QString a = i->data(0, ActionRole).toString();
        if (a == QLatin1String("conflict")) {
            ++conflicts;
            continue;
        }
        if (i->checkState(0) != Qt::Checked)
            continue;
        if (a.startsWith(QLatin1String("copy"))) {
            ++copies;
            bytes += i->data(0, SizeRole).toULongLong();
        } else {
            ++deletes;
        }
    }
    QString s = tr("%1 to copy (%2), %3 to delete").arg(copies).arg(take(shellship_format_size(bytes))).arg(deletes);
    if (conflicts > 0)
        s += conflicts == 1 ? tr(", 1 conflict left alone") : tr(", %1 conflicts left alone").arg(conflicts);
    m_summary->setText(s);
    m_sync->setEnabled(copies + deletes > 0);
}
