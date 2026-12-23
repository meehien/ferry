#include "favoritesmenu.h"

#include <QIcon>
#include <QKeyEvent>
#include <QMouseEvent>
#include <QPainter>

#include "bridge.h"
#include "dialogs.h"
#include "layout.h"

QAction *FavoritesMenu::add(const QIcon &icon, const QString &text, const QString &encoded) {
    // The menu keeps room at the right for keys, as wide as this text.
    const int blank = qMax(1, fontMetrics().horizontalAdvance(QLatin1Char(' ')));
    QAction *a = addAction(icon, text + QLatin1Char('\t') + QString(2 * ui::icon() / blank + 1, QLatin1Char(' ')));
    a->setData(encoded);
    return a;
}

QRect FavoritesMenu::place(QAction *a, Button b) const {
    const QRect row = actionGeometry(a);
    const int size = ui::icon();
    const QRect right(row.right() - ui::unit() - size, row.center().y() - size / 2, size, size);
    const QRect r = b == Remove ? right : right.translated(-size - ui::unit() / 2, 0);
    return isRightToLeft() ? QRect(row.left() + row.right() - r.right(), r.top(), size, size) : r;
}

FavoritesMenu::Button FavoritesMenu::at(const QPoint &pos) const {
    QAction *a = actionAt(pos);
    if (!a || a->data().toString().isEmpty())
        return None;
    return place(a, Remove).contains(pos) ? Remove : place(a, Edit).contains(pos) ? Edit : None;
}

void FavoritesMenu::paintEvent(QPaintEvent *event) {
    QMenu::paintEvent(event);
    QAction *a = activeAction();
    if (!a || a->data().toString().isEmpty())
        return;
    QPainter p(this);
    const Button on = at(mapFromGlobal(QCursor::pos()));
    for (Button b : {Edit, Remove}) {
        const QRect r = place(a, b);
        if (b == on) {
            QColor c = palette().color(QPalette::HighlightedText);
            c.setAlphaF(0.25f);
            p.setPen(Qt::NoPen);
            p.setBrush(c);
            p.setRenderHint(QPainter::Antialiasing);
            p.drawRoundedRect(r, 3, 3);
        }
        const int gap = r.width() / 8;
        QIcon::fromTheme(b == Edit ? QStringLiteral("document-edit") : QStringLiteral("window-close")).paint(&p, r.adjusted(gap, gap, -gap, -gap), Qt::AlignCenter, QIcon::Selected);
    }
}

void FavoritesMenu::mouseMoveEvent(QMouseEvent *event) {
    QMenu::mouseMoveEvent(event);
    if (QAction *a = activeAction())
        update(actionGeometry(a));
    const Button b = at(event->position().toPoint());
    setToolTip(b == Edit ? tr("Edit Favorite") : b == Remove ? tr("Remove from Favorites") : QString());
}

void FavoritesMenu::mousePressEvent(QMouseEvent *event) {
    if (at(event->position().toPoint()) == None)
        QMenu::mousePressEvent(event);
}

void FavoritesMenu::mouseReleaseEvent(QMouseEvent *event) {
    const QPoint pos = event->position().toPoint();
    if (const Button b = at(pos))
        use(actionAt(pos), b);
    else
        QMenu::mouseReleaseEvent(event);
}

void FavoritesMenu::keyPressEvent(QKeyEvent *event) {
    QAction *a = activeAction();
    const Button b = event->key() == Qt::Key_Delete ? Remove : event->key() == Qt::Key_F2 ? Edit : None;
    if (b && a && !a->data().toString().isEmpty())
        use(a, b);
    else
        QMenu::keyPressEvent(event);
}

void FavoritesMenu::use(QAction *a, Button b) {
    const QString encoded = a->data().toString();
    if (b == Edit) {
        QWidget *window = parentWidget()->window();
        close();
        // After the menu has gone.
        QMetaObject::invokeMethod(window, [encoded, window] { editFavoriteDialog(encoded, window); }, Qt::QueuedConnection);
        return;
    }
    shellship_set_favorite(encoded.toUtf8().constData(), false);
    emit removed();
}
