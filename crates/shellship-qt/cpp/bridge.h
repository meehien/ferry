// The C interface of shellship-qt's Rust half (crates/shellship-qt/src/ffi.rs):
// shellship-model for the Qt application. Strings returned by Rust are owned by
// the caller and freed with shellship_free (Qt code wraps them with take()).
#pragma once

#include <stdbool.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct {
    void (*wake)(void);
    void (*timer)(uint64_t id, uint32_t ms);
    char *(*trash)(const char *path);
    void (*prompt)(uint64_t req, int32_t kind, const char *host, const char *text, bool can_remember, bool for_key);
    void (*event)(uint64_t id, int32_t kind, const char *text);
} ShellShipHost;

enum { SHELLSHIP_PROMPT_NOTICE = 0, SHELLSHIP_PROMPT_CONFIRM = 1, SHELLSHIP_PROMPT_HOST_KEY = 2, SHELLSHIP_PROMPT_SECRET = 3 };
enum { SHELLSHIP_EVENT_MOVED = 0, SHELLSHIP_EVENT_LOADING = 1, SHELLSHIP_EVENT_LOADED = 2, SHELLSHIP_EVENT_FAILED = 3 };

typedef struct {
    char *name;
    char *owner;
    char *group;
    uint64_t size;
    int64_t mtime;
    uint32_t mode;
    bool has_mtime;
    bool has_mode;
    bool is_dir;
    bool is_link;
    bool hidden;
    bool executable;
} ShellShipEntry;

void shellship_free(char *s);

int32_t shellship_askpass_main(void);
void shellship_init(const ShellShipHost *host);
void shellship_shutdown(void);
void shellship_poll(void);
void shellship_timer_fired(uint64_t id);
void shellship_prompt_reply(uint64_t req, bool ok, const char *text, bool remember);

uint64_t shellship_browser_new(const char *encoded);
void shellship_browser_free(uint64_t id);
void shellship_browser_navigate(uint64_t id, const char *encoded);
void shellship_browser_back(uint64_t id);
void shellship_browser_forward(uint64_t id);
void shellship_browser_up(uint64_t id);
void shellship_browser_reload(uint64_t id);
bool shellship_browser_can_go_back(uint64_t id);
char *shellship_browser_open(uint64_t id, uint32_t index);
char *shellship_browser_encoded(uint64_t id);
char *shellship_browser_display(uint64_t id);
char *shellship_browser_device(uint64_t id);
bool shellship_browser_remote(uint64_t id);
uint32_t shellship_browser_crumb_count(uint64_t id);
bool shellship_browser_crumb(uint64_t id, uint32_t index, char **label, char **encoded);
uint32_t shellship_browser_entry_count(uint64_t id);
bool shellship_browser_entry(uint64_t id, uint32_t index, ShellShipEntry *entry);
void shellship_entry_clear(ShellShipEntry *entry);

char *shellship_format_size(uint64_t bytes);
char *shellship_format_time(int64_t secs);
char *shellship_format_mode(uint32_t mode, bool is_dir, bool is_link);
int32_t shellship_natural_cmp(const char *a, const char *b);
bool shellship_setting_bool(const char *name);
void shellship_set_setting_bool(const char *name, bool value);
void shellship_apply_settings(void);
char *shellship_servers(void);
char *shellship_places(void);
char *shellship_server_location(const char *server, const char *port, const char *folder, char **error);
char *shellship_location_from_uri(const char *uri);

#ifdef __cplusplus
}

#include <QString>

// A Rust string as a QString, freeing the original.
inline QString take(char *s) {
    QString q = s ? QString::fromUtf8(s) : QString();
    shellship_free(s);
    return q;
}
#endif
