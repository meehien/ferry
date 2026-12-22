// Results that arrive later from the Rust side, routed to whoever asked:
// requests with a callback (SHELLSHIP_EVENT_DONE, SHELLSHIP_EVENT_LISTED), and
// app-wide notices as signals (keys changed, compare finished).
#pragma once

#include <QHash>
#include <QObject>

#include <functional>

class Hub : public QObject {
    Q_OBJECT
public:
    static Hub *instance();

    // A request id whose result (SHELLSHIP_EVENT_DONE text after "req\t", or a
    // SHELLSHIP_EVENT_LISTED error, empty on success) goes to `done`, once.
    // `owner`: no call after it is gone.
    quint64 request(QObject *owner, std::function<void(const QString &)> done);
    void finish(quint64 req, const QString &result);

signals:
    void keysChanged(const QString &text);
    void syncDone(const QString &error);
    // New lines in a log that is followed: 0 transfers, 1 connections.
    void logChanged(int which);
    // Which kind: a settings::Change of shellship-model ("Theme", "Browsing", ...).
    void settingsChanged(const QString &kind);

private:
    struct Pending {
        QObject *owner;
        std::function<void(const QString &)> done;
    };
    QHash<quint64, Pending> m_pending;
    quint64 m_next = 1;
};
