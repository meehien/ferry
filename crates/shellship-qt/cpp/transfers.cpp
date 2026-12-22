#include "transfers.h"

#include <QHBoxLayout>
#include <QHeaderView>
#include <QLabel>
#include <QProgressBar>
#include <QPushButton>
#include <QSet>
#include <QToolButton>
#include <QTreeWidget>
#include <QVBoxLayout>

#include "bridge.h"
#include "dialogs.h"

namespace {

enum Column { What, Progress, Status, Actions };
enum Action { Pause = 0, Resume = 1, Stop = 2, Retry = 3, Remove = 4, Errors = 100 };
enum State { Queued = 0, Running = 1, Paused = 2, Done = 3, Failed = 4, Stopped = 5 };

QToolButton *actionButton(const char *icon, const QString &tip) {
    auto *b = new QToolButton();
    b->setIcon(QIcon::fromTheme(QString::fromLatin1(icon)));
    b->setToolTip(tip);
    b->setAutoRaise(true);
    return b;
}

} // namespace

TransfersPanel::TransfersPanel(QWidget *parent) : QWidget(parent) {
    auto *layout = new QVBoxLayout(this);
    layout->setContentsMargins(0, 0, 0, 0);
    layout->setSpacing(0);

    auto *bar = new QHBoxLayout();
    bar->setContentsMargins(8, 4, 8, 4);
    auto *title = new QLabel(QStringLiteral("<b>%1</b>").arg(tr("Transfers")), this);
    title->setTextFormat(Qt::RichText);
    bar->addWidget(title);
    bar->addStretch(1);
    m_pauseAll = new QPushButton(QIcon::fromTheme(QStringLiteral("media-playback-pause")), tr("Pause All"), this);
    m_pauseAll->setFlat(true);
    connect(m_pauseAll, &QPushButton::clicked, this, [this] {
        m_paused = !m_paused;
        shellship_jobs_pause_all(m_paused);
        m_pauseAll->setText(m_paused ? tr("Resume All") : tr("Pause All"));
        m_pauseAll->setIcon(QIcon::fromTheme(m_paused ? QStringLiteral("media-playback-start") : QStringLiteral("media-playback-pause")));
    });
    bar->addWidget(m_pauseAll);
    auto *clear = new QPushButton(QIcon::fromTheme(QStringLiteral("edit-clear-history")), tr("Clear Finished"), this);
    clear->setFlat(true);
    connect(clear, &QPushButton::clicked, this, [] { shellship_jobs_clear_finished(); });
    bar->addWidget(clear);
    layout->addLayout(bar);

    m_list = new QTreeWidget(this);
    m_list->setColumnCount(4);
    m_list->setHeaderHidden(true);
    m_list->setRootIsDecorated(false);
    m_list->setSelectionMode(QAbstractItemView::NoSelection);
    m_list->setFocusPolicy(Qt::NoFocus);
    m_list->setFrameShape(QFrame::NoFrame);
    m_list->setIconSize(QSize(22, 22));
    m_list->header()->setSectionResizeMode(What, QHeaderView::Stretch);
    m_list->header()->setSectionResizeMode(Progress, QHeaderView::Fixed);
    m_list->header()->resizeSection(Progress, 160);
    m_list->header()->setSectionResizeMode(Status, QHeaderView::Stretch);
    m_list->header()->setSectionResizeMode(Actions, QHeaderView::ResizeToContents);
    m_list->header()->setStretchLastSection(false);
    layout->addWidget(m_list, 1);

    m_empty = new QLabel(tr("No transfers"), this);
    m_empty->setAlignment(Qt::AlignCenter);
    m_empty->setEnabled(false);
    layout->addWidget(m_empty, 1);
    update();
}

QTreeWidgetItem *TransfersPanel::rowFor(quint64 id, int op) {
    if (QTreeWidgetItem *r = m_rows.value(id))
        return r;
    auto *r = new QTreeWidgetItem(m_list);
    r->setIcon(What, QIcon::fromTheme(op == 3 ? QStringLiteral("document-properties") : op == 2 ? QStringLiteral("edit-delete") : op == 1 ? QStringLiteral("edit-cut") : QStringLiteral("edit-copy")));
    auto *bar = new QProgressBar();
    bar->setTextVisible(false);

    bar->setRange(0, 1000);
    // The style's own height, centred in the row.
    auto *holder = new QWidget();
    auto *hl = new QVBoxLayout(holder);
    hl->setContentsMargins(4, 0, 4, 0);
    hl->addWidget(bar, 0, Qt::AlignVCenter);
    m_list->setItemWidget(r, Progress, holder);
    auto *buttons = new QWidget();
    auto *bl = new QHBoxLayout(buttons);
    bl->setContentsMargins(0, 0, 0, 0);
    bl->setSpacing(0);
    struct B { const char *icon; QString tip; int action; };
    for (const B &b : {B{"view-list-text", tr("Show All Errors"), Errors}, B{"media-playback-pause", tr("Pause"), Pause}, B{"media-playback-start", tr("Resume"), Resume}, B{"view-refresh", tr("Retry"), Retry},
                       B{"media-playback-stop", tr("Stop"), Stop}, B{"edit-clear", tr("Remove from List"), Remove}}) {
        QToolButton *t = actionButton(b.icon, b.tip);
        t->setObjectName(QString::number(b.action));
        const int action = b.action;
        connect(t, &QToolButton::clicked, this, [this, id, action] {
            if (action == Errors)
                showErrors(take(shellship_job_errors(id)), window());
            else
                shellship_job_action(id, action);
        });
        bl->addWidget(t);
    }
    m_list->setItemWidget(r, Actions, buttons);
    m_rows.insert(id, r);
    return r;
}

void TransfersPanel::update() {
    const quint32 n = shellship_job_count();
    QSet<quint64> seen;
    int active = 0;
    double fractionSum = 0;
    int withFraction = 0;
    for (quint32 i = 0; i < n; ++i) {
        ShellShipJob j{};
        if (!shellship_job(i, &j))
            continue;
        seen.insert(j.id);
        QTreeWidgetItem *r = rowFor(j.id, j.op);
        r->setText(What, QString::fromUtf8(j.title));
        r->setToolTip(What, QString::fromUtf8(j.title));
        r->setText(Status, QString::fromUtf8(j.status));
        r->setToolTip(Status, QString::fromUtf8(j.status));
        auto *bar = m_list->itemWidget(r, Progress)->findChild<QProgressBar *>();
        const bool finished = j.state == Done || j.state == Failed || j.state == Stopped;
        if (j.state == Running && j.fraction < 0) {
            bar->setRange(0, 0); // busy until the total is known
        } else {
            bar->setRange(0, 1000);
            bar->setValue(j.state == Done ? 1000 : j.fraction >= 0 ? int(j.fraction * 1000) : 0);
        }
        if (!finished) {
            ++active;
            if (j.fraction >= 0) {
                fractionSum += j.fraction;
                ++withFraction;
            }
        }
        // Only the actions that make sense now.
        QWidget *buttons = m_list->itemWidget(r, Actions);
        for (QToolButton *t : buttons->findChildren<QToolButton *>()) {
            const int a = t->objectName().toInt();
            const bool show = (a == Errors && j.errors > 1) || (a == Pause && j.op != 3 && (j.state == Running || j.state == Queued)) || (a == Resume && j.state == Paused) ||
                              (a == Retry && (j.state == Failed || j.state == Stopped)) || (a == Stop && !finished) || (a == Remove && finished);
            t->setVisible(show);
        }
        shellship_job_clear(&j);
    }
    for (auto it = m_rows.begin(); it != m_rows.end();) {
        if (!seen.contains(it.key())) {
            delete it.value();
            it = m_rows.erase(it);
        } else {
            ++it;
        }
    }
    m_list->setVisible(n > 0);
    m_empty->setVisible(n == 0);
    const int percent = withFraction ? int(fractionSum / withFraction * 100) : -1;
    QString summary;
    if (active > 0)
        summary = active == 1 ? tr("1 transfer") : tr("%1 transfers").arg(active);
    emit summaryChanged(summary, percent);
}
