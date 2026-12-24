// A menu whose entries can have small buttons at their end: favorites are edited (F2) and removed (Delete) with them,
// and connections are pinned. The menu stays open for the last two.
#pragma once

#include <QMenu>

class ButtonMenu : public QMenu {
    Q_OBJECT
public:
    using QMenu::QMenu;
    // `id`: of the favorite.
    QAction *addFavorite(const QIcon &icon, const QString &text, const QString &id);
    // A connection, in front of `before` (null: at the end).
    QAction *addSite(QAction *before, const QIcon &icon, const QString &text, const QString &label, bool pinned);
    // For the check of the layout: the highlight of a line, and those of the buttons in it.
    Q_INVOKABLE QList<QRect> places(QAction *a) const;

signals:
    // Something was removed or pinned.
    void changed();
    void editRequested(const QString &id);

protected:
    void paintEvent(QPaintEvent *event) override;
    void mouseMoveEvent(QMouseEvent *event) override;
    void mousePressEvent(QMouseEvent *event) override;
    void mouseReleaseEvent(QMouseEvent *event) override;
    void keyPressEvent(QKeyEvent *event) override;

private:
    enum Button { None, Edit, Remove, Pin };
    static QList<Button> buttons(const QAction *a);
    QString withRoom(const QString &text, int buttons) const;
    QRect line(QAction *a) const;
    QRect place(QAction *a, Button b) const;
    Button at(const QPoint &pos) const;
    void use(QAction *a, Button b);
};
