// One tab: a path bar and the folder's listing, for a shellship-model Browser.
#pragma once

#include <QHash>
#include <QWidget>

class QLabel;
class QPushButton;
class QStackedWidget;
class QTreeView;
class QHBoxLayout;
class FileModel;
class FileSortProxy;

class TabView : public QWidget {
    Q_OBJECT
public:
    // `encoded`: the location (empty: home).
    explicit TabView(const QString &encoded, QWidget *parent = nullptr);
    ~TabView() override;

    quint64 id() const { return m_id; }
    QString encoded() const;
    QString device() const;
    QString display() const;
    bool remote() const;
    // Items shown and selected, for the status line.
    QString status() const;

    void navigate(const QString &encoded);
    void back();
    void forward();
    void up();
    void reload();
    void setActive(bool active);
    void setShowHidden(bool show);
    void focusList();

    // Events from Rust, by browser id.
    static void dispatch(quint64 id, int kind, const char *text);

signals:
    // The location or the listing changed (tab title, status line).
    void changed();
    // A file was opened (double-click, Return): its encoded location.
    void fileOpened(const QString &encoded);
    void activated();

protected:
    bool eventFilter(QObject *watched, QEvent *event) override;

private:
    void onEvent(int kind, const QString &text);
    void rebuildPathBar();
    void openIndex(const QModelIndex &index);
    void applyColumns();

    quint64 m_id = 0;
    QWidget *m_pathBar;
    QHBoxLayout *m_crumbs;
    QStackedWidget *m_pages;
    QTreeView *m_view;
    FileModel *m_model;
    FileSortProxy *m_proxy;
    QLabel *m_message;
    QPushButton *m_retry;
    bool m_active = false;
    bool m_columnsRemote = false;
    bool m_columnsSet = false;

    static QHash<quint64, TabView *> s_tabs;
};
