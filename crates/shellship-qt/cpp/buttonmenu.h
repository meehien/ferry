// Every menu, filled by shellship-ui each time it opens. Its entries can have small buttons at their end: favorites are
// edited (F2) and removed (Delete) with them, and connections are pinned. The menu stays open for the last two.
#pragma once

#include <QMenu>

#include "bridge.h"

class ButtonMenu : public QMenu {
    Q_OBJECT
public:
    // `source`: for bridge::menu_items.
    ButtonMenu(uint64_t source, QWidget *parent);
    ~ButtonMenu() override;
    void fill();
    // For the check of the layout: the highlight of a line, and those of the buttons in it.
    Q_INVOKABLE QList<QRect> places(QAction *a) const;

protected:
    void paintEvent(QPaintEvent *event) override;
    void mouseMoveEvent(QMouseEvent *event) override;
    void mousePressEvent(QMouseEvent *event) override;
    void mouseReleaseEvent(QMouseEvent *event) override;
    void keyPressEvent(QKeyEvent *event) override;

private:
    enum Button { None, Edit, Remove, Pin };
    static QList<Button> buttons(const QAction *a);
    void add(const bridge::Item &item);
    void giveUp();
    QString withRoom(const QString &text, int buttons) const;
    QRect line(QAction *a) const;
    QRect place(QAction *a, Button b) const;
    Button at(const QPoint &pos) const;
    void use(QAction *a, Button b);

    uint64_t m_source;
    // The numbers of its entries.
    QList<uint64_t> m_kept;
};
