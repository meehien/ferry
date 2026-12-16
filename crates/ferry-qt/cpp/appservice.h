// Ferry on the session bus as io.github.meehien.Ferry, with the freedesktop
// org.freedesktop.Application interface the GTK version has: launchers
// activate it, "Open in Ferry" and `ferry PATH` open locations in the running
// window, and `ferry --connect` opens the Connect dialog.
#pragma once

#include <QDBusAbstractAdaptor>
#include <QStringList>
#include <QVariantMap>

class MainWindow;

class AppService : public QDBusAbstractAdaptor {
    Q_OBJECT
    Q_CLASSINFO("D-Bus Interface", "org.freedesktop.Application")
public:
    explicit AppService(QObject *parent);
    void setWindow(MainWindow *window) { m_window = window; }

    // Own the name. False if another Ferry has it: then `forward` hands it
    // the request (locations, or the connect action) and this process exits.
    static bool claim();
    static void forward(const QStringList &uris, bool connect);

public slots:
    void Activate(const QVariantMap &platformData);
    void Open(const QStringList &uris, const QVariantMap &platformData);
    void ActivateAction(const QString &name, const QVariantList &parameter, const QVariantMap &platformData);

private:
    MainWindow *m_window = nullptr;
};
