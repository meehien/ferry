// A row of a form: its title, the sign with the help, the button back to the default and a control for its kind.
#pragma once

#include <QWidget>

#include <functional>

#include "bridge.h"

class Button;
class QBoxLayout;
class QGroupBox;
class QLabel;
class QLineEdit;
class QToolButton;

class FormRow : public QWidget {
public:
    // `sheet`: the number of its window. `first`: nothing is above it. `resets`: it has a default to go back to.
    // In a form that is no list of rows the window places the title and the cells, so that they stand in columns.
    FormRow(const QByteArray &sheet, const bridge::Row &row, bridge::Form form, bool first, bool resets, QWidget *parent);
    // It is not there any more.
    void leave();
    QLabel *title() const { return m_title; }
    bool isField() const;
    // It takes the height that is left.
    bool fills() const { return m_fills; }
    // The frame of a group, for the rows that follow.
    QGroupBox *box() const { return m_box; }
    const QList<QWidget *> &cells() const { return m_cells; }
    void show(const bridge::Row &row);
    // Another row can take its place only if this is the same.
    static QByteArray key(const bridge::Row &row, bool first);
    QByteArray key() const { return m_key; }
    QByteArray id() const { return m_id; }
    // `part`: so many bytes of the text are selected (0: all).
    void giveFocus(int part);

protected:
    bool eventFilter(QObject *watched, QEvent *event) override;
    void mousePressEvent(QMouseEvent *event) override;
    void mouseMoveEvent(QMouseEvent *event) override;
    void mouseReleaseEvent(QMouseEvent *event) override;
    void paintEvent(QPaintEvent *event) override;

private:
    using Set = std::function<void(const bridge::Row &)>;
    void build(const bridge::Row &row, bool first);
    // Title, reset and control in one line.
    void line(const bridge::Row &row, QWidget *control);

    void heading(const bridge::Row &row, bool first);
    void field(const bridge::Row &row, bool alone, bool hidden);
    void file(const bridge::Row &row);
    void combo(const bridge::Row &row, bool typed);
    void number(const bridge::Row &row);
    void check(const bridge::Row &row, bool alone);
    void colour(const bridge::Row &row);
    void icon(const bridge::Row &row);
    void keys(const bridge::Row &row);
    void text(const bridge::Row &row, bool mono);
    void code(const bridge::Row &row);
    void note(const bridge::Row &row);
    void buttons(const bridge::Row &row);
    void stated(const bridge::Row &row);
    void item(const bridge::Row &row);
    void cells(const bridge::Row &row);
    void signs(const bridge::Row &row);
    void list(const bridge::Row &row, bool first);
    void chips(const bridge::Row &row);

    // A text field that says what is typed in it, and what is left there.
    QLineEdit *edit(bool hidden);
    void setText(QLineEdit *e, const QString &text) const;
    void changed(const QString &value) const;
    void press(const QByteArray &button, const QWidget *from) const;
    // Those of the row, at the beginning of a line.
    void showButtons(const bridge::List<bridge::Btn> &all, QBoxLayout *in);
    // The row in which another one can be dropped here.
    FormRow *under(const QPoint &pos, bool *behind) const;
    void aim(FormRow *at, bool behind);

    const QByteArray m_sheet, m_id, m_key;
    const bridge::Form m_form;
    const bool m_resets;
    bool m_fills = false;
    QBoxLayout *m_layout;
    QWidget *m_control = nullptr;
    QToolButton *m_reset = nullptr;
    QLabel *m_title = nullptr;
    QGroupBox *m_box = nullptr;
    QList<QWidget *> m_cells;
    QList<Button *> m_buttons;
    Set m_set;
    QByteArray m_among;
    // While it is dragged: where it would go.
    FormRow *m_to = nullptr;
    QPoint m_from;
    bool m_moves = false, m_behind = false;
    // Where the line is that shows the place: -1 above, 1 below.
    int m_mark = 0;
};
