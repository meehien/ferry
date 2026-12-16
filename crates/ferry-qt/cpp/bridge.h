// The C interface of ferry-qt's Rust half (crates/ferry-qt/src/ffi.rs):
// ferry-model for the Qt application. Strings returned by Rust are owned by
// the caller and freed with ferry_free (Qt code wraps them with take()).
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
} FerryHost;

enum { FERRY_PROMPT_NOTICE = 0, FERRY_PROMPT_CONFIRM = 1, FERRY_PROMPT_HOST_KEY = 2, FERRY_PROMPT_SECRET = 3 };
enum { FERRY_EVENT_MOVED = 0, FERRY_EVENT_LOADING = 1, FERRY_EVENT_LOADED = 2, FERRY_EVENT_FAILED = 3 };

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
} FerryEntry;

void ferry_free(char *s);

int32_t ferry_askpass_main(void);
void ferry_init(const FerryHost *host);
void ferry_shutdown(void);
void ferry_poll(void);
void ferry_timer_fired(uint64_t id);
void ferry_prompt_reply(uint64_t req, bool ok, const char *text, bool remember);

uint64_t ferry_browser_new(const char *encoded);
void ferry_browser_free(uint64_t id);
void ferry_browser_navigate(uint64_t id, const char *encoded);
void ferry_browser_back(uint64_t id);
void ferry_browser_forward(uint64_t id);
void ferry_browser_up(uint64_t id);
void ferry_browser_reload(uint64_t id);
bool ferry_browser_can_go_back(uint64_t id);
char *ferry_browser_open(uint64_t id, uint32_t index);
char *ferry_browser_encoded(uint64_t id);
char *ferry_browser_display(uint64_t id);
char *ferry_browser_device(uint64_t id);
bool ferry_browser_remote(uint64_t id);
uint32_t ferry_browser_crumb_count(uint64_t id);
bool ferry_browser_crumb(uint64_t id, uint32_t index, char **label, char **encoded);
uint32_t ferry_browser_entry_count(uint64_t id);
bool ferry_browser_entry(uint64_t id, uint32_t index, FerryEntry *entry);
void ferry_entry_clear(FerryEntry *entry);

char *ferry_format_size(uint64_t bytes);
char *ferry_format_time(int64_t secs);
char *ferry_format_mode(uint32_t mode, bool is_dir, bool is_link);
int32_t ferry_natural_cmp(const char *a, const char *b);
bool ferry_setting_bool(const char *name);
void ferry_set_setting_bool(const char *name, bool value);
void ferry_apply_settings(void);
char *ferry_servers(void);
char *ferry_places(void);
char *ferry_server_location(const char *server, const char *port, const char *folder, char **error);
char *ferry_location_from_uri(const char *uri);

#ifdef __cplusplus
}

#include <QString>

// A Rust string as a QString, freeing the original.
inline QString take(char *s) {
    QString q = s ? QString::fromUtf8(s) : QString();
    ferry_free(s);
    return q;
}
#endif
