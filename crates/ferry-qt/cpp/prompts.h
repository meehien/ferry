#pragma once

#include <QString>

// Show an ssh prompt (FERRY_PROMPT_*); the answer goes to ferry_prompt_reply(req, …).
void showPrompt(quint64 req, int kind, const QString &host, const QString &text, bool canRemember, bool forKey);
