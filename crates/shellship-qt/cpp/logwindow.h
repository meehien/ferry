// The log window (Ctrl+Shift+L): the transfers and the connections, see
// shellship_model::log.
#pragma once

#include <QDialog>

class QLabel;
class QPlainTextEdit;
class QTabWidget;

class LogWindow : public QDialog {
    Q_OBJECT
public:
    // The one log window.
    static void present(QWidget *parent);

    ~LogWindow() override;

private:
    explicit LogWindow(QWidget *parent);
    void fill(int which);
    void save();

    QTabWidget *m_tabs;
    QPlainTextEdit *m_text[2];
    QLabel *m_note[2];
    quint64 m_last[2] = {0, 0};
};
