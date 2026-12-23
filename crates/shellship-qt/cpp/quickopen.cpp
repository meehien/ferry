#include "quickopen.h"

#include <QKeyEvent>
#include <QLineEdit>
#include <QListWidget>
#include <QMimeDatabase>
#include <QVBoxLayout>

#include "bridge.h"
#include "layout.h"

namespace {
constexpr int EncodedRole = Qt::UserRole + 1;
constexpr int NameRole = Qt::UserRole + 2;
}

QuickOpen::QuickOpen(quint64 active, quint64 other, const QString &initial, QWidget *parent) : QDialog(parent) {
    setWindowTitle(tr("Quick Open"));
    shellship_quickopen_begin(active, other);
    auto *layout = new QVBoxLayout(this);
    m_query = new QLineEdit(this);
    m_query->setPlaceholderText(tr("Folder, file, favorite or server…"));
    m_query->setClearButtonEnabled(true);
    m_query->addAction(QIcon::fromTheme(QStringLiteral("search")), QLineEdit::LeadingPosition);
    m_query->installEventFilter(this);
    layout->addWidget(m_query);
    m_list = new QListWidget(this);
    m_list->setIconSize(QSize(ui::icon(), ui::icon()));
    m_list->setUniformItemSizes(true);
    layout->addWidget(m_list, 1);
    connect(m_query, &QLineEdit::textChanged, this, &QuickOpen::refill);
    connect(m_list, &QListWidget::itemActivated, this, &QuickOpen::choose);
    ui::size(this, "quick-open");
    m_query->setText(initial);
    refill(initial);
}

void QuickOpen::refill(const QString &query) {
    static QMimeDatabase mimes;
    m_list->clear();
    for (const QString &line : take(shellship_quickopen_rank(query.toUtf8().constData(), 60)).split(QLatin1Char('\n'), Qt::SkipEmptyParts)) {
        const QStringList f = line.split(QLatin1Char('\t'));
        if (f.size() < 6)
            continue;
        QString icon = f[2];
        icon.remove(QLatin1String("-symbolic"));
        if (icon.isEmpty())
            icon = mimes.mimeTypeForFile(f[0], QMimeDatabase::MatchExtension).iconName();
        auto *item = new QListWidgetItem(QIcon::fromTheme(icon, QIcon::fromTheme(QStringLiteral("text-x-generic"))), f[0] + QStringLiteral("  —  ") + f[1]);
        item->setData(EncodedRole, f[4]);
        item->setData(NameRole, f[3] == QLatin1String("F") ? f[5] : QString());
        m_list->addItem(item);
    }
    if (m_list->count() > 0)
        m_list->setCurrentRow(0);
}

void QuickOpen::choose() {
    QListWidgetItem *item = m_list->currentItem();
    if (!item)
        return;
    emit chosen(item->data(EncodedRole).toString(), item->data(NameRole).toString());
    accept();
}

// Up/Down/Return in the search field move in and pick from the list.
bool QuickOpen::eventFilter(QObject *watched, QEvent *event) {
    if (watched == m_query && event->type() == QEvent::KeyPress) {
        auto *k = static_cast<QKeyEvent *>(event);
        if (k->key() == Qt::Key_Down || k->key() == Qt::Key_Up) {
            const int row = qBound(0, m_list->currentRow() + (k->key() == Qt::Key_Down ? 1 : -1), m_list->count() - 1);
            m_list->setCurrentRow(row);
            return true;
        }
        if (k->key() == Qt::Key_Return || k->key() == Qt::Key_Enter) {
            choose();
            return true;
        }
    }
    return QDialog::eventFilter(watched, event);
}
