// When all transfers are done: the notification, disconnecting, and the
// question before the computer sleeps or shuts down (shellship_model::afterwards).
#pragma once

#include <QObject>

class MainWindow;

class Afterwards : public QObject {
    Q_OBJECT
public:
    static Afterwards *of(MainWindow *window);
    // An empty text: no notification.
    void ended(bool failed, int then, const QString &text);

private slots:
    // From the desktop: the notification was clicked.
    void clicked(uint id, const QString &action);

private:
    explicit Afterwards(MainWindow *window);
    void notify(bool failed, const QString &text);
    void ask(int then);

    MainWindow *m_window;
    uint m_shown = 0;
};
