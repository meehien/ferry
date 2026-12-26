// The toolbar, as shellship-ui says what is on it.
#pragma once

#include <QToolBar>
#include <QToolButton>

#include "bridge.h"

class QBoxLayout;
class QLineEdit;

// What is always there at the end of a toolbar, after Qt's button for the items without room.
class BarEnd : public QWidget {
    Q_OBJECT
public:
    // The one of this toolbar.
    static BarEnd *of(QToolBar *bar);
    void add(QWidget *w, bool first = false);

protected:
    bool event(QEvent *e) override;
    bool eventFilter(QObject *watched, QEvent *e) override;

private:
    explicit BarEnd(QToolBar *bar);
    void place();
    QToolBar *m_bar;
    QBoxLayout *m_row;
};

// A button that opens a menu of shellship-ui: it looks like one with a menu of its own.
class MenuButton : public QToolButton {
public:
    using QToolButton::QToolButton;
    void setOpens(bool opens);

protected:
    void initStyleOption(QStyleOptionToolButton *option) const override;

private:
    bool m_opens = false;
};

class Toolbar : public QToolBar {
public:
    explicit Toolbar(QWidget *parent);
    void show(const bridge::Bars &b);
    // The icons have other colours now.
    void redraw();

private:
    struct Part {
        bridge::ToolKind kind;
        QString id, icon;
        QWidget *widget;
    };
    QWidget *make(const bridge::Tool &t);
    void set(Part &part, const bridge::Tool &t, const bridge::Bars &b);
    void spring();

    QList<Part> m_parts;
    // What the bar is made of. It is made again when this is another.
    QStringList m_made;
    QLineEdit *m_search = nullptr;
    QToolButton *m_menu = nullptr;
};
