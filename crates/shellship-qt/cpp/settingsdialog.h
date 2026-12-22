// Settings (Ctrl+,): the pages at the left, a search over all of them, and
// the options as shellship-model describes them (options.rs), so a new option
// needs nothing here. Changes apply at once and are shared with the GTK
// version (same settings file). Colours and fonts come from the desktop;
// only the highlight colour can be chosen.
#pragma once

#include <QDialog>

class QListWidget;
class QLineEdit;
class QStackedWidget;
class QVBoxLayout;

class SettingsDialog : public QDialog {
    Q_OBJECT
public:
    // `page`: the id of the page to begin with.
    explicit SettingsDialog(QWidget *parent = nullptr, const QString &page = QString());

signals:
    // Columns were shown, hidden or moved: tabs re-apply them.
    void columnsChanged();
    void customizeToolbar();

private:
    void fillPages();
    void search();
    void addRows(QVBoxLayout *layout, const QString &rows, bool found);
    void refresh();
    QWidget *columnsPage();
    void exportSettings();
    void importSettings();

    QLineEdit *m_search = nullptr;
    QListWidget *m_list = nullptr;
    QStackedWidget *m_stack = nullptr;
    // The page to return to after a search.
    int m_page = 0;
    // What the search found: the last page, not in the list.
    QWidget *m_found = nullptr;
};

// The highlight colour from the settings over the desktop's palette (or the
// desktop's own when none is chosen). At start and after a change.
void applyHighlight();
