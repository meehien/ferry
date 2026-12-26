// ShellShip on the session bus as io.github.meehien.ShellShip, with the freedesktop
// org.freedesktop.Application interface the GTK version has: launchers
// activate it, "Open in ShellShip" and `shellship PATH` open locations in the running
// window, and `shellship --connect` opens the Connect dialog.
#pragma once

#include <QDBusAbstractAdaptor>
#include <QStringList>
#include <QVariantMap>

class AppService : public QDBusAbstractAdaptor {
    Q_OBJECT
    Q_CLASSINFO("D-Bus Interface", "org.freedesktop.Application")
public:
    explicit AppService(QObject *parent);

    // Own the name. False if another ShellShip has it: then `forward` hands it
    // the request (locations, or the connect action) and this process exits.
    static bool claim();
    static void forward(const QStringList &uris, bool connect);

    // A notice of the desktop, in the place of the last one. A click on it shows the window.
    void notify(const QString &text);

public slots:
    void Activate(const QVariantMap &platformData);
    void Open(const QStringList &uris, const QVariantMap &platformData);
    void ActivateAction(const QString &name, const QVariantList &parameter, const QVariantMap &platformData);

private slots:
    // From the desktop.
    void ActionInvoked(uint id, const QString &action);

private:
    uint m_shown = 0;
};
