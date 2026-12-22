#pragma once

#include <QMessageBox>

// The message box of every question. Qt draws it: a platform theme that draws message boxes itself (Plasma) shows
// the tags of a bold heading as text, and makes a button of its own choice the default one.
class MessageBox : public QMessageBox {
public:
    MessageBox(Icon icon, const QString &title, const QString &text, StandardButtons buttons, QWidget *parent);
    // The text in bold. It can hold names from a server: no markup is read in it.
    void setHeading(const QString &text);
    static StandardButton question(QWidget *parent, const QString &title, const QString &text, StandardButtons buttons = StandardButtons(Yes | No),
                                   StandardButton standard = NoButton);
    static void warning(QWidget *parent, const QString &title, const QString &text);
};
