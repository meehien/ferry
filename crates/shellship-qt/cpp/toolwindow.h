// The window of one tool, for example Rename Several: its options, the table of what
// they lead to, a line about it and the button, see shellship_model::tool.
#pragma once

#include <QDialog>
#include <QVector>

class LineModel;
class QLabel;
class QPushButton;
class QTreeView;

class ToolWindow : public QDialog {
    Q_OBJECT
public:
    // For the tool that one of the shellship_tool_ functions has opened.
    explicit ToolWindow(QWidget *parent);
    ~ToolWindow() override;

signals:
    // The folder changed, and this is the first of the new names.
    void finished(const QString &folder, const QString &name);
    // Go to this folder and select the name.
    void wanted(const QString &folder, const QString &name);
    // Call shellship_tool_transfer.
    void transferWanted();
    // Transfers run now.
    void started();
    // Another tool is open instead, and needs a window.
    void replaced();

protected:
    bool eventFilter(QObject *watched, QEvent *event) override;

private:
    void refresh();
    void reloadOptions();
    void wait();
    void news(const QString &text);
    void menu(const QPoint &at);
    QVector<quint32> chosen() const;

    LineModel *m_lines = nullptr;
    QLabel *m_status;
    QPushButton *m_go;
    QTreeView *m_view = nullptr;
    QList<QPushButton *> m_further;
    bool m_replaced = false;
};
