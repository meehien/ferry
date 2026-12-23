#include <QDBusArgument>
#include <QDBusConnection>
#include <QDBusConnectionInterface>
#include <QDBusMessage>
#include <QDBusMetaType>
#include <QDBusObjectPath>
#include <QDBusPendingCallWatcher>
#include <QDBusVariant>

#include <functional>
#include <memory>

#include "keyring.h"

#include "bridge.h"

namespace {

const QString BUS = QStringLiteral("org.freedesktop.secrets");
const QString SERVICE = QStringLiteral("/org/freedesktop/secrets");
const QString DEFAULT = QStringLiteral("/org/freedesktop/secrets/aliases/default");
const QString SERVICE_IFACE = QStringLiteral("org.freedesktop.Secret.Service");

// The Secret Service's (oayays): session, parameters, value, content type.
struct Secret {
    QDBusObjectPath session;
    QByteArray parameters;
    QByteArray value;
    QString contentType;
};

using StringMap = QMap<QString, QString>;
using SecretMap = QMap<QDBusObjectPath, Secret>;

} // namespace

Q_DECLARE_METATYPE(Secret)
Q_DECLARE_METATYPE(StringMap)
Q_DECLARE_METATYPE(SecretMap)

QDBusArgument &operator<<(QDBusArgument &a, const Secret &s) {
    a.beginStructure();
    a << s.session << s.parameters << s.value << s.contentType;
    a.endStructure();
    return a;
}

const QDBusArgument &operator>>(const QDBusArgument &a, Secret &s) {
    a.beginStructure();
    a >> s.session >> s.parameters >> s.value >> s.contentType;
    a.endStructure();
    return a;
}

void PromptWaiter::completed(bool dismissed, const QDBusVariant &) {
    m_done(dismissed);
    deleteLater();
}

namespace {

void registerTypes() {
    static bool done = false;
    if (done)
        return;
    done = true;
    qDBusRegisterMetaType<Secret>();
    qDBusRegisterMetaType<StringMap>();
    qDBusRegisterMetaType<SecretMap>();
}

using Reply = std::function<void(const QDBusMessage &)>;

// An asynchronous call; `reply` gets the answer or the error message.
void call(const QString &path, const QString &iface, const QString &method, const QVariantList &args, Reply reply) {
    QDBusMessage m = QDBusMessage::createMethodCall(BUS, path, iface, method);
    m.setArguments(args);
    auto *w = new QDBusPendingCallWatcher(QDBusConnection::sessionBus().asyncCall(m, 30000));
    QObject::connect(w, &QDBusPendingCallWatcher::finished, w, [w, reply] {
        reply(w->reply());
        w->deleteLater();
    });
}

bool failed(const QDBusMessage &m) { return m.type() == QDBusMessage::ErrorMessage; }

// Run a prompt ("/" means none), then `next(dismissed)`.
void runPrompt(const QString &prompt, std::function<void(bool)> next) {
    if (prompt.isEmpty() || prompt == QLatin1String("/")) {
        next(false);
        return;
    }
    auto *waiter = new PromptWaiter(std::move(next));
    QDBusConnection::sessionBus().connect(BUS, prompt, QStringLiteral("org.freedesktop.Secret.Prompt"), QStringLiteral("Completed"), waiter,
                                          SLOT(completed(bool, QDBusVariant)));
    call(prompt, QStringLiteral("org.freedesktop.Secret.Prompt"), QStringLiteral("Prompt"), {QString()}, [](const QDBusMessage &) {});
}

StringMap parseAttributes(const QString &attributes) {
    StringMap map;
    for (const QString &pair : attributes.split(QChar(0x1e), Qt::SkipEmptyParts)) {
        const qsizetype i = pair.indexOf(QChar(0x1f));
        if (i > 0)
            map.insert(pair.left(i), pair.mid(i + 1));
    }
    return map;
}

// A "plain" session (the bus is local; as libsecret and the GTK version do).
void openSession(std::function<void(const QString &session, const QString &error)> next) {
    call(SERVICE, SERVICE_IFACE, QStringLiteral("OpenSession"), {QStringLiteral("plain"), QVariant::fromValue(QDBusVariant(QString()))}, [next](const QDBusMessage &m) {
        if (failed(m) || m.arguments().size() < 2)
            next(QString(), m.errorMessage().isEmpty() ? QStringLiteral("no keyring") : m.errorMessage());
        else
            next(qdbus_cast<QDBusObjectPath>(m.arguments().at(1)).path(), QString());
    });
}

void reply(quint64 req, bool ok, const QString &text) { shellship_secret_reply(req, ok, text.toUtf8().constData()); }

QList<QDBusObjectPath> paths(const QVariant &v) { return qdbus_cast<QList<QDBusObjectPath>>(v); }

void getSecret(quint64 req, const QString &session, const QList<QDBusObjectPath> &items) {
    call(SERVICE, SERVICE_IFACE, QStringLiteral("GetSecrets"), {QVariant::fromValue(items), QVariant::fromValue(QDBusObjectPath(session))}, [req](const QDBusMessage &m) {
        if (failed(m) || m.arguments().isEmpty())
            return reply(req, false, QString());
        const SecretMap secrets = qdbus_cast<SecretMap>(m.arguments().at(0));
        if (secrets.isEmpty())
            return reply(req, false, QString());
        reply(req, true, QString::fromUtf8(secrets.first().value));
    });
}

} // namespace

namespace keyring {

bool available() {
    QDBusConnectionInterface *bus = QDBusConnection::sessionBus().interface();
    if (!bus)
        return false;
    return bus->isServiceRegistered(BUS) || bus->activatableServiceNames().value().contains(BUS);
}

void lookup(quint64 req, const QString &attributes) {
    registerTypes();
    const StringMap attrs = parseAttributes(attributes);
    openSession([req, attrs](const QString &session, const QString &error) {
        if (!error.isEmpty())
            return reply(req, false, QString());
        call(SERVICE, SERVICE_IFACE, QStringLiteral("SearchItems"), {QVariant::fromValue(attrs)}, [req, session](const QDBusMessage &m) {
            if (failed(m) || m.arguments().size() < 2)
                return reply(req, false, QString());
            const QList<QDBusObjectPath> unlocked = paths(m.arguments().at(0));
            const QList<QDBusObjectPath> locked = paths(m.arguments().at(1));
            if (!unlocked.isEmpty())
                return getSecret(req, session, {unlocked.first()});
            if (locked.isEmpty())
                return reply(req, false, QString());
            // Locked (the wallet is closed): unlock, which may ask the user.
            const QList<QDBusObjectPath> item{locked.first()};
            call(SERVICE, SERVICE_IFACE, QStringLiteral("Unlock"), {QVariant::fromValue(item)}, [req, session, item](const QDBusMessage &u) {
                if (failed(u) || u.arguments().size() < 2)
                    return reply(req, false, QString());
                runPrompt(qdbus_cast<QDBusObjectPath>(u.arguments().at(1)).path(), [req, session, item](bool dismissed) {
                    if (dismissed)
                        return reply(req, false, QString());
                    getSecret(req, session, item);
                });
            });
        });
    });
}

void store(quint64 req, const QString &label, const QString &attributes, const QString &secret) {
    registerTypes();
    const StringMap attrs = parseAttributes(attributes);
    openSession([=](const QString &session, const QString &error) {
        if (!error.isEmpty())
            return reply(req, false, error);
        QVariantMap props;
        props.insert(QStringLiteral("org.freedesktop.Secret.Item.Label"), label);
        props.insert(QStringLiteral("org.freedesktop.Secret.Item.Attributes"), QVariant::fromValue(attrs));
        const Secret s{QDBusObjectPath(session), QByteArray(), secret.toUtf8(), QStringLiteral("text/plain")};
        auto create = [=] {
            call(DEFAULT, QStringLiteral("org.freedesktop.Secret.Collection"), QStringLiteral("CreateItem"), {props, QVariant::fromValue(s), true}, [req](const QDBusMessage &m) {
                if (failed(m) || m.arguments().size() < 2)
                    return reply(req, false, m.errorMessage());
                runPrompt(qdbus_cast<QDBusObjectPath>(m.arguments().at(1)).path(), [req](bool dismissed) {
                    reply(req, !dismissed, dismissed ? QStringLiteral("cancelled") : QString());
                });
            });
        };
        // Unlock the default collection first (no-op when open).
        const QList<QDBusObjectPath> coll{QDBusObjectPath(DEFAULT)};
        call(SERVICE, SERVICE_IFACE, QStringLiteral("Unlock"), {QVariant::fromValue(coll)}, [req, create](const QDBusMessage &u) {
            if (failed(u) || u.arguments().size() < 2)
                return create();
            runPrompt(qdbus_cast<QDBusObjectPath>(u.arguments().at(1)).path(), [req, create](bool dismissed) {
                if (dismissed)
                    return reply(req, false, QStringLiteral("the keyring stayed locked"));
                create();
            });
        });
    });
}

} // namespace keyring

namespace keyring {

QString keyAttributes(const QString &path) {
    return QStringLiteral("application") + QChar(0x1f) + QStringLiteral("shellship") + QChar(0x1e) + QStringLiteral("ssh-key") + QChar(0x1f) + path;
}

// What was saved when ShellShip was called ShellShip, see shellship_core::renamed.
static StringMap olderAttributes(StringMap map) {
    map[QStringLiteral("application")] = QStringLiteral("shellship");
    if (map.contains(QStringLiteral("ssh-key")))
        map[QStringLiteral("ssh-key")].replace(QLatin1String("shellship"), QLatin1String("shellship")).replace(QLatin1String("ShellShip"), QLatin1String("ShellShip"));
    return map;
}

// All items with these attributes, open and locked, also the older ones.
static void find(const QString &attributes, std::function<void(QList<QDBusObjectPath>)> next) {
    const StringMap now = parseAttributes(attributes);
    auto search = [](const StringMap &map, std::function<void(QList<QDBusObjectPath>)> found) {
        call(SERVICE, SERVICE_IFACE, QStringLiteral("SearchItems"), {QVariant::fromValue(map)}, [found](const QDBusMessage &m) {
            const bool ok = !failed(m) && m.arguments().size() >= 2;
            found(ok ? paths(m.arguments().at(0)) + paths(m.arguments().at(1)) : QList<QDBusObjectPath>());
        });
    };
    search(now, [=](const QList<QDBusObjectPath> &items) {
        search(olderAttributes(now), [=](const QList<QDBusObjectPath> &older) { next(items + older); });
    });
}

void has(const QString &attributes, std::function<void(bool)> done) {
    registerTypes();
    if (!available())
        return done(false);
    find(attributes, [done](const QList<QDBusObjectPath> &items) { done(!items.isEmpty()); });
}

void forget(const QString &attributes, std::function<void(int)> done) {
    registerTypes();
    find(attributes, [done](const QList<QDBusObjectPath> &items) {
        if (items.isEmpty())
            return done(0);
        auto remaining = std::make_shared<int>(items.size());
        for (const QDBusObjectPath &item : items) {
            call(item.path(), QStringLiteral("org.freedesktop.Secret.Item"), QStringLiteral("Delete"), {}, [done, remaining, n = int(items.size())](const QDBusMessage &d) {
                auto finish = [done, remaining, n] {
                    if (--*remaining == 0)
                        done(n);
                };
                if (failed(d) || d.arguments().isEmpty())
                    return finish();
                runPrompt(qdbus_cast<QDBusObjectPath>(d.arguments().at(0)).path(), [finish](bool) { finish(); });
            });
        }
    });
}

} // namespace keyring
