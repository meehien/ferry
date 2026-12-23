#include "transfers.h"

#include <QActionGroup>
#include <QComboBox>
#include <QHBoxLayout>
#include <QHeaderView>
#include <QLabel>
#include <QMenu>
#include <QProgressBar>
#include <QPushButton>
#include <QScrollBar>
#include <QSignalBlocker>
#include <QToolButton>
#include <QTreeWidget>
#include <QVBoxLayout>

#include "bridge.h"
#include "dialogs.h"
#include "hub.h"
#include "layout.h"
#include "logwindow.h"

namespace {

enum Column { What, Progress, Status, Actions };
enum Action { Pause = 0, Resume = 1, Stop = 2, Retry = 3, Remove = 4, StartNow = 5, Errors = 100, More = 101 };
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
    bar->setContentsMargins(ui::unit(), ui::unit() / 2, ui::unit(), ui::unit() / 2);
    auto *title = new QLabel(QStringLiteral("<b>%1</b>").arg(tr("Transfers")), this);
    title->setTextFormat(Qt::RichText);
    bar->addWidget(title);
    bar->addStretch(1);
    auto *whenDone = new QLabel(tr("When all are done:"), this);
    bar->addWidget(whenDone);
    m_then = new QComboBox(this);
    m_then->setSizeAdjustPolicy(QComboBox::AdjustToContents);
    whenDone->setBuddy(m_then);
    fillThen();
    connect(m_then, &QComboBox::activated, this, [](int n) { shellship_then_choose(n); });
    bar->addWidget(m_then);
    auto *log = new QPushButton(QIcon::fromTheme(QStringLiteral("view-list-text")), tr("Log"), this);
    log->setFlat(true);
    const auto tip = [log] { log->setToolTip(take(shellship_tip(tr("Log").toUtf8().constData(), "show-log"))); };
    tip();
    connect(log, &QPushButton::clicked, this, [this] { LogWindow::present(window()); });
    bar->addWidget(log);
    // The first entry tells what the settings say.
    connect(Hub::instance(), &Hub::settingsChanged, this, [this, tip](const QString &kind) {
        if (kind == QLatin1String("Transfers"))
            fillThen();
        if (kind == QLatin1String("Keys"))
            tip();
    });
    m_pauseAll = new QPushButton(QIcon::fromTheme(QStringLiteral("media-playback-pause")), tr("Pause All"), this);
    m_pauseAll->setFlat(true);
    connect(m_pauseAll, &QPushButton::clicked, this, [this] {
        shellship_jobs_pause_all(!m_paused);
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
    m_list->setIconSize(QSize(ui::icon(), ui::icon()));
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
    r->setIcon(What, QIcon::fromTheme(op >= 4 ? QStringLiteral("package-x-generic") : op == 3 ? QStringLiteral("document-properties") : op == 2 ? QStringLiteral("edit-delete") : op == 1 ? QStringLiteral("edit-cut") : QStringLiteral("edit-copy")));
    auto *bar = new QProgressBar();
    bar->setTextVisible(false);

    bar->setRange(0, 1000);
    // The style's own height, centred in the row.
    auto *holder = new QWidget();
    auto *hl = new QVBoxLayout(holder);
    hl->setContentsMargins(ui::unit(), 0, ui::unit(), 0);
    hl->addWidget(bar, 0, Qt::AlignVCenter);
    m_list->setItemWidget(r, Progress, holder);
    auto *buttons = new QWidget();
    auto *bl = new QHBoxLayout(buttons);
    bl->setContentsMargins(0, 0, 0, 0);
    bl->setSpacing(0);
    struct B { const char *icon; QString tip; int action; };
    for (const B &b : {B{"view-list-text", tr("Show All Errors"), Errors}, B{"media-skip-forward", tr("Start Now"), StartNow}, B{"media-playback-pause", tr("Pause"), Pause}, B{"media-playback-start", tr("Resume"), Resume},
                       B{"view-refresh", tr("Retry"), Retry}, B{"overflow-menu", tr("Order and Speed"), More},
                       B{"media-playback-stop", tr("Stop"), Stop}, B{"edit-clear", tr("Remove from List"), Remove}}) {
        QToolButton *t = actionButton(b.icon, b.tip);
        t->setObjectName(QString::number(b.action));
        const int action = b.action;
        connect(t, &QToolButton::clicked, this, [this, id, action, t] {
            if (action == Errors)
                showErrors(take(shellship_job_errors(id)), window());
            else if (action == More)
                showMenu(id, t->mapToGlobal(QPoint(0, t->height())));
            else
                shellship_job_action(id, action);
        });
        bl->addWidget(t);
    }
    m_list->setItemWidget(r, Actions, buttons);
    m_rows.insert(id, r);
    return r;
}

void TransfersPanel::fillThen() {
    const QSignalBlocker quiet(m_then);
    m_then->clear();
    m_then->addItems(take(shellship_then_labels()).split(QLatin1Char('\n')));
    m_then->setCurrentIndex(shellship_then());
}

void TransfersPanel::showMenu(quint64 id, const QPoint &at) {
    // The rows can be made again while it is open: it belongs to the panel.
    QMenu menu(this);
    QMenu *limits = nullptr;
    auto *group = new QActionGroup(&menu);
    for (const QString &line : take(shellship_job_menu(id)).split(QChar(0x1e), Qt::SkipEmptyParts)) {
        const QStringList f = line.split(QChar(0x1f));
        const bool limit = !f.value(2).isEmpty();
        if (limit && !limits)
            limits = new QMenu(tr("Speed Limit"), &menu);
        QAction *a = (limit ? limits : &menu)->addAction(f.value(1));
        a->setData(f.value(0));
        if (limit) {
            a->setCheckable(true);
            a->setChecked(f.value(2) == QLatin1String("1"));
            group->addAction(a);
        }
    }
    if (limits) {
        menu.addSeparator();
        menu.addMenu(limits);
    }
    if (const QAction *a = menu.exec(at))
        shellship_job_act(id, a->data().toString().toUtf8().constData());
}

void TransfersPanel::update() {
    const quint32 n = shellship_job_count();
    QList<quint64> order;
    for (quint32 i = 0; i < n; ++i)
        order << shellship_job_id(i);
    const int scrolled = m_list->verticalScrollBar()->value();
    const bool again = order != m_order;
    if (again) {
        // A row that moves would lose its widgets.
        m_list->clear();
        m_rows.clear();
        m_order = order;
    }
    int active = 0, paused = 0, others = 0;
    double fractionSum = 0;
    int withFraction = 0;
    for (quint32 i = 0; i < n; ++i) {
        ShellShipJob j{};
        if (!shellship_job(i, &j))
            continue;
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
        bar->setVisible(!j.waits);
        if (j.state == Paused)
            ++paused;
        else if (!finished)
            ++others;
        if (!finished && !(j.waits && j.state == Paused)) {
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
            const bool show = (a == Errors && j.errors > 1) || (a == StartNow && j.state == Queued) || (a == Pause && (j.state == Queued || (j.op < 3 && j.state == Running))) || (a == Resume && j.state == Paused) ||
                              (a == Retry && (j.state == Failed || j.state == Stopped)) || (a == Stop && !finished && !j.waits) || (a == Remove && (finished || j.waits)) ||
                              (a == More && !finished && (j.waits || j.op < 2));
            t->setVisible(show);
        }
        shellship_job_clear(&j);
    }
    if (again) {
        m_list->doItemsLayout();
        m_list->verticalScrollBar()->setValue(scrolled);
    }
    // It is over after one time.
    if (m_then->currentIndex() != shellship_then())
        m_then->setCurrentIndex(shellship_then());
    if (m_paused != (paused > 0 && others == 0)) {
        m_paused = !m_paused;
        m_pauseAll->setText(m_paused ? tr("Resume All") : tr("Pause All"));
        m_pauseAll->setIcon(QIcon::fromTheme(m_paused ? QStringLiteral("media-playback-start") : QStringLiteral("media-playback-pause")));
    }
    m_list->setVisible(n > 0);
    m_empty->setVisible(n == 0);
    const int percent = withFraction ? int(fractionSum / withFraction * 100) : -1;
    QString summary;
    if (active > 0)
        summary = active == 1 ? tr("1 transfer") : tr("%1 transfers").arg(active);
    else if (paused > 0)
        summary = tr("%1 paused").arg(paused);
    emit summaryChanged(summary, percent);
}
