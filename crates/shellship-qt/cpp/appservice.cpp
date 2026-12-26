#include "appservice.h"

#include <QGuiApplication>
#include <QDBusConnection>
#include <QDBusMessage>
#include <QDBusPendingCallWatcher>
#include <QDBusPendingReply>

#include "bridge.h"
#include "texts.h"
#include "window.h"

namespace {
const QString NAME = QStringLiteral("io.github.meehien.ShellShip");
const QString PATH = QStringLiteral("/io/github/meehien/ShellShip");
const QString IFACE = QStringLiteral("org.freedesktop.Application");
const QString NOTICES = QStringLiteral("org.freedesktop.Notifications");
const QString NOTICES_PATH = QStringLiteral("/org/freedesktop/Notifications");

void openMore(const QStringList &uris) {
    const Texts texts(uris);
    bridge::open_more(texts.list());
}
} // namespace

AppService::AppService(QObject *parent) : QDBusAbstractAdaptor(parent) {
    QDBusConnection::sessionBus().connect(NOTICES, NOTICES_PATH, NOTICES, QStringLiteral("ActionInvoked"), this, SLOT(ActionInvoked(uint, QString)));
}

bool AppService::claim() { return QDBusConnection::sessionBus().registerService(NAME); }

void AppService::forward(const QStringList &uris, bool connect) {
    QDBusMessage m;
    if (connect) {
        m = QDBusMessage::createMethodCall(NAME, PATH, IFACE, QStringLiteral("ActivateAction"));
        m.setArguments({QStringLiteral("connect"), QVariantList(), QVariantMap()});
    } else if (!uris.isEmpty()) {
        m = QDBusMessage::createMethodCall(NAME, PATH, IFACE, QStringLiteral("Open"));
        m.setArguments({uris, QVariantMap()});
    } else {
        m = QDBusMessage::createMethodCall(NAME, PATH, IFACE, QStringLiteral("Activate"));
        m.setArguments({QVariantMap()});
    }
    QDBusConnection::sessionBus().call(m, QDBus::Block, 5000);
}

void AppService::Activate(const QVariantMap &) { MainWindow::the()->present(); }

void AppService::Open(const QStringList &uris, const QVariantMap &) {
    openMore(uris);
    MainWindow::the()->present();
}

// "connect" (the desktop file's action) and "open-location" (as the GTK
// version: one location string).
void AppService::ActivateAction(const QString &name, const QVariantList &parameter, const QVariantMap &) {
    MainWindow::the()->present();
    if (name == QLatin1String("connect"))
        bridge::user_run(name.toUtf8());
    else if (name == QLatin1String("open-location") && !parameter.isEmpty())
        openMore({parameter.first().toString()});
}

void AppService::notify(const QString &text) {
    QDBusMessage m = QDBusMessage::createMethodCall(NOTICES, NOTICES_PATH, NOTICES, QStringLiteral("Notify"));
    const QVariantMap hints{{QStringLiteral("desktop-entry"), NAME}, {QStringLiteral("category"), QStringLiteral("transfer")}};
    m << QCoreApplication::applicationName() << m_shown << NAME << QGuiApplication::applicationDisplayName() << text << QStringList{QStringLiteral("default"), word::SHOW_WINDOW} << hints << -1;
    auto *w = new QDBusPendingCallWatcher(QDBusConnection::sessionBus().asyncCall(m), this);
    connect(w, &QDBusPendingCallWatcher::finished, this, [this, w] {
        const QDBusPendingReply<uint> reply = *w;
        if (reply.isValid())
            m_shown = reply.value();
        w->deleteLater();
    });
}

void AppService::ActionInvoked(uint id, const QString &) {
    if (id == m_shown && id != 0)
        MainWindow::the()->present();
}
