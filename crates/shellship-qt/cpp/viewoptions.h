// How the folder of a tab is shown: all its options (views.rs), active at once.
#pragma once

#include <QDialog>

class QPushButton;

class ViewOptions : public QDialog {
    Q_OBJECT
public:
    ViewOptions(quint64 tab, QWidget *parent);

private:
    void reload();
    void applyToAll();

    QPushButton *m_back;
};
