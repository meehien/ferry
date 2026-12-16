// Settings (Ctrl+,): General, Transfers, Editing. Changes apply at once and
// are shared with the GTK version (same settings file). Colours and fonts
// come from the desktop here, so there is no theme page.
#pragma once

#include <QDialog>

class SettingsDialog : public QDialog {
    Q_OBJECT
public:
    explicit SettingsDialog(QWidget *parent = nullptr);

signals:
    // A browsing setting changed (hidden files, folders first, date or size format).
    void browsingChanged();
    // Columns were shown, hidden or moved: tabs re-apply them.
    void columnsChanged();
};
