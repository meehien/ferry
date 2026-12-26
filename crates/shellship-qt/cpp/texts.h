// Texts for a call to the Rust half, which reads them during the call.
#pragma once

#include <QStringList>

#include "bridge.h"

class Texts {
public:
    explicit Texts(const QStringList &all) {
        for (const QString &t : all)
            m_bytes << t.toUtf8();
        for (const QByteArray &b : std::as_const(m_bytes))
            m_texts << bridge::Text(b);
    }
    bridge::List<bridge::Text> list() const { return {m_texts.constData(), uintptr_t(m_texts.size())}; }

private:
    QList<QByteArray> m_bytes;
    QList<bridge::Text> m_texts;
};
