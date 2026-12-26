#include <QCoreApplication>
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

StringMap mapOf(bridge::List<bridge::Pair> attributes) {
    StringMap map;
    for (const bridge::Pair &p : attributes)
        map.insert(p.name, p.value);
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

// What was found: nothing, or the secret.
void found(uint64_t req, const QString &secret = QString()) { bridge::answered(req, secret.isNull() ? bridge::Text() : bridge::Text(secret.toUtf8())); }
// It is kept, or what was in the way.
void kept(uint64_t req, const QString &problem = QString()) { found(req, problem); }

QList<QDBusObjectPath> paths(const QVariant &v) { return qdbus_cast<QList<QDBusObjectPath>>(v); }

void getSecret(uint64_t req, const QString &session, const QList<QDBusObjectPath> &items) {
    call(SERVICE, SERVICE_IFACE, QStringLiteral("GetSecrets"), {QVariant::fromValue(items), QVariant::fromValue(QDBusObjectPath(session))}, [req](const QDBusMessage &m) {
        if (failed(m) || m.arguments().isEmpty())
            return found(req);
        const SecretMap secrets = qdbus_cast<SecretMap>(m.arguments().at(0));
        if (secrets.isEmpty())
            return found(req);
        found(req, QString::fromUtf8(secrets.first().value));
    });
}

} // namespace

namespace keyring {

static void find(uint64_t req, const StringMap &attrs);
static void keep(uint64_t req, const QString &label, const StringMap &attrs, const QString &secret);

bool available() {
    QDBusConnectionInterface *bus = QDBusConnection::sessionBus().interface();
    if (!bus)
        return false;
    return bus->isServiceRegistered(BUS) || bus->activatableServiceNames().value().contains(BUS);
}

// It is asked for on a thread that waits, and the answers of D-Bus come to a thread with an event loop.
static void onMain(std::function<void()> f) {
    QMetaObject::invokeMethod(qApp, std::move(f), Qt::QueuedConnection);
}

void lookup(uint64_t req, bridge::List<bridge::Pair> attributes) {
    onMain([req, attrs = mapOf(attributes)] { find(req, attrs); });
}

void store(uint64_t req, const QString &label, bridge::List<bridge::Pair> attributes, const QString &secret) {
    onMain([=, attrs = mapOf(attributes)] { keep(req, label, attrs, secret); });
}

static void find(uint64_t req, const StringMap &attrs) {
    registerTypes();
    openSession([req, attrs](const QString &session, const QString &error) {
        if (!error.isEmpty())
            return found(req);
        call(SERVICE, SERVICE_IFACE, QStringLiteral("SearchItems"), {QVariant::fromValue(attrs)}, [req, session](const QDBusMessage &m) {
            if (failed(m) || m.arguments().size() < 2)
                return found(req);
            const QList<QDBusObjectPath> unlocked = paths(m.arguments().at(0));
            const QList<QDBusObjectPath> locked = paths(m.arguments().at(1));
            if (!unlocked.isEmpty())
                return getSecret(req, session, {unlocked.first()});
            if (locked.isEmpty())
                return found(req);
            // Locked (the wallet is closed): unlock, which may ask the user.
            const QList<QDBusObjectPath> item{locked.first()};
            call(SERVICE, SERVICE_IFACE, QStringLiteral("Unlock"), {QVariant::fromValue(item)}, [req, session, item](const QDBusMessage &u) {
                if (failed(u) || u.arguments().size() < 2)
                    return found(req);
                runPrompt(qdbus_cast<QDBusObjectPath>(u.arguments().at(1)).path(), [req, session, item](bool dismissed) {
                    if (dismissed)
                        return found(req);
                    getSecret(req, session, item);
                });
            });
        });
    });
}

static void keep(uint64_t req, const QString &label, const StringMap &attrs, const QString &secret) {
    registerTypes();
    openSession([=](const QString &session, const QString &error) {
        if (!error.isEmpty())
            return kept(req, error);
        QVariantMap props;
        props.insert(QStringLiteral("org.freedesktop.Secret.Item.Label"), label);
        props.insert(QStringLiteral("org.freedesktop.Secret.Item.Attributes"), QVariant::fromValue(attrs));
        const Secret s{QDBusObjectPath(session), QByteArray(), secret.toUtf8(), QStringLiteral("text/plain")};
        auto create = [=] {
            call(DEFAULT, QStringLiteral("org.freedesktop.Secret.Collection"), QStringLiteral("CreateItem"), {props, QVariant::fromValue(s), true}, [req](const QDBusMessage &m) {
                if (failed(m) || m.arguments().size() < 2)
                    return kept(req, m.errorMessage());
                runPrompt(qdbus_cast<QDBusObjectPath>(m.arguments().at(1)).path(), [req](bool dismissed) {
                    kept(req, dismissed ? QStringLiteral("cancelled") : QString());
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
                    return kept(req, QStringLiteral("the keyring stayed locked"));
                create();
            });
        });
    });
}

} // namespace keyring
