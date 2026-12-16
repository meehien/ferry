// Quick Open (Ctrl+P): fuzzy-find a folder or file in either pane, a
// favorite, a server or a recent folder, and go there.
#pragma once

#include <QDialog>

class QLineEdit;
class QListWidget;

class QuickOpen : public QDialog {
    Q_OBJECT
public:
    // Candidates from browsers `active` and `other`.
    QuickOpen(quint64 active, quint64 other, const QString &initial, QWidget *parent = nullptr);

signals:
    // A folder (name empty) or a file's folder and the file to select.
    void chosen(const QString &encoded, const QString &name);

protected:
    bool eventFilter(QObject *watched, QEvent *event) override;

private:
    void refill(const QString &query);
    void choose();

    QLineEdit *m_query;
    QListWidget *m_list;
};
