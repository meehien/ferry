// The window: a toolbar, two panes side by side, the Connect dialog.
#pragma once

#include <QMainWindow>

class QAction;
class Pane;
class TabView;

class MainWindow : public QMainWindow {
    Q_OBJECT
public:
    explicit MainWindow(const QStringList &open, QWidget *parent = nullptr);

    Pane *activePane() const { return m_active; }
    TabView *activeTab() const;

protected:
    void closeEvent(QCloseEvent *event) override;

private:
    void activate(Pane *pane);
    void connectDialog(Pane *pane);
    void openFile(const QString &encoded);

    Pane *m_panes[2];
    Pane *m_active = nullptr;
    QAction *m_hidden;
};
