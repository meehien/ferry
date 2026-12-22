// The Checksums window: the sums of the selected files beside those of the
// files with the same names in the other pane, see shellship_model::checksums.
#pragma once

#include <QDialog>

class QLabel;
class QLineEdit;
class QTreeWidget;
class TabView;

class ChecksumsDialog : public QDialog {
    Q_OBJECT
public:
    // Opens the window, or says why there is nothing to calculate.
    static void present(TabView *view, TabView *other, QWidget *parent);

    ~ChecksumsDialog() override;

private:
    ChecksumsDialog(quint64 sheet, QWidget *parent);
    void refresh();
    void wait();

    quint64 m_sheet;
    int m_result;
    QTreeWidget *m_list;
    QLabel *m_status;
    QLineEdit *m_expected;
    QLabel *m_answer;
};
