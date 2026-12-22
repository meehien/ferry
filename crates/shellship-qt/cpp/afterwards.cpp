#include "afterwards.h"

#include <QDBusConnection>
#include <QDBusMessage>
#include <QDBusPendingCallWatcher>
#include <QDBusPendingReply>
#include <QPushButton>
#include <QTimer>

#include "bridge.h"
#include "mainwindow.h"
#include "messagebox.h"

namespace {
const QString SERVICE = QStringLiteral("org.freedesktop.Notifications");
const QString PATH = QStringLiteral("/org/freedesktop/Notifications");
constexpr QChar FieldEnd(0x1f);
} // namespace

Afterwards *Afterwards::of(MainWindow *window) {
    if (auto *a = window->findChild<Afterwards *>())
        return a;
    return new Afterwards(window);
}

Afterwards::Afterwards(MainWindow *window) : QObject(window), m_window(window) {
    QDBusConnection::sessionBus().connect(SERVICE, PATH, SERVICE, QStringLiteral("ActionInvoked"), this, SLOT(clicked(uint, QString)));
}

void Afterwards::ended(bool failed, int then, const QString &text) {
    if (!text.isEmpty() && !m_window->isActiveWindow())
        notify(failed, text);
    if (shellship_then_seconds(then) > 0)
        // After the present event: the question has its own event loop.
        QTimer::singleShot(0, this, [this, then] { ask(then); });
    else
        shellship_then_do(then);
}

void Afterwards::notify(bool failed, const QString &text) {
    QDBusMessage m = QDBusMessage::createMethodCall(SERVICE, PATH, SERVICE, QStringLiteral("Notify"));
    const QVariantMap hints{{QStringLiteral("desktop-entry"), QStringLiteral("io.github.meehien.ShellShip")}, {QStringLiteral("category"), failed ? QStringLiteral("transfer.error") : QStringLiteral("transfer.complete")}};
    // In place of the last one.
    m << QStringLiteral("ShellShip") << m_shown << QStringLiteral("io.github.meehien.ShellShip") << QStringLiteral("ShellShip") << text << QStringList{QStringLiteral("default"), tr("Show ShellShip")} << hints << -1;
    auto *w = new QDBusPendingCallWatcher(QDBusConnection::sessionBus().asyncCall(m), this);
    connect(w, &QDBusPendingCallWatcher::finished, this, [this, w] {
        const QDBusPendingReply<uint> reply = *w;
        if (reply.isValid())
            m_shown = reply.value();
        w->deleteLater();
    });
}

void Afterwards::clicked(uint id, const QString &) {
    if (id == m_shown && id != 0)
        m_window->present();
}

void Afterwards::ask(int then) {
    uint left = shellship_then_seconds(then);
    const QStringList q = take(shellship_then_question(then, left)).split(FieldEnd);
    MessageBox box(QMessageBox::Question, QStringLiteral("ShellShip"), QString(), QMessageBox::Cancel, m_window);
    box.setHeading(q.value(0));
    box.setInformativeText(q.value(1));
    QPushButton *now = box.addButton(q.value(2), QMessageBox::AcceptRole);
    box.setDefaultButton(QMessageBox::Cancel);
    QTimer timer;
    connect(&timer, &QTimer::timeout, &box, [&] {
        if (--left == 0)
            now->click();
        else
            box.setInformativeText(take(shellship_then_question(then, left)).section(FieldEnd, 1, 1));
    });
    timer.start(1000);
    box.exec();
    if (box.clickedButton() == now)
        shellship_then_do(then);
}
