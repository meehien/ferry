// The smaller windows: Get Info, Preview, Workspaces, Quick Select, File Name
// Encoding, Keyboard Shortcuts.
#pragma once

#include <QDialog>

#include "filemodel.h"

class QAction;
class QComboBox;
class QLineEdit;
class QLabel;
class QListWidget;
class TabView;

// Get Info (Ctrl+I): where, size (folders counted in the background), dates,
// owner, and permissions with an editable grid, applied locally or on the
// server (and to enclosed items if asked). Nothing selected: the folder.
class InfoDialog : public QDialog {
    Q_OBJECT
public:
    InfoDialog(TabView *view, QWidget *parent = nullptr);

signals:
    void applied();
};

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

// The protocol choice of a connection form. It follows what is stored for the
// server being typed, until the user picks something. The item data is the id.
QComboBox *protocolBox(QWidget *parent, QLineEdit *server, QLineEdit *port);

// Edit Favorite: name, computer or server, folder. Returns true when changed.
bool editFavoriteDialog(const QString &encoded, QWidget *parent);

// File Name Encoding: the server's charset for legacy names; reconnects.
// Returns true when changed.
bool encodingDialog(TabView *view, QWidget *parent);
