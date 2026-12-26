#include "buttonmenu.h"

#include <QActionGroup>
#include <QApplication>
#include <QIcon>
#include <QKeyEvent>
#include <QMouseEvent>
#include <QPainter>

#include "layout.h"
#include "look.h"

namespace {
constexpr const char *Edits = "edits", *Removes = "removes", *Pins = "pins", *Pinned = "pinned";

// The name that ShellShipStyle has for it.
QString groupName(bridge::GroupStyle style) {
    switch (style) {
    case bridge::GroupStyle::Shaded:
        return QStringLiteral("shaded");
    case bridge::GroupStyle::Tree:
        return QStringLiteral("tree");
    case bridge::GroupStyle::Blocks:
        return QStringLiteral("blocks");
    }
    return {};
}

// The highlight of a button: 2px around its icon.
int box() { return ui::icon() + 2; }
}

QString ButtonMenu::withRoom(const QString &text, int buttons) const {
    // The menu keeps room at the right for keys, as wide as this text.
    const int blank = qMax(1, fontMetrics().horizontalAdvance(QLatin1Char(' ')));
    return text + QLatin1Char('\t') + QString(buttons * (box() + ui::unit() / 2) / blank + 1, QLatin1Char(' '));
}

ButtonMenu::ButtonMenu(uint64_t source, QWidget *parent) : QMenu(parent), m_source(source) {
    connect(this, &QMenu::aboutToShow, this, &ButtonMenu::fill);
}

ButtonMenu::~ButtonMenu() {
    giveUp();
    bridge::menu_gone({&m_source, 1});
}

void ButtonMenu::giveUp() {
    clear();
    for (ButtonMenu *m : findChildren<ButtonMenu *>(Qt::FindDirectChildrenOnly))
        m->deleteLater();
    bridge::menu_gone({m_kept.constData(), uintptr_t(m_kept.size())});
    m_kept.clear();
}

void ButtonMenu::fill() {
    giveUp();
    bridge::menu_items(m_source, this, [](void *to, const bridge::Item *item) { static_cast<ButtonMenu *>(to)->add(*item); });
}

void ButtonMenu::add(const bridge::Item &item) {
    QString label = item.label;
    label.replace(QLatin1Char('&'), QLatin1String("&&"));
    const auto entry = [&] {
        const int own = (item.edit != 0) + (item.remove != 0) + (item.pin != 0);
        const QString keys = item.keys;
        auto *a = new QAction(own ? withRoom(label, own) : keys.isEmpty() ? label : label + QLatin1Char('\t') + keys, this);
        a->setIcon(item.dot         ? look::dot(look::colour(item.dot))
                   : item.picture.size ? look::named(item.picture, look::colour(item.picture_colour))
                                    : look::action(item.id));
        a->setEnabled(item.enabled);
        for (const auto &[name, id] : {std::pair(Edits, item.edit), std::pair(Removes, item.remove), std::pair(Pins, item.pin)})
            if (id != 0) {
                a->setProperty(name, qulonglong(id));
                m_kept << id;
            }
        a->setProperty(Pinned, item.pinned);
        if (item.on != bridge::Check::None) {
            a->setCheckable(true);
            if (item.radio) {
                // One group between two lines.
                QActionGroup *group = actions().isEmpty() ? nullptr : actions().last()->actionGroup();
                (group ? group : new QActionGroup(this))->addAction(a);
            }
            a->setChecked(item.on == bridge::Check::On);
        }
        addAction(a);
        return a;
    };
    QAction *a = nullptr;
    switch (item.kind) {
    case bridge::ItemKind::Do: {
        a = entry();
        const uint64_t what = item.what;
        m_kept << what;
        // After the menu has gone.
        connect(a, &QAction::triggered, this, [what] { bridge::menu_use(what); });
        break;
    }
    case bridge::ItemKind::Sub: {
        a = entry();
        a->setMenu(new ButtonMenu(item.what, this));
        break;
    }
    case bridge::ItemKind::Line:
        addSeparator();
        return;
    case bridge::ItemKind::Gap:
        // The style draws the groups apart.
        return;
    case bridge::ItemKind::Heading:
        if (!item.group) {
            addSection(label);
            return;
        }
        a = addAction(label);
        a->setEnabled(false);
        a->setProperty("heading", true);
        break;
    }
    if (item.group) {
        a->setProperty("group", groupName(item.group->style));
        a->setProperty("first", item.group->first);
        a->setProperty("last", item.group->last);
    }
}

QList<ButtonMenu::Button> ButtonMenu::buttons(const QAction *a) {
    QList<Button> all;
    if (a && a->property(Removes).isValid())
        all << Remove;
    if (a && a->property(Edits).isValid())
        all << Edit;
    if (a && a->property(Pins).isValid())
        all << Pin;
    return all;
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
    setToolTip(b == Edit     ? word::EDIT_FAVORITE
               : b == Remove ? word::REMOVE_FAVORITE
               : b == Pin    ? (a && a->property(Pinned).toBool() ? word::UNPIN : word::PIN)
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
    const uint64_t id = a->property(b == Edit ? Edits : b == Remove ? Removes : Pins).toULongLong();
    if (b == Edit) {
        // All of them, from the last one on.
        while (auto *open = qobject_cast<QMenu *>(QApplication::activePopupWidget()))
            open->close();
        // The menu that is gone gives its numbers up later.
        bridge::menu_use(id);
        return;
    }
    bridge::menu_use(id);
    // Later: this is called by one of the entries.
    QMetaObject::invokeMethod(this, &ButtonMenu::fill, Qt::QueuedConnection);
}
