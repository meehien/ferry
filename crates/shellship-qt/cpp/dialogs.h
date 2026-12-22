// The smaller windows: Get Info, Server Information, Preview, Workspaces, Quick Select, Edit
// Favorite, Keyboard Shortcuts.
#pragma once

#include <QDialog>

#include "filemodel.h"

class QAction;
class QComboBox;
class QLineEdit;
class QLabel;
class QPushButton;
class QVBoxLayout;
class QListWidget;
class TabView;

// Get Info (Ctrl+I): where, size (folders counted in the background), dates,
// owner, and permissions with an editable grid, applied locally or on the
// server (and to what is in the folders if asked). Nothing selected: the folder.
class InfoDialog : public QDialog {
    Q_OBJECT
public:
    InfoDialog(TabView *view, QWidget *parent = nullptr);

signals:
    void applied();
    // The change of what is in the folders runs in the transfers.
    void queued();

private:
    void fit();
    void permissions(quint64 sheet, QVBoxLayout *editor, QLabel *note, QPushButton *apply);
};

// What went wrong, one per line, for reading and copying.
void showErrors(const QString &lines, QWidget *parent);

// Preview (Space): an image, the text of a text file (first 512 KB), or the
// file's details; server files are fetched first (up to 50 MB).
class PreviewDialog : public QDialog {
    Q_OBJECT
public:
    PreviewDialog(const QString &encoded, const FileItem &item, const QString &place, QWidget *parent = nullptr);

protected:
    void keyPressEvent(QKeyEvent *event) override;
};

// Workspaces (Ctrl+Alt+W): named sets of tabs for both panes.
class WorkspacesDialog : public QDialog {
    Q_OBJECT
public:
    explicit WorkspacesDialog(QWidget *parent = nullptr);

signals:
    void saveRequested(const QString &name);
    void openRequested(const QString &name);

private:
    void fill();
    QListWidget *m_list;
};

// Keyboard Shortcuts (Ctrl+?): every action of the window with its keys.
class ShortcutsDialog : public QDialog {
    Q_OBJECT
public:
    ShortcutsDialog(const QList<QAction *> &actions, QWidget *parent = nullptr);
};

// Quick Select (Ctrl+Shift+S): select, add or remove items by pattern.
void quickSelect(TabView *view, QWidget *parent);

// Server Information: what the tab's server can do, its ciphers and its key.
class ServerInfoDialog : public QDialog {
    Q_OBJECT
public:
    explicit ServerInfoDialog(TabView *view, QWidget *parent = nullptr);
};

// Edit Favorite: name, computer or server, folder. Returns true when changed.
bool editFavoriteDialog(const QString &encoded, QWidget *parent);
