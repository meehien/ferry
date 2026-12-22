// ssh's prompts as Qt dialogs: password or passphrase, unknown host key,
// confirmation, notices. Each is opened without blocking (open(), not exec())
// and answers through shellship_prompt_reply.
#include "prompts.h"

#include <QApplication>
#include <QCheckBox>
#include <QDialog>
#include <QDialogButtonBox>
#include <QLabel>
#include <QLineEdit>
#include <QMessageBox>
#include <QPushButton>
#include <QTimer>
#include <QVBoxLayout>

#include "bridge.h"

static QWidget *parentWindow() { return QApplication::activeWindow(); }

static void secret(quint64 req, const QString &host, const QString &prompt, bool canRemember, bool forKey) {
    const QString lower = prompt.toLower();
    QString heading = host;
    const bool store = lower.contains(QLatin1String("master password"));
    if (store)
        heading = QObject::tr("Unlock the Key Store");
    else if (lower.contains(QLatin1String("passphrase")))
        heading = QObject::tr("Unlock SSH Key");
    else if (lower.contains(QLatin1String("password")))
        heading = QObject::tr("Password for %1").arg(host);

    auto *d = new QDialog(parentWindow());
    d->setAttribute(Qt::WA_DeleteOnClose);
    d->setWindowTitle(heading);
    auto *layout = new QVBoxLayout(d);
    auto *title = new QLabel(QStringLiteral("<b>%1</b>").arg(heading.toHtmlEscaped()), d);
    title->setTextFormat(Qt::RichText);
    layout->addWidget(title);
    QString body = prompt.trimmed();
    if (body.endsWith(QLatin1Char(':')))
        body.chop(1);
    auto *text = new QLabel(body, d);
    text->setWordWrap(true);
    layout->addWidget(text);
    auto *entry = new QLineEdit(d);
    entry->setEchoMode(QLineEdit::Password);
    layout->addWidget(entry);
    auto *remember = new QCheckBox(forKey ? QObject::tr("Remember for this key in the keyring (all servers)") : QObject::tr("Remember in the keyring"), d);
    remember->setVisible(canRemember);
    layout->addWidget(remember);
    auto *buttons = new QDialogButtonBox(QDialogButtonBox::Cancel, d);
    QPushButton *ok = buttons->addButton(store ? QObject::tr("Unlock") : QObject::tr("Connect"), QDialogButtonBox::AcceptRole);
    ok->setDefault(true);
    layout->addWidget(buttons);
    QObject::connect(buttons, &QDialogButtonBox::accepted, d, &QDialog::accept);
    QObject::connect(buttons, &QDialogButtonBox::rejected, d, &QDialog::reject);
    QObject::connect(d, &QDialog::finished, d, [req, entry, remember](int result) {
        shellship_prompt_reply(req, result == QDialog::Accepted, entry->text().toUtf8().constData(), remember->isChecked());
    });
    d->resize(420, d->sizeHint().height());
    d->open();
    entry->setFocus();
}

static void hostKey(quint64 req, const QString &host, const QString &text) {
    QString fingerprint;
    QStringList details;
    for (const QString &l : text.split(QLatin1Char('\n'))) {
        if (l.contains(QLatin1String("fingerprint is")))
            fingerprint = l.trimmed();
        if (!l.contains(QLatin1String("continue connecting")))
            details << l;
    }
    if (fingerprint.endsWith(QLatin1Char('.')))
        fingerprint.chop(1);
    auto *box = new QMessageBox(QMessageBox::Question, QObject::tr("Unknown Server"), QStringLiteral("<b>%1</b>").arg(QObject::tr("Trust %1?").arg(host).toHtmlEscaped()),
                                QMessageBox::NoButton, parentWindow());
    box->setTextFormat(Qt::RichText);
    box->setAttribute(Qt::WA_DeleteOnClose);
    box->setInformativeText(QObject::tr("ShellShip has not connected to this server before. Compare the key fingerprint with the one your server "
                                        "administrator gave you. Once trusted, it is saved in your known_hosts file.") +
                            QStringLiteral("\n\n") + fingerprint);
    box->setDetailedText(details.join(QLatin1Char('\n')));
    QPushButton *trust = box->addButton(QObject::tr("Trust and Connect"), QMessageBox::AcceptRole);
    box->addButton(QMessageBox::Cancel);
    box->setDefaultButton(QMessageBox::Cancel);
    QObject::connect(box, &QMessageBox::finished, box, [req, box, trust](int) { shellship_prompt_reply(req, box->clickedButton() == trust, "", false); });
    box->open();
}

static void confirm(quint64 req, const QString &host, const QString &text) {
    auto *box = new QMessageBox(QMessageBox::Question, host, text, QMessageBox::NoButton, parentWindow());
    box->setAttribute(Qt::WA_DeleteOnClose);
    QPushButton *allow = box->addButton(QObject::tr("Allow"), QMessageBox::AcceptRole);
    box->addButton(QObject::tr("Deny"), QMessageBox::RejectRole);
    QObject::connect(box, &QMessageBox::finished, box, [req, box, allow](int) { shellship_prompt_reply(req, box->clickedButton() == allow, "", false); });
    box->open();
}

// e.g. "Confirm user presence for key …": ssh shows it while it waits, and
// ends the prompt itself; ours closes after a while.
static void notice(const QString &host, const QString &text) {
    auto *box = new QMessageBox(QMessageBox::Information, host, text, QMessageBox::Ok, parentWindow());
    box->setAttribute(Qt::WA_DeleteOnClose);
    box->setModal(false);
    box->show();
    QTimer::singleShot(20000, box, &QWidget::close);
}

// An edited server file changed on the server since it was opened.
static void changed(quint64 req, const QString &server, const QString &name) {
    auto *box = new QMessageBox(QMessageBox::Warning, QObject::tr("File Changed on Server"),
                                QStringLiteral("<b>%1</b>").arg(QObject::tr("“%1” Changed on %2").arg(name, server).toHtmlEscaped()), QMessageBox::NoButton, parentWindow());
    box->setTextFormat(Qt::RichText);
    box->setAttribute(Qt::WA_DeleteOnClose);
    box->setInformativeText(QObject::tr("Someone changed the server copy after you opened it. Overwrite it with your version, or replace your version with the server's?"));
    QPushButton *mine = box->addButton(QObject::tr("Overwrite Server"), QMessageBox::DestructiveRole);
    QPushButton *theirs = box->addButton(QObject::tr("Use Server Version"), QMessageBox::AcceptRole);
    box->addButton(QObject::tr("Decide Later"), QMessageBox::RejectRole);
    QObject::connect(box, &QMessageBox::finished, box, [req, box, mine, theirs](int) {
        QAbstractButton *b = box->clickedButton();
        shellship_prompt_reply(req, b == mine || b == theirs, b == theirs ? "server" : "mine", false);
    });
    box->open();
}

void showPrompt(quint64 req, int kind, const QString &host, const QString &text, bool canRemember, bool forKey) {
    switch (kind) {
    case SHELLSHIP_PROMPT_SECRET: secret(req, host, text, canRemember, forKey); break;
    case SHELLSHIP_PROMPT_HOST_KEY: hostKey(req, host, text); break;
    case SHELLSHIP_PROMPT_CONFIRM: confirm(req, host, text.trimmed()); break;
    case SHELLSHIP_PROMPT_CHANGED: changed(req, host, text); break;
    default: notice(host, text.trimmed()); break;
    }
}
