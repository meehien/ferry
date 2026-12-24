#include "buttonmenu.h"

#include <QIcon>
#include <QKeyEvent>
#include <QMouseEvent>
#include <QPainter>

#include "bridge.h"
#include "layout.h"

namespace {
constexpr const char *Favorite = "favorite", *Site = "site", *Pinned = "pinned";

// The highlight of a button: 2px around its icon.
int box() { return ui::icon() + 2; }
}

QString ButtonMenu::withRoom(const QString &text, int buttons) const {
    // The menu keeps room at the right for keys, as wide as this text.
    const int blank = qMax(1, fontMetrics().horizontalAdvance(QLatin1Char(' ')));
    return text + QLatin1Char('\t') + QString(buttons * (box() + ui::unit() / 2) / blank + 1, QLatin1Char(' '));
}

QAction *ButtonMenu::addFavorite(const QIcon &icon, const QString &text, const QString &id) {
    QAction *a = addAction(icon, withRoom(text, 2));
    a->setProperty(Favorite, id);
    return a;
}

QAction *ButtonMenu::addSite(QAction *before, const QString &text, const QString &label, bool pinned) {
    auto *a = new QAction(QIcon::fromTheme(QStringLiteral("network-server")), withRoom(text, 1), this);
    a->setProperty(Site, label);
    a->setProperty(Pinned, pinned);
    insertAction(before, a);
    return a;
}

QList<ButtonMenu::Button> ButtonMenu::buttons(const QAction *a) {
    if (!a)
        return {};
    if (a->property(Favorite).isValid())
        return {Remove, Edit};
    return a->property(Site).isValid() ? QList<Button>{Pin} : QList<Button>{};
}

// What lights up: 4px less at both ends.
QRect ButtonMenu::line(QAction *a) const { return actionGeometry(a).adjusted(4, 0, -4, 0); }

QRect ButtonMenu::place(QAction *a, Button b) const {
    const QRect r = ui::atEnd(line(a), box(), b == Edit ? 1 : 0);
    return isRightToLeft() ? QRect(line(a).left() + line(a).right() - r.right(), r.top(), r.width(), r.height()) : r;
}

QList<QRect> ButtonMenu::places(QAction *a) const {
    QList<QRect> all{line(a)};
    for (Button b : buttons(a))
        all << place(a, b);
    return all;
}

ButtonMenu::Button ButtonMenu::at(const QPoint &pos) const {
    QAction *a = actionAt(pos);
    for (Button b : buttons(a))
        if (place(a, b).contains(pos))
            return b;
    return None;
}

void ButtonMenu::paintEvent(QPaintEvent *event) {
    QMenu::paintEvent(event);
    QPainter p(this);
    const Button on = at(mapFromGlobal(QCursor::pos()));
    for (QAction *a : actions()) {
        const bool active = a == activeAction(), pinned = a->property(Pinned).toBool();
        // The pin of a pinned one is always there.
        if (!active && !pinned)
            continue;
        for (Button b : buttons(a)) {
            const QRect r = place(a, b);
            if (active && b == on) {
                QColor c = palette().color(QPalette::HighlightedText);
                c.setAlphaF(0.25f);
                p.setPen(Qt::NoPen);
                p.setBrush(c);
                p.setRenderHint(QPainter::Antialiasing);
                p.drawRoundedRect(r, 3, 3);
            }
            const QString icon = b == Edit ? QStringLiteral("document-edit") : b == Remove ? QStringLiteral("window-close") : pinned && active ? QStringLiteral("window-unpin") : QStringLiteral("window-pin");
            QIcon::fromTheme(icon).paint(&p, r.adjusted(2, 2, -2, -2), Qt::AlignCenter, active ? QIcon::Selected : QIcon::Normal);
        }
    }
}

void ButtonMenu::mouseMoveEvent(QMouseEvent *event) {
    QMenu::mouseMoveEvent(event);
    QAction *a = activeAction();
    if (a)
        update(actionGeometry(a));
    const Button b = at(event->position().toPoint());
    setToolTip(b == Edit     ? tr("Edit Favorite")
               : b == Remove ? tr("Remove from Favorites")
               : b == Pin    ? (a && a->property(Pinned).toBool() ? tr("Unpin") : tr("Pin"))
                             : QString());
}

void ButtonMenu::mousePressEvent(QMouseEvent *event) {
    if (at(event->position().toPoint()) == None)
        QMenu::mousePressEvent(event);
}

void ButtonMenu::mouseReleaseEvent(QMouseEvent *event) {
    const QPoint pos = event->position().toPoint();
    if (const Button b = at(pos))
        use(actionAt(pos), b);
    else
        QMenu::mouseReleaseEvent(event);
}

void ButtonMenu::keyPressEvent(QKeyEvent *event) {
    QAction *a = activeAction();
    const Button b = event->key() == Qt::Key_Delete ? Remove : event->key() == Qt::Key_F2 ? Edit : None;
    if (b && buttons(a).contains(b))
        use(a, b);
    else
        QMenu::keyPressEvent(event);
}

void ButtonMenu::use(QAction *a, Button b) {
    if (b == Edit) {
        const QString id = a->property(Favorite).toString();
        close();
        // After the menu has gone.
        QMetaObject::invokeMethod(this, [this, id] { emit editRequested(id); }, Qt::QueuedConnection);
        return;
    }
    if (b == Remove) {
        shellship_remove_favorite(a->property(Favorite).toString().toUtf8().constData());
    } else {
        const bool on = !a->property(Pinned).toBool();
        shellship_site_pin(a->property(Site).toString().toUtf8().constData(), on);
        a->setProperty(Pinned, on);
        update();
    }
    // Later: the entry can go with it.
    QMetaObject::invokeMethod(this, &ButtonMenu::changed, Qt::QueuedConnection);
}
