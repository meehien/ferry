#include "messagebox.h"

MessageBox::MessageBox(Icon icon, const QString &title, const QString &text, StandardButtons buttons, QWidget *parent)
    : QMessageBox(icon, title, text, buttons, parent) {
    setOption(Option::DontUseNativeDialog);
    setTextFormat(Qt::PlainText);
}

void MessageBox::setHeading(const QString &text) {
    setTextFormat(Qt::RichText);
    setText(QStringLiteral("<b>%1</b>").arg(text.toHtmlEscaped()));
}

QMessageBox::StandardButton MessageBox::question(QWidget *parent, const QString &title, const QString &text, StandardButtons buttons, StandardButton standard) {
    MessageBox box(Question, title, text, buttons, parent);
    box.setDefaultButton(standard);
    return StandardButton(box.exec());
}

void MessageBox::warning(QWidget *parent, const QString &title, const QString &text) {
    MessageBox(Warning, title, text, Ok, parent).exec();
}
