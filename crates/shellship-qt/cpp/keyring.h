// Saved passwords and passphrases in the desktop keyring (KWallet, GNOME
// Keyring…) through the freedesktop Secret Service over D-Bus, with the same
// attributes as the GTK version, so both find the same secrets.
#pragma once

#include <QObject>
#include <QDBusVariant>
#include <QString>

#include <functional>

namespace keyring {

bool available();
// `attributes`: "key\x1fvalue" pairs joined by "\x1e". Answers with shellship_secret_reply(req, …).
void lookup(quint64 req, const QString &attributes);
void store(quint64 req, const QString &label, const QString &attributes, const QString &secret);

} // namespace keyring

// Waits for a Secret Service prompt's Completed signal.
class PromptWaiter : public QObject {
    Q_OBJECT
public:
    explicit PromptWaiter(std::function<void(bool dismissed)> done) : m_done(std::move(done)) {}
public slots:
    void completed(bool dismissed, const QDBusVariant &result);

private:
    std::function<void(bool)> m_done;
};
