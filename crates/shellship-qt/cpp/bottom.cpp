#include "bottom.h"

#include <QComboBox>
#include <QHeaderView>
#include <QLabel>
#include <QProgressBar>
#include <QPushButton>
#include <QToolButton>
#include <QTreeWidget>
#include <QVBoxLayout>

#include "layout.h"
#include "look.h"
#include "sheet.h"
#include "window.h"

namespace {

enum Column { What, Progress, Status, Actions };

// Shows what is chosen; what there is to choose is a menu of shellship-ui.
class Chooser : public QComboBox {
public:
    using QComboBox::QComboBox;
    void showPopup() override { bridge::user_panel_button(objectName().toUtf8(), MainWindow::at(this, QPoint(0, height()))); }
};

QStringList idsOf(const bridge::List<bridge::Btn> &all) {
    QStringList l;
    for (const bridge::Btn &b : all)
        l << QString(b.id);
    return l;
}

void clear(QLayout *l) {
    while (QLayoutItem *i = l->takeAt(0)) {
        if (i->widget())
            i->widget()->deleteLater();
        delete i;
    }
}

} // namespace

BottomPanel::BottomPanel(QWidget *parent) : QWidget(parent) {
    auto *layout = new QVBoxLayout(this);
    layout->setContentsMargins(0, 0, 0, 0);
    layout->setSpacing(0);

    auto *bar = new QHBoxLayout();
    bar->setContentsMargins(ui::unit(), ui::unit() / 2, ui::unit(), ui::unit() / 2);
    m_title = new QLabel(this);
    QFont f = m_title->font();
    f.setBold(true);
    m_title->setFont(f);
    bar->addWidget(m_title);
    bar->addStretch(1);
    m_buttons = new QHBoxLayout();
    bar->addLayout(m_buttons);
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
    m_list->header()->resizeSection(Progress, ui::chars(23));
    m_list->header()->setSectionResizeMode(Status, QHeaderView::Stretch);
    m_list->header()->setSectionResizeMode(Actions, QHeaderView::ResizeToContents);
    m_list->header()->setStretchLastSection(false);
    layout->addWidget(m_list, 1);

    m_empty = new QLabel(this);
    m_empty->setAlignment(Qt::AlignCenter);
    m_empty->setEnabled(false);
    layout->addWidget(m_empty, 1);
}

void BottomPanel::show(const bridge::Bottom &b) {
    if (b.panel < b.panels.size)
        m_title->setText(b.panels[b.panel].title);
    showButtons(b.panel_buttons);

    const int count = int(b.jobs.size);
    while (m_list->topLevelItemCount() > count)
        delete m_list->takeTopLevelItem(m_list->topLevelItemCount() - 1);
    for (int i = 0; i < count; ++i) {
        QTreeWidgetItem *row = m_list->topLevelItem(i);
        if (!row)
            row = new QTreeWidgetItem(m_list);
        showJob(row, b.jobs[i]);
    }
    m_list->setVisible(count);
    m_empty->setText(b.panel_empty);
    m_empty->setVisible(!count);
}

void BottomPanel::showButtons(const bridge::List<bridge::Btn> &all) {
    if (const QStringList ids = idsOf(all); ids != m_ids) {
        m_ids = ids;
        clear(m_buttons);
        for (const bridge::Btn &b : all) {
            if (!b.choice.empty()) {
                auto *c = new Chooser(this);
                c->setSizeAdjustPolicy(QComboBox::AdjustToContents);
                auto *label = new QLabel(b.label, this);
                label->setBuddy(c);
                m_buttons->addWidget(label);
                m_buttons->addWidget(c);
                c->setObjectName(b.id);
            } else {
                auto *w = new QPushButton(this);
                w->setFlat(true);
                w->setObjectName(b.id);
                Button::tells(w, [](const QByteArray &id, bridge::At at) { bridge::user_panel_button(id, at); });
                m_buttons->addWidget(w);
            }
        }
    }
    for (int i = 0; i < m_buttons->count(); ++i) {
        QWidget *w = m_buttons->itemAt(i)->widget();
        for (const bridge::Btn &b : all) {
            if (w->objectName() != QString(b.id))
                continue;
            if (auto *button = qobject_cast<QPushButton *>(w))
                Button::set(button, b);
            else if (auto *c = qobject_cast<QComboBox *>(w); c && c->currentText() != QString(b.choice)) {
                c->clear();
                c->addItem(b.choice);
            }
        }
    }
}

void BottomPanel::showJob(QTreeWidgetItem *row, const bridge::Job &j) {
    row->setIcon(What, look::button(j.icon));
    row->setText(What, j.title);
    row->setToolTip(What, j.title);
    row->setText(Status, j.status);
    row->setToolTip(Status, j.status);

    QWidget *holder = m_list->itemWidget(row, Progress);
    if (!holder) {
        // The height of the style, in the middle of the row.
        holder = new QWidget();
        auto *l = new QVBoxLayout(holder);
        l->setContentsMargins(ui::unit(), 0, ui::unit(), 0);
        auto *bar = new QProgressBar(holder);
        bar->setTextVisible(false);
        l->addWidget(bar, 0, Qt::AlignVCenter);
        m_list->setItemWidget(row, Progress, holder);
    }
    auto *bar = holder->findChild<QProgressBar *>();
    bar->setRange(0, j.busy ? 0 : 1000);
    bar->setValue(int(j.fraction * 1000));
    bar->setVisible(j.bar);

    QWidget *buttons = m_list->itemWidget(row, Actions);
    if (const QStringList ids = idsOf(j.buttons); !buttons || buttons->property("ids").toStringList() != ids) {
        buttons = new QWidget();
        buttons->setProperty("ids", ids);
        auto *l = new QHBoxLayout(buttons);
        l->setContentsMargins(0, 0, 0, 0);
        l->setSpacing(0);
        for (const QString &id : ids) {
            auto *t = new QToolButton(buttons);
            t->setObjectName(id);
            t->setAutoRaise(true);
            Button::tells(t, [this, row](const QByteArray &id, bridge::At at) { bridge::user_job(m_list->indexOfTopLevelItem(row), id, at); });
            l->addWidget(t);
        }
        m_list->setItemWidget(row, Actions, buttons);
    }
    for (const bridge::Btn &b : j.buttons)
        Button::set(buttons->findChild<QToolButton *>(b.id), b);
}
