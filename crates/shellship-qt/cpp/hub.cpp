#include "hub.h"

#include <QPointer>

Hub *Hub::instance() {
    static Hub hub;
    return &hub;
}

quint64 Hub::request(QObject *owner, std::function<void(const QString &)> done) {
    const quint64 id = m_next++;
    m_pending.insert(id, {owner, std::move(done)});
    if (owner) {
        // Forget it when the owner goes (a closed dialog).
        connect(owner, &QObject::destroyed, this, [this, id] { m_pending.remove(id); });
    }
    return id;
}

void Hub::finish(quint64 req, const QString &result) {
    auto it = m_pending.find(req);
    if (it == m_pending.end())
        return;
    const Pending p = it.value();
    m_pending.erase(it);
    p.done(result);
}
