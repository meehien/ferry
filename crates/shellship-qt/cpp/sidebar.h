// The sidebar (F9): places and favorites, connections, and mounted
// devices, like Dolphin's Places panel.
#pragma once

#include <QTreeWidget>

class Sidebar : public QTreeWidget {
    Q_OBJECT
public:
    explicit Sidebar(QWidget *parent = nullptr);
    void reload();

signals:
    void editConnectionRequested(const QString &server);
    void openRequested(const QString &encoded);
    // Favorites changed here (removed): menus and other lists refresh.
    void favoritesChanged();
    // A tag in the Tags section: filter the active tab by it.
    void tagRequested(const QString &tag);

protected:
    void showEvent(QShowEvent *event) override;
};
