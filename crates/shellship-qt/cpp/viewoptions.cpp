#include "viewoptions.h"

#include <QHBoxLayout>
#include <QLabel>
#include <QPushButton>
#include <QScrollArea>
#include <QVBoxLayout>

#include "bridge.h"
#include "hub.h"
#include "messagebox.h"
#include "optionrow.h"

ViewOptions::ViewOptions(quint64 tab, QWidget *parent) : QDialog(parent) {
    setWindowTitle(tr("View Options"));
    shellship_view_begin(tab);
    auto *l = new QVBoxLayout(this);
    auto *area = new QScrollArea(this);
    area->setFrameShape(QFrame::NoFrame);
    area->setWidgetResizable(true);
    area->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    auto *content = new QWidget(area);
    auto *rows = new QVBoxLayout(content);
    QString section;
    for (const QString &line : take(shellship_view_rows()).split(QChar(0x1e), Qt::SkipEmptyParts)) {
        const QStringList f = line.split(QChar(0x1f));
        if (f.value(OptionRow::Section) != section) {
            section = f.value(OptionRow::Section);
            auto *heading = new QLabel(section, content);
            QFont font = heading->font();
            font.setBold(true);
            heading->setFont(font);
            heading->setContentsMargins(0, 10, 0, 2);
            rows->addWidget(heading);
        }
        auto *row = new OptionRow(f, OptionRow::Folder, content);
        connect(row, &OptionRow::edited, this, &ViewOptions::reload);
        rows->addWidget(row);
    }
    rows->addStretch(1);
    area->setWidget(content);
    l->addWidget(area, 1);
    auto *bottom = new QHBoxLayout();
    m_back = new QPushButton(QIcon::fromTheme(QStringLiteral("edit-undo")), QString(), this);
    auto *all = new QPushButton(tr("Apply to All Folders…"), this);
    auto *close = new QPushButton(QIcon::fromTheme(QStringLiteral("dialog-close")), tr("Close"), this);
    m_back->setAutoDefault(false);
    all->setAutoDefault(false);
    close->setDefault(true);
    bottom->addWidget(m_back);
    bottom->addStretch(1);
    bottom->addWidget(all);
    bottom->addWidget(close);
    l->addLayout(bottom);
    connect(m_back, &QPushButton::clicked, this, [this] {
        shellship_view_go_back();
        reload();
    });
    connect(all, &QPushButton::clicked, this, &ViewOptions::applyToAll);
    connect(close, &QPushButton::clicked, this, &QDialog::accept);
    reload();
    resize(560, 640);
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
