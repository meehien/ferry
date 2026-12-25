// The parts that all windows are made of: headings, notes, the scrolled
// middle, the row of buttons and the size of the window. Every measure comes
// from the font, the style and the screen (layout.rs of shellship-model), so a
// window sets none of its own.
#pragma once

#include <QDialogButtonBox>
#include <QRect>
#include <QScrollArea>
#include <QString>

class QDialog;
class QFormLayout;
class QHBoxLayout;
class QLabel;
class QPushButton;
class QWidget;

namespace ui {

// The space between things that belong together; groups are two units apart.
int unit();
// The width of this many characters.
int chars(int count);
// The usual icon size of buttons in a list of things.
int icon();
// The height of a text, for a picture beside it.
int line();

// The place of a button in a line (a tab, an entry of a menu): in the middle of its height, and as far from the end as from
// the top and the bottom. `before`: how many of them come after it.
QRect atEnd(const QRect &line, int size, int before = 0);

// The size of a window by its name in layout.rs. One that is as high as its
// content stays so when the content changes, up to the height of the screen.
void size(QDialog *window, const char *name);

// The name of a group. `first`: nothing is above it.
QLabel *heading(const QString &text, QWidget *parent, bool first = false);
// The name of what a window is about.
QLabel *title(const QString &text, QWidget *parent);
// Something to know, in the paler colour.
QLabel *note(const QString &text, QWidget *parent);
// The rare thing to know that nobody can guess: a small sign, the text appears
// when the pointer is on it. No window explains what its names already say.
QLabel *hint(const QString &text, QWidget *parent);
// A question, a warning or a result, in the normal colour.
QLabel *intro(const QString &text, QWidget *parent);
// Why something did not work; hidden until showProblem().
QLabel *problem(QWidget *parent);
void showProblem(QLabel *label, const QString &text);
// In place of a list that is empty.
QLabel *empty(const QString &text, QWidget *parent);

QPushButton *button(const char *icon, const QString &text, QWidget *parent);

// The content of a window, scrolled when the screen is too low for it.
class ScrollArea : public QScrollArea {
public:
    explicit ScrollArea(QWidget *parent);
    void setContent(QWidget *content);
    QSize sizeHint() const override;
    QSize minimumSizeHint() const override;
    bool hasHeightForWidth() const override { return true; }
    int heightForWidth(int width) const override;

protected:
    bool eventFilter(QObject *watched, QEvent *event) override;
};
ScrollArea *scrolled(QWidget *content, QWidget *parent);

// Names at the left, fields at the right, each as wide as there is room.
QFormLayout *form();

// The buttons at the bottom right in the order of the desktop: the action and
// Cancel, or Close. Return presses `ok`.
QDialogButtonBox *answer(QDialog *window, const QString &action, QPushButton **ok = nullptr, const char *icon = nullptr);
QDialogButtonBox *closing(QDialog *window);
// The buttons for what is in the window at the left, `end` at the right.
QHBoxLayout *bottom(std::initializer_list<QPushButton *> left, QWidget *end);

} // namespace ui
