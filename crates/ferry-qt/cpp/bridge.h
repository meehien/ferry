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
    void (*toast)(const char *text);
    void (*open_default)(const char *path);
    bool (*secret_available)(void);
    void (*secret_lookup)(uint64_t req, const char *attributes);
    void (*secret_store)(uint64_t req, const char *label, const char *attributes, const char *secret);
} FerryHost;

enum { FERRY_PROMPT_NOTICE = 0, FERRY_PROMPT_CONFIRM = 1, FERRY_PROMPT_HOST_KEY = 2, FERRY_PROMPT_SECRET = 3, FERRY_PROMPT_CHANGED = 4 };
enum { FERRY_EVENT_MOVED = 0, FERRY_EVENT_LOADING = 1, FERRY_EVENT_LOADED = 2, FERRY_EVENT_FAILED = 3, FERRY_EVENT_JOBS = 10, FERRY_EVENT_REFRESH = 11,
       FERRY_EVENT_KEYS = 12, FERRY_EVENT_SYNC = 13, FERRY_EVENT_DONE = 14, FERRY_EVENT_LISTED = 15 };
enum { FERRY_TRANSFER_REFUSED = 0, FERRY_TRANSFER_NOTHING = 1, FERRY_TRANSFER_QUEUED = 2, FERRY_TRANSFER_ASK = 3 };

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
    char *tags;
    int64_t created;
    int64_t accessed;
    bool has_created;
    bool has_accessed;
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
void ferry_secret_reply(uint64_t req, bool ok, const char *text);
void ferry_browser_navigate_selecting(uint64_t id, const char *encoded, const char *name);

// Copy, move, delete (indices are listing entries of the browser).
int32_t ferry_transfer(uint64_t src, const uint32_t *idx, uint32_t n, uint64_t dst, bool is_move, uint64_t *plan, char **heading, char **body);
int32_t ferry_drop(uint64_t dst, const char *payload, bool is_move, uint64_t *plan, char **heading, char **body);
void ferry_transfer_resolve(uint64_t plan, int32_t how); // 0 cancel, 1 skip, 2 keep both, 3 replace
char *ferry_drag_payload(uint64_t src, const uint32_t *idx, uint32_t n);
bool ferry_delete_question(uint64_t id, const uint32_t *idx, uint32_t n, bool permanent, char **heading, char **body, char **button);
void ferry_delete(uint64_t id, const uint32_t *idx, uint32_t n, bool permanent);
char *ferry_new_folder_name(uint64_t id);
char *ferry_name_problem(uint64_t id, const char *text, const char *initial, bool rename);
void ferry_make_folder(uint64_t id, const char *name);
void ferry_rename(uint64_t id, const char *old_name, const char *new_name);

// The transfer queue.
typedef struct {
    uint64_t id;
    char *title;
    char *status;
    double fraction; // -1: unknown
    int32_t state;   // 0 queued, 1 running, 2 paused, 3 done, 4 failed, 5 stopped
    int32_t op;      // 0 copy, 1 move, 2 delete
} FerryJob;
uint32_t ferry_job_count(void);
bool ferry_job(uint32_t index, FerryJob *job);
void ferry_job_clear(FerryJob *job);
void ferry_job_action(uint64_t id, int32_t action); // 0 pause, 1 resume, 2 stop, 3 retry, 4 remove, 5 start now
void ferry_jobs_clear_finished(void);
void ferry_jobs_pause_all(bool pause);
uint32_t ferry_jobs_active(void);

// Opening and editing.
void ferry_open_file(const char *encoded, bool editor);
bool ferry_double_click_edits(void);
char *ferry_open_terminal(const char *encoded);
char *ferry_open_vscode(const char *encoded);

// Settings, session, favorites, Quick Open.
char *ferry_setting(const char *name);
bool ferry_set_setting(const char *name, const char *value);
char *ferry_terminals(void);
char *ferry_session_tabs(uint32_t pane, uint32_t *selected);
uint32_t ferry_session_active(void);
void ferry_save_session(const char *left, uint32_t left_selected, const char *right, uint32_t right_selected, uint32_t active);
bool ferry_is_favorite(const char *encoded);
void ferry_set_favorite(const char *encoded, bool on);
void ferry_quickopen_begin(uint64_t active, uint64_t other);
char *ferry_quickopen_rank(const char *query, uint32_t limit);

// SSH keys.
char *ferry_keys(void);
int32_t ferry_agent_count(void);
char *ferry_key_public(const char *path);
void ferry_key_agent(const char *path, bool add);
char *ferry_key_types(void);
char *ferry_ssh_dir(void);
char *ferry_key_default_comment(void);
void ferry_key_generate(uint32_t kind, const char *file, const char *comment, const char *passphrase);
void ferry_key_change_passphrase(const char *path, const char *old_passphrase, const char *new_passphrase);
void ferry_key_install(const char *path, const char *server);
char *ferry_key_trash(const char *path);
char *ferry_known_hosts(void);
char *ferry_forget_known_host(uint32_t line);

// Compare and Sync.
void ferry_sync_compare(uint64_t left, uint64_t right, uint32_t mode, bool subfolders, bool hidden, bool delete_orphans, bool size_only);
uint32_t ferry_sync_count(void);
char *ferry_sync_item(uint32_t index);
void ferry_sync_run(const uint32_t *idx, uint32_t n);

// Columns, tags, encodings, workspaces.
char *ferry_columns(bool remote);
void ferry_column_show(const char *id, bool remote, bool on);
void ferry_column_move(const char *id, bool remote, int32_t step);
void ferry_column_order(const char *shown, bool remote);
void ferry_column_width(const char *id, int32_t width);
void ferry_columns_reset(void);
char *ferry_tag_colours(void);
char *ferry_toggle_tag(uint64_t id, const uint32_t *idx, uint32_t n, const char *tag);
char *ferry_charsets(void);
char *ferry_encoding(uint64_t id);
void ferry_set_encoding(uint64_t id, const char *charset);
bool ferry_same_server(uint64_t a, uint64_t b);
char *ferry_workspaces(void);
char *ferry_workspace_tabs(const char *name, uint32_t pane, uint32_t *selected, uint32_t *active);
void ferry_save_workspace(const char *name, const char *left, uint32_t left_selected, const char *right, uint32_t right_selected, uint32_t active);
void ferry_delete_workspace(const char *name);

// Quick Select, Sync Browsing, locations.
bool ferry_pattern_matches(const char *patterns, const char *name);
char *ferry_mirror_step(const char *from, const char *to);
char *ferry_location_parent(const char *encoded);
char *ferry_location_join(const char *encoded, const char *name);
char *ferry_location_display(const char *encoded);

// Get Info, Preview, listing (results come as FERRY_EVENT_DONE / FERRY_EVENT_LISTED).
void ferry_total_size(uint64_t req, const char *targets);
void ferry_chmod(uint64_t req, const char *targets, uint32_t mode, bool recursive);
char *ferry_mode_string(uint32_t mode);
void ferry_preview_fetch(uint64_t req, const char *encoded, uint64_t size);
bool ferry_is_image(const char *name);
char *ferry_text_of(const char *path, bool *cut);
void ferry_list(uint64_t req, const char *encoded);
char *ferry_listed(uint64_t req);

// Toolbar (shared with the GTK version): see src/toolbar.rs.
char *ferry_toolbar(void);
bool ferry_toolbar_shows_label(const char *id, bool action_label);
void ferry_toolbar_set_label(const char *id, int32_t shown);
void ferry_toolbar_set(const char *name, const char *value);
bool ferry_toolbar_drop(const char *payload, const char *zone, uint32_t index);
void ferry_toolbar_reset(void);
char *ferry_accents(void);
char *ferry_window(int32_t *width, int32_t *height, bool *maximized);
void ferry_save_window(int32_t width, int32_t height, bool maximized, const char *geometry);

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
