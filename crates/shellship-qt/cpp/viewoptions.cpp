#include "viewoptions.h"

#include <QLabel>
#include <QPushButton>
#include <QVBoxLayout>

#include "bridge.h"
#include "hub.h"
#include "layout.h"
#include "messagebox.h"
#include "optionrow.h"

ViewOptions::ViewOptions(quint64 tab, QWidget *parent) : QDialog(parent) {
    setWindowTitle(tr("View Options"));
    shellship_view_begin(tab);
    auto *l = new QVBoxLayout(this);
    auto *content = new QWidget(this);
    auto *rows = new QVBoxLayout(content);
    QString section;
    for (const QString &line : take(shellship_view_rows()).split(QChar(0x1e), Qt::SkipEmptyParts)) {
        const QStringList f = line.split(QChar(0x1f));
        if (f.value(OptionRow::Section) != section) {
            rows->addWidget(ui::heading(f.value(OptionRow::Section), content, section.isEmpty()));
            section = f.value(OptionRow::Section);
        }
        auto *row = new OptionRow(f, OptionRow::Folder, content);
        connect(row, &OptionRow::edited, this, &ViewOptions::reload);
        rows->addWidget(row);
    }
    rows->addStretch(1);
    l->addWidget(ui::scrolled(content, this), 1);
    m_back = ui::button("edit-undo", QString(), this);
    auto *all = ui::button("edit-select-all", tr("Apply to All Folders…"), this);
    l->addLayout(ui::bottom({m_back, all}, ui::closing(this)));
    connect(m_back, &QPushButton::clicked, this, [this] {
        shellship_view_go_back();
        reload();
    });
    connect(all, &QPushButton::clicked, this, &ViewOptions::applyToAll);
    reload();
    ui::size(this, "view");
}

// One change can lead to others: whose options these are, columns without a list.
void ViewOptions::reload() {
    for (OptionRow *r : findChildren<OptionRow *>())
        r->reload();
    const QString text = take(shellship_view_back());
    m_back->setText(text);
    m_back->setVisible(!text.isEmpty());
}

void ViewOptions::applyToAll() {
    const QString question = take(shellship_view_question());
    MessageBox ask(QMessageBox::Question, tr("View Options"), question.section(QChar(0x1f), 0, 0), QMessageBox::Cancel, this);
    ask.setInformativeText(question.section(QChar(0x1f), 1));
    QPushButton *yes = ask.addButton(tr("Apply to All"), QMessageBox::AcceptRole);
    ask.setDefaultButton(QMessageBox::Cancel);
    ask.exec();
    if (ask.clickedButton() != yes)
        return;
    shellship_view_apply_to_all();
    reload();
}
