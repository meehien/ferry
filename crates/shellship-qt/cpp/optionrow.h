// One option in the Settings window, of the connection in the connection
// window, of a command in its form, of a folder, of one copy or of a tool: its name and help at the left, the control and a reset button at the
// right.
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

    enum Source { Settings, Connection, Command, Folder, Copy, Tool };

    OptionRow(const QStringList &row, Source source, QWidget *parent);
    // Show the present value.
    void reload();
    QWidget *control() const { return m_control; }

signals:
    // By the user.
    void edited();

private:
    void build();
    void display(const QStringList &row);
    void set(const QString &value);
    void report(const QString &error);
    void fillColours();
    void choose(bool folder);
    void chooseKey();
    void chooseIcon();
    void buildKeys();
    bool mayTakeKeys(const char *keys);
    bool isText() const;

    QStringList m_row;
    Source m_source;
    QLabel *m_problem;
    QWidget *m_control = nullptr;
    QToolButton *m_reset;
};
