#include "appservice.h"

#include <QDBusConnection>
#include <QDBusMessage>

#include "bridge.h"
#include "mainwindow.h"

namespace {
const QString NAME = QStringLiteral("io.github.meehien.ShellShip");
const QString PATH = QStringLiteral("/io/github/meehien/ShellShip");
const QString IFACE = QStringLiteral("org.freedesktop.Application");
} // namespace

AppService::AppService(QObject *parent) : QDBusAbstractAdaptor(parent) {}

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

void AppService::Activate(const QVariantMap &) {
    if (m_window)
        m_window->present();
}

void AppService::Open(const QStringList &uris, const QVariantMap &) {
    if (!m_window)
        return;
    QStringList locations;
    for (const QString &u : uris) {
        const QString enc = take(shellship_location_from_uri(u.toUtf8().constData()));
        if (!enc.isEmpty())
            locations << enc;
    }
    m_window->openLocations(locations);
    m_window->present();
}

// "connect" (the desktop file's action) and "open-location" (as the GTK
// version: one location string).
void AppService::ActivateAction(const QString &name, const QVariantList &parameter, const QVariantMap &) {
    if (!m_window)
        return;
    m_window->present();
    if (name == QLatin1String("connect"))
        m_window->showConnect();
    else if (name == QLatin1String("open-location") && !parameter.isEmpty())
        Open({parameter.first().toString()}, {});
}
