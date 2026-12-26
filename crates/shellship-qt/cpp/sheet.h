// The windows that shellship-ui opens: one class draws all of them, a function for each kind of row.
#pragma once

#include <QPushButton>

#include <functional>

#include "bridge.h"

class QDialog;

// A button of shellship-ui: what is on it, and what a press does (it gets where a menu opens).
class Button : public QPushButton {
public:
    using Told = std::function<void(const QByteArray &id, bridge::At at)>;
    using QPushButton::QPushButton;
    static void set(QAbstractButton *b, const bridge::Btn &from);
    static void tells(QAbstractButton *b, const Told &told);

protected:
    // With the arrow of a menu, which shellship-ui opens.
    void initStyleOption(QStyleOptionButton *option) const override;

private:
    bool m_opens = false;
};

// All that are open.
class Sheets {
public:
    explicit Sheets(QWidget *main) : m_main(main) {}
    void show(const bridge::List<bridge::Sheet> &all);

private:
    struct Open {
        QByteArray id;
        QDialog *window;
        std::function<void(const bridge::Sheet &)> show;
    };
    QWidget *const m_main;
    QList<Open> m_open;
};
