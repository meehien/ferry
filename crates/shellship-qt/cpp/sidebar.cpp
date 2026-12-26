#include "sidebar.h"

#include <QApplication>
#include <QScrollBar>

#include "layout.h"
#include "look.h"
#include "window.h"

namespace {
constexpr int Number = Qt::UserRole;
}

Sidebar::Sidebar(QWidget *parent) : QTreeWidget(parent) {
    setHeaderHidden(true);
    setRootIsDecorated(false);
    setIndentation(8);
    setFrameShape(QFrame::NoFrame);
    setIconSize(QSize(ui::icon(), ui::icon()));
    setMinimumWidth(ui::chars(22));
    setContextMenuPolicy(Qt::CustomContextMenu);
    connect(this, &QTreeWidget::itemClicked, this, [](QTreeWidgetItem *i) {
        if (i->parent())
            bridge::user_place(i->data(0, Number).toULongLong(), QApplication::keyboardModifiers() & Qt::ControlModifier);
    });
    connect(this, &QWidget::customContextMenuRequested, this, [this](const QPoint &pos) {
        if (const QTreeWidgetItem *i = itemAt(pos); i && i->parent())
            bridge::user_place_menu(i->data(0, Number).toULongLong(), MainWindow::at(viewport(), pos));
    });
}

// Open again it marks nothing.
void Sidebar::showEvent(QShowEvent *event) {
    setCurrentItem(nullptr);
    QTreeWidget::showEvent(event);
}

void Sidebar::show(const bridge::List<bridge::Place> &places) {
    const int at = verticalScrollBar()->value();
    clear();
    QTreeWidgetItem *section = nullptr;
    quint64 n = 0;
    for (const bridge::Place &p : places) {
        QTreeWidgetItem *i;
        if (p.header) {
            i = section = new QTreeWidgetItem(this);
            i->setFlags(Qt::ItemIsEnabled);
            QFont f = i->font(0);
            f.setBold(true);
            i->setFont(0, f);
        } else {
            i = new QTreeWidgetItem(section);
            i->setIcon(0, p.colour ? look::dot(look::colour(p.colour)) : look::named(p.icon, look::colour(p.tint)));
            i->setToolTip(0, p.detail);
        }
        i->setText(0, p.title);
        i->setData(0, Number, n++);
    }
    expandAll();
    verticalScrollBar()->setValue(at);
}
