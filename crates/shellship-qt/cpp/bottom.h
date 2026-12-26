// The panel below the panes: the transfers.
#pragma once

#include <QWidget>

#include "bridge.h"

class QBoxLayout;
class QLabel;
class QTreeWidget;
class QTreeWidgetItem;

class BottomPanel : public QWidget {
public:
    explicit BottomPanel(QWidget *parent);
    void show(const bridge::Bottom &b);

private:
    void showButtons(const bridge::List<bridge::Btn> &all);
    void showJob(QTreeWidgetItem *row, const bridge::Job &j);

    QBoxLayout *m_buttons;
    QLabel *m_title, *m_empty;
    QTreeWidget *m_list;
    QStringList m_ids;
};
