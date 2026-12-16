#pragma once

#include <QString>

// Show an ssh prompt (SHELLSHIP_PROMPT_*); the answer goes to shellship_prompt_reply(req, …).
void showPrompt(quint64 req, int kind, const QString &host, const QString &text, bool canRemember, bool forKey);
