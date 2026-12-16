// Settings (Ctrl+,): General, Transfers, Editing, Columns. Changes apply at once and
// are shared with the GTK version (same settings file). Colours and fonts
// come from the desktop here, so there is no theme page; only the highlight
// colour can be chosen (else the desktop's accent).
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

// The highlight colour from the settings over the desktop's palette (or the
// desktop's own when none is chosen). At start and after a change.
void applyHighlight();
