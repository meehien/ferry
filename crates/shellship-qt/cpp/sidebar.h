// Places, servers, disks and tags, as in Dolphin's panel.
#pragma once

#include <QTreeWidget>

#include "bridge.h"

class Sidebar : public QTreeWidget {
public:
    explicit Sidebar(QWidget *parent);
    void show(const bridge::List<bridge::Place> &places);

protected:
    void showEvent(QShowEvent *event) override;
};
