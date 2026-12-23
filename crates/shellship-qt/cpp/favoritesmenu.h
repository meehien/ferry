// The menu of the favorites. Its entries can be edited and removed in place, with the two small buttons at the end of the
// one under the pointer, or with F2 and Delete.
#pragma once

#include <QMenu>

class FavoritesMenu : public QMenu {
    Q_OBJECT
public:
    using QMenu::QMenu;
    // `encoded`: its location.
    QAction *add(const QIcon &icon, const QString &text, const QString &encoded);

signals:
    void removed();

protected:
    void paintEvent(QPaintEvent *event) override;
    void mouseMoveEvent(QMouseEvent *event) override;
    void mousePressEvent(QMouseEvent *event) override;
    void mouseReleaseEvent(QMouseEvent *event) override;
    void keyPressEvent(QKeyEvent *event) override;

private:
    enum Button { None, Edit, Remove };
    QRect place(QAction *a, Button b) const;
    Button at(const QPoint &pos) const;
    void use(QAction *a, Button b);
};
