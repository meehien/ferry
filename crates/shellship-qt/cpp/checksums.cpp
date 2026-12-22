#include "checksums.h"

#include <QClipboard>
#include <QComboBox>
#include <QFontDatabase>
#include <QGuiApplication>
#include <QHBoxLayout>
#include <QHeaderView>
#include <QLabel>
#include <QLineEdit>
#include <QPushButton>
#include <QTreeWidget>
#include <QVBoxLayout>

#include "bridge.h"
#include "hub.h"
#include "tabview.h"

namespace {
constexpr QChar RowEnd(0x1e);
constexpr QChar FieldEnd(0x1f);
} // namespace

void ChecksumsDialog::present(TabView *view, TabView *other, QWidget *parent) {
    const QVector<quint32> idx = view->selectedIndices();
    const quint64 sheet = shellship_sums_open(view->id(), idx.constData(), idx.size(), other->id());
    if (!sheet)
        return;
    auto *d = new ChecksumsDialog(sheet, parent);
    d->setAttribute(Qt::WA_DeleteOnClose);
    d->open();
}

ChecksumsDialog::ChecksumsDialog(quint64 sheet, QWidget *parent) : QDialog(parent), m_sheet(sheet) {
    setWindowTitle(take(shellship_sums_title(sheet)));
    auto *l = new QVBoxLayout(this);

    auto *top = new QHBoxLayout();
    auto *kinds = new QComboBox(this);
    kinds->addItems(take(shellship_sums_kinds()).split(RowEnd));
    auto *label = new QLabel(tr("&Checksum:"), this);
    label->setBuddy(kinds);
    top->addWidget(label);
    top->addWidget(kinds);
    top->addStretch(1);
    l->addLayout(top);

    // One column of sums per side, and one for the result when there are two.
    const QStringList places = take(shellship_sums_places(sheet)).split(FieldEnd);
    const bool two = !places.value(1).isEmpty();
    m_result = two ? 3 : -1;
    m_list = new QTreeWidget(this);
    m_list->setHeaderLabels(two ? QStringList{tr("Name"), places[0], places[1], tr("Result")} : QStringList{tr("Name"), places[0]});
    m_list->setRootIsDecorated(false);
    m_list->setUniformRowHeights(true);
    m_list->setAlternatingRowColors(true);
    m_list->setTextElideMode(Qt::ElideMiddle);
    m_list->header()->setStretchLastSection(false);
    m_list->header()->setSectionResizeMode(0, QHeaderView::Interactive);
    m_list->header()->resizeSection(0, 200);
    m_list->header()->setSectionResizeMode(1, QHeaderView::Stretch);
    if (two) {
        m_list->header()->setSectionResizeMode(2, QHeaderView::Stretch);
        m_list->header()->setSectionResizeMode(3, QHeaderView::ResizeToContents);
    }
    l->addWidget(m_list, 1);

    m_status = new QLabel(this);
    m_status->setWordWrap(true);
    l->addWidget(m_status);
    m_expected = new QLineEdit(this);
    m_expected->setPlaceholderText(tr("Paste a sum to compare with"));
    m_expected->setClearButtonEnabled(true);
    m_expected->setFont(QFontDatabase::systemFont(QFontDatabase::FixedFont));
    l->addWidget(m_expected);
    m_answer = new QLabel(this);
    m_answer->setWordWrap(true);
    l->addWidget(m_answer);

    auto *row = new QHBoxLayout();
    const auto button = [this, row](const char *icon, const QString &text, auto fn) {
        auto *b = new QPushButton(QIcon::fromTheme(QString::fromLatin1(icon)), text, this);
        b->setAutoDefault(false);
        connect(b, &QPushButton::clicked, this, fn);
        row->addWidget(b);
    };
    button("edit-copy", tr("Copy Sum"), [this] {
        // The one clicked last, else the first of the row.
        const QTreeWidgetItem *i = m_list->currentItem() ? m_list->currentItem() : m_list->topLevelItem(0);
        if (i)
            QGuiApplication::clipboard()->setText(i->text(m_list->currentColumn() == 2 && !i->text(2).isEmpty() ? 2 : 1));
    });
    button("edit-copy", tr("Copy All"), [this] { QGuiApplication::clipboard()->setText(take(shellship_sums_text(m_sheet))); });
    row->addStretch(1);
    button("dialog-close", tr("Close"), [this] { close(); });
    l->addLayout(row);

    connect(kinds, &QComboBox::currentIndexChanged, this, [this](int kind) {
        shellship_sums_calculate(m_sheet, kind);
        refresh();
    });
    connect(m_expected, &QLineEdit::textChanged, this, &ChecksumsDialog::refresh);
    shellship_sums_calculate(m_sheet, 0);
    refresh();
    wait();
    m_expected->setFocus();
    resize(two ? 980 : 760, 420);
}

ChecksumsDialog::~ChecksumsDialog() { shellship_sums_close(m_sheet); }

void ChecksumsDialog::wait() {
    shellship_sums_wait(m_sheet, Hub::instance()->request(this, [this](const QString &) {
        refresh();
        wait();
    }));
}

void ChecksumsDialog::refresh() {
    const QStringList rows = take(shellship_sums_rows(m_sheet)).split(RowEnd);
    const QFont fixed = QFontDatabase::systemFont(QFontDatabase::FixedFont);
    for (int n = 0; n < rows.size(); ++n) {
        const QStringList f = rows[n].split(FieldEnd);
        QTreeWidgetItem *i = m_list->topLevelItem(n);
        if (!i) {
            i = new QTreeWidgetItem(m_list, {f[0]});
            i->setToolTip(0, f[0]);
        }
        for (int c = 1; c < (m_result < 0 ? 2 : 3); ++c) {
            if (i->text(c) == f.value(c))
                continue;
            i->setText(c, f.value(c));
            i->setToolTip(c, f.value(c));
            i->setFont(c, fixed);
        }
        if (m_result < 0)
            continue;
        const QString same = f.value(3);
        i->setText(m_result, same.isEmpty() ? QString() : same == QLatin1String("1") ? tr("Same") : tr("Different"));
        i->setIcon(m_result, same.isEmpty() ? QIcon() : QIcon::fromTheme(same == QLatin1String("1") ? QStringLiteral("emblem-ok-symbolic") : QStringLiteral("data-warning")));
    }
    const auto show = [](QLabel *l, const QString &text) {
        l->setVisible(!text.isEmpty());
        l->setText(text);
    };
    show(m_status, take(shellship_sums_status(m_sheet)));
    show(m_answer, take(shellship_sums_compare(m_sheet, m_expected->text().toUtf8().constData())));
}
