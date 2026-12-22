// The user's own commands and the editors for file types: their lists in the
// Settings window, the form for one, and the windows with a command's output.
#pragma once

#include <QDialog>
#include <QWidget>

class QLabel;
class QPlainTextEdit;
class QPushButton;
class QTreeWidget;

// A list ("commands" or "editors") with buttons to change it.
class CommandList : public QWidget {
    Q_OBJECT
public:
    CommandList(const char *list, QWidget *parent);

private:
    void fill();
    void edit(const QString &id);
    QString current() const;

    const char *m_what;
    QTreeWidget *m_tree;
    QPushButton *m_edit, *m_delete, *m_up, *m_down;
};

// One entry; an empty id is a new one.
class CommandForm : public QDialog {
    Q_OBJECT
public:
    CommandForm(const char *list, const QString &id, QWidget *parent);

protected:
    bool event(QEvent *e) override;

private:
    void save();

    QLabel *m_message;
};

// What a command prints. Closing the window ends a command that still runs.
class OutputWindow : public QDialog {
    Q_OBJECT
public:
    // SHELLSHIP_EVENT_OUTPUT_OPENS, _OUTPUT and _OUTPUT_ENDS, for the window with this number.
    static void event(int kind, quint64 number, const QString &text, QWidget *parent);

    void reject() override;

private:
    OutputWindow(quint64 number, const QString &title, QWidget *parent);
    void add(const QString &text);
    void finished(const QString &how);

    quint64 m_number;
    bool m_running = true;
    QPlainTextEdit *m_text;
    QLabel *m_status;
    QPushButton *m_stop;
};
