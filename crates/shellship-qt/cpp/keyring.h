// Saved passwords and passphrases in the desktop keyring (KWallet, GNOME
// Keyring…) through the freedesktop Secret Service over D-Bus, with the same
// attributes as the GTK version, so both find the same secrets.
#pragma once

#include <QObject>
#include <QDBusVariant>
#include <QString>

#include <functional>

#include "bridge.h"

namespace keyring {

bool available();
// Both answer with bridge::answered(req, …). `attributes` are valid during the call.
void lookup(uint64_t req, bridge::List<bridge::Pair> attributes);
void store(uint64_t req, const QString &label, bridge::List<bridge::Pair> attributes, const QString &secret);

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
