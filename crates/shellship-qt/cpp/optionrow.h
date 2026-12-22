// One option in the Settings window: its name and help at the left, the
// control and a reset button at the right.
#pragma once

#include <QStringList>
#include <QWidget>

class QComboBox;
class QLabel;
class QToolButton;

class OptionRow : public QWidget {
    Q_OBJECT
public:
    // The fields of a row from Rust (options.rs).
    enum Field { Id, Page, PageTitle, Section, Title, Help, Kind, Value, Changed, Enabled, Detail };

    // `server`: the option of that server instead of the general one.
    OptionRow(const QStringList &row, const QString &server, QWidget *parent);
    // Show the present value.
    void reload();

signals:
    void serverChanged(const QString &server);

private:
    void build();
    void display(const QStringList &row);
    void set(const QString &value);
    void report(const QString &error);
    void fillColours();

    QStringList m_row;
    QString m_server;
    QLabel *m_help;
    QWidget *m_control = nullptr;
    QToolButton *m_reset;
};
