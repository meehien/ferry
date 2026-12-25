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
    void (*toast)(const char *text);
    void (*open_default)(const char *path);
    bool (*secret_available)(void);
    void (*secret_lookup)(uint64_t req, const char *attributes);
    void (*secret_store)(uint64_t req, const char *label, const char *attributes, const char *secret);
} ShellShipHost;

enum { SHELLSHIP_PROMPT_NOTICE = 0, SHELLSHIP_PROMPT_CONFIRM = 1, SHELLSHIP_PROMPT_HOST_KEY = 2, SHELLSHIP_PROMPT_SECRET = 3, SHELLSHIP_PROMPT_CHANGED = 4 };
enum { SHELLSHIP_EVENT_MOVED = 0, SHELLSHIP_EVENT_LOADING = 1, SHELLSHIP_EVENT_LOADED = 2, SHELLSHIP_EVENT_FAILED = 3, SHELLSHIP_EVENT_SIZES = 4, SHELLSHIP_EVENT_LOOK = 5, SHELLSHIP_EVENT_CHANGED = 6, SHELLSHIP_EVENT_JOBS = 10, SHELLSHIP_EVENT_REFRESH = 11,
       SHELLSHIP_EVENT_KEYS = 12, SHELLSHIP_EVENT_DONE = 14, SHELLSHIP_EVENT_LISTED = 15, SHELLSHIP_EVENT_SETTINGS = 16,
       SHELLSHIP_EVENT_OUTPUT_OPENS = 17, SHELLSHIP_EVENT_OUTPUT = 18, SHELLSHIP_EVENT_OUTPUT_ENDS = 19,
       SHELLSHIP_EVENT_ENDED = 20, SHELLSHIP_EVENT_LOG = 21 };
enum { SHELLSHIP_TRANSFER_REFUSED = 0, SHELLSHIP_TRANSFER_NOTHING = 1, SHELLSHIP_TRANSFER_QUEUED = 2, SHELLSHIP_TRANSFER_ASK = 3, SHELLSHIP_TRANSFER_ASK_OLDER = 4 };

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
char *shellship_browser_open(uint64_t id, uint32_t index);
char *shellship_browser_encoded(uint64_t id);
char *shellship_browser_display(uint64_t id);
char *shellship_browser_device(uint64_t id);
bool shellship_browser_remote(uint64_t id);
uint32_t shellship_browser_crumb_count(uint64_t id);
bool shellship_browser_crumb(uint64_t id, uint32_t index, char **label, char **encoded);
uint32_t shellship_browser_entry_count(uint64_t id);
bool shellship_browser_entry(uint64_t id, uint32_t index, ShellShipEntry *entry);
char *shellship_browser_size(uint64_t id, uint32_t index, uint64_t *bytes);
void shellship_view_count_sizes(uint64_t id, bool again);
void shellship_entry_clear(ShellShipEntry *entry);
// What a tab has of its own, marks, filter and free space (tabs.rs).
char *shellship_tab_stored(uint64_t id);
char *shellship_tab_copy(uint64_t id);
char *shellship_tab_title(uint64_t id);
bool shellship_tab_pinned(uint64_t id);
void shellship_tab_pin(uint64_t id, bool on);
char *shellship_tab_colour(uint64_t id); // "#rrggbb" or ""
char *shellship_tab_icon(uint64_t id); // for look::named, or ""
char *shellship_sign_label(const char *id);
char *shellship_signs(const char *text); // rows: group, then id 0x1c label
uint32_t shellship_tab_colour_style(void); // 1: a bar, 2: a tint
bool shellship_tab_badge(uint64_t id, uint32_t size, uint8_t *pixels);
bool shellship_filter_fits(const char *text, const char *name);
void shellship_marks(uint64_t id, uint64_t other, uint8_t *marks, uint32_t n);
char *shellship_mark(uint8_t n);
void shellship_free_space(uint64_t req, uint64_t id);

char *shellship_format_size(uint64_t bytes);
char *shellship_format_time(int64_t secs);
char *shellship_format_mode(uint32_t mode, bool is_dir, bool is_link);
bool shellship_setting_bool(const char *name);
void shellship_set_setting_bool(const char *name, bool value);
void shellship_apply_settings(void);
char *shellship_servers(void);
char *shellship_places(void);
char *shellship_group_style(void); // of the groups in All Connections: shaded, tree or blocks
char *shellship_keystore_set_up_text(void);
char *shellship_location_from_uri(const char *uri);
void shellship_secret_reply(uint64_t req, bool ok, const char *text);
void shellship_browser_navigate_selecting(uint64_t id, const char *encoded, const char *name);

// Copy, move, delete (indices are listing entries of the browser).
int32_t shellship_transfer(uint64_t src, const uint32_t *idx, uint32_t n, uint64_t dst, bool is_move, uint64_t *plan, char **heading, char **body);
int32_t shellship_drop(uint64_t dst, const char *payload, bool is_move, uint64_t *plan, char **heading, char **body);
void shellship_transfer_resolve(uint64_t plan, int32_t how); // 0 cancel, 1 skip, 2 keep both, 3 replace, 4 replace older
// A copy with options of its own.
char *shellship_copying_begin(uint64_t src, const uint32_t *idx, uint32_t n, uint64_t dst);
char *shellship_copying_rows(void);
char *shellship_copying_row(const char *id);
void shellship_copying_set(const char *id, const char *value);
int32_t shellship_copying_start(uint64_t *plan, char **heading, char **body);
char *shellship_drag_payload(uint64_t src, const uint32_t *idx, uint32_t n);
bool shellship_delete_question(uint64_t id, const uint32_t *idx, uint32_t n, bool permanent, char **heading, char **body, char **button);
void shellship_delete(uint64_t id, const uint32_t *idx, uint32_t n, bool permanent);
// The window of a tool (shellship_model::tool). One of the first group opens it.
void shellship_tool_rename(uint64_t id, const uint32_t *idx, uint32_t n);
void shellship_tool_compress(uint64_t id, const uint32_t *idx, uint32_t n);
bool shellship_archives(uint64_t id, const uint32_t *idx, uint32_t n, bool extract);
void shellship_tool_find(uint64_t id, const char *name);
void shellship_tool_link(uint64_t id, const char *to);
void shellship_tool_change_link(uint64_t req, uint64_t id, const char *name); // answered with "" once it is open, or an error
void shellship_tool_tab_options(uint64_t id);
void shellship_tool_add_favorite(uint64_t left, uint64_t right, uint32_t active);
bool shellship_tool_edit_favorite(const char *id);
void shellship_tool_copy_to(uint64_t id, const uint32_t *idx, uint32_t n, const char *tabs, bool is_move);
void shellship_tool_sync(uint64_t left, uint64_t right, uint64_t active, const uint32_t *idx, uint32_t n);
void shellship_tool_saved(void);
void shellship_tool_open_with(uint64_t id, const uint32_t *idx, uint32_t n);
int32_t shellship_tool_transfer(uint64_t *plan, char **heading, char **body);
void shellship_tool_close(void);
void shellship_tool_wait(uint64_t req); // "changed", "done\x1ffolder\x1fname", "failed\x1ferrors", "show\x1ffolder\x1fname", "ask\x1ftitle\x1fvalue", "options", "transfer", "started", "replace" or "close"
bool shellship_tool_replace(void); // the tool of the news "replace" is the open one now
char *shellship_tool_window(void); // its name in layout.rs
bool shellship_tool_halves(void);
bool shellship_tool_checks(void);
void shellship_tool_begin(void);
char *shellship_tool_menu(const uint32_t *lines, uint32_t n); // rows: id, label
char *shellship_tool_buttons(void); // rows: id, label, 1 when it can be pressed
void shellship_tool_act(const char *id, const uint32_t *lines, uint32_t n);
void shellship_tool_answered(const char *text);
// For the main window; empty when no folder is kept in sync, and with "!" before it when something is wrong.
char *shellship_kept(void);
char *shellship_tool_title(void);
char *shellship_tool_rows(void);
char *shellship_tool_row(const char *id);
void shellship_tool_set(const char *id, const char *value);
char *shellship_tool_columns(void);
uint32_t shellship_tool_count(void);
char *shellship_tool_line(uint32_t n);
void shellship_tool_open(uint32_t n);
char *shellship_tool_state(void);
void shellship_tool_press(void);
void shellship_duplicate(uint64_t id, const uint32_t *idx, uint32_t n);
// The checksums window; 0 from shellship_sums_open: nothing to calculate.
uint64_t shellship_sums_open(uint64_t id, const uint32_t *idx, uint32_t n, uint64_t other);
void shellship_sums_close(uint64_t sheet);
char *shellship_sums_kinds(void);
void shellship_sums_calculate(uint64_t sheet, uint32_t kind);
void shellship_sums_wait(uint64_t sheet, uint64_t req);
char *shellship_sums_title(uint64_t sheet);
char *shellship_sums_places(uint64_t sheet);
char *shellship_sums_rows(uint64_t sheet);
char *shellship_sums_status(uint64_t sheet);
char *shellship_sums_compare(uint64_t sheet, const char *sum);
char *shellship_sums_text(uint64_t sheet);
char *shellship_new_folder_name(uint64_t id);
char *shellship_name_problem(uint64_t id, const char *text, const char *initial, bool rename);
void shellship_make(uint64_t id, int32_t kind, const char *name, const uint32_t *idx, uint32_t n); // 0 folder, 1 file, 2 folder with the entries
char *shellship_new_file_name(uint64_t id);
void shellship_show_original(uint64_t id, const char *name);
void shellship_compare(uint64_t id, const uint32_t *idx, uint32_t n, uint64_t other, const uint32_t *other_idx, uint32_t other_n);
char *shellship_names_text(uint64_t id, const uint32_t *idx, uint32_t n, bool urls);
char *shellship_clipboard_forms(void);
void shellship_clipboard_offer(uint64_t id, const uint32_t *idx, uint32_t n, bool cut, void *to, void (*offer)(void *to, const char *type, const char *content));
int32_t shellship_clipboard_paste(uint64_t dst, const char *const *contents, bool *moved, uint64_t *plan, char **heading, char **body);
void shellship_rename(uint64_t id, const char *old_name, const char *new_name);

// The transfer queue.
typedef struct {
    uint64_t id;
    char *title;
    char *status;
    double fraction; // -1: unknown
    int32_t state;   // 0 queued, 1 running, 2 paused, 3 done, 4 failed, 5 stopped
    int32_t op;      // 0 copy, 1 move, 2 delete, 3 permissions and owners
    uint32_t errors; // for shellship_job_errors
    bool waits;      // for its turn (queued) or for the user (paused)
} ShellShipJob;
uint32_t shellship_job_count(void); // first: the others read the list as it was then
uint64_t shellship_job_id(uint32_t index);
bool shellship_job(uint32_t index, ShellShipJob *job);
void shellship_job_clear(ShellShipJob *job);
char *shellship_job_errors(uint64_t id);
void shellship_job_action(uint64_t id, int32_t action); // 0 pause, 1 resume, 2 stop, 3 retry, 4 remove, 5 start now
void shellship_jobs_clear_finished(void);
void shellship_jobs_pause_all(bool pause);
char *shellship_job_menu(uint64_t id);
void shellship_job_act(uint64_t id, const char *what);
char *shellship_quit_question(void);

// When all transfers are done (`n`: the place in shellship_then_labels), see log.rs.
char *shellship_then_labels(void);
int32_t shellship_then(void);
void shellship_then_choose(int32_t n);
uint32_t shellship_then_seconds(int32_t n);
char *shellship_then_question(int32_t n, uint32_t left);
void shellship_then_do(int32_t n);

// The logs: 0 transfers, 1 connections.
char *shellship_log_lines(int32_t which, uint64_t after);
char *shellship_log_text(int32_t which);
bool shellship_log_is_empty(int32_t which);
char *shellship_log_note(int32_t which);
void shellship_log_clear(int32_t which);
char *shellship_log_save(int32_t which, const char *file);
void shellship_log_follow(int32_t which, bool on);

// Opening and editing.
void shellship_open_file(const char *encoded, bool editor);
void shellship_open_files(uint64_t id, const uint32_t *idx, uint32_t n, bool editor);
bool shellship_double_click_edits(void);
char *shellship_open_terminal(const char *encoded);
char *shellship_open_vscode(const char *encoded);

// The user's own commands, and editors for file types: `list` is "commands" or "editors" (see commands.rs).
char *shellship_commands(const char *list);
void shellship_command_remove(const char *list, const char *id);
void shellship_command_shift(const char *list, const char *id, int32_t step);
char *shellship_command_begin(const char *list, const char *id);
char *shellship_command_rows(void);
char *shellship_command_row(const char *id);
void shellship_command_set(const char *id, const char *value);
char *shellship_command_save(void);
void shellship_command_run(const char *id, uint64_t browser, const uint32_t *idx, uint32_t n);
void shellship_command_stop(uint64_t window);

// Settings, session, favorites, Quick Open.
char *shellship_setting(const char *name);
bool shellship_set_setting(const char *name, const char *value);
// The Settings window (see options.rs). Setters return null, or why not.
char *shellship_option_pages(void);
char *shellship_options(const char *page);
char *shellship_option(const char *id);
char *shellship_option_search(const char *text);
char *shellship_option_search_pages(const char *text);
char *shellship_option_set(const char *id, const char *value);
char *shellship_option_reset(const char *id);
char *shellship_option_takes(const char *id, const char *keys); // null, or the question: heading \x1f text; `keys` null: the default
char *shellship_settings_export(const char *file);
char *shellship_settings_import(const char *file);
// Connections, and the one that the connection window shows (see options.rs).
char *shellship_sites(const char *words); // depth, title, label (empty: a group), group, open, colour, tip, connected, pinned
void shellship_site_fold(const char *group, bool closed);
void shellship_site_pin(const char *label, bool on);
char *shellship_site_location(const char *label);
void shellship_site_begin(const char *label);
void shellship_site_show(const char *label);
char *shellship_site_state(void);
char *shellship_site_rows(void);
char *shellship_site_quick_rows(void);
char *shellship_site_row(const char *id);
void shellship_site_set(const char *id, const char *value);
char *shellship_site_save(bool list, char **problem);
void shellship_site_duplicate(void);
void shellship_site_remove(void);
char *shellship_sites_import(const char *path);
char *shellship_location_server(const char *encoded);
void shellship_server_info(uint64_t req, const char *encoded);
// Close its connection; its tabs say so.
void shellship_disconnect(const char *server);
bool shellship_browser_on_server(uint64_t id, const char *server);
char *shellship_session_tabs(uint32_t pane, uint32_t *selected);
uint32_t shellship_session_active(void);
void shellship_save_session(const char *left, uint32_t left_selected, const char *right, uint32_t right_selected, uint32_t active);
bool shellship_is_favorite(const char *id);
void shellship_remove_favorite(const char *id);
char *shellship_pair(const char *id); // the folders for both panes, or null
void shellship_quickopen_begin(uint64_t active, uint64_t other);
char *shellship_quickopen_rank(const char *query, uint32_t limit);

// SSH keys.
char *shellship_keys(void);
int32_t shellship_agent_count(void);
char *shellship_key_public(const char *path);
void shellship_key_agent(const char *path, bool add);
char *shellship_key_types(void);
char *shellship_ssh_dir(void);
char *shellship_key_default_comment(void);
void shellship_key_generate(uint32_t kind, const char *file, const char *comment, const char *passphrase);
void shellship_key_change_passphrase(const char *path, const char *old_passphrase, const char *new_passphrase);
void shellship_key_install(const char *path, const char *server);
char *shellship_key_trash(const char *path);
char *shellship_key_choices(void); // path to keep, name
void shellship_key_for_all(const char *path, bool all);
char *shellship_key_look_at(const char *path); // "1" with a passphrase, "0" without, "!<error>"
void shellship_key_import(uint64_t req, const char *path, const char *passphrase, bool save);
void shellship_key_save_passphrase(uint64_t req, const char *path, const char *passphrase);

// ShellShip's encrypted key store.
char *shellship_keystore_state(void);
char *shellship_keystore_controls(void);
char *shellship_keystore_hint(void);
void shellship_keystore_create(const char *password);
void shellship_keystore_unlock(void);
void shellship_keystore_lock(void);
void shellship_keystore_change_password(const char *old_password, const char *new_password);
void shellship_keystore_generate(uint32_t kind, const char *comment);
void shellship_keystore_export(const char *id, const char *path, const char *passphrase);
void shellship_keystore_remove(const char *id);
char *shellship_known_hosts(void);
char *shellship_forget_known_host(uint32_t line);

// Columns, tags, workspaces.
// `id`: of a tab, for the options its folder uses; 0 for the general ones.
char *shellship_columns(uint64_t id, bool remote, uint32_t pane);
void shellship_column_show(uint64_t id, const char *column, bool remote, bool on);
void shellship_column_move(uint64_t id, const char *column, bool remote, int32_t step);
void shellship_column_order(uint64_t id, const char *shown, bool remote);
void shellship_column_widths(uint32_t pane, const char *widths); // "id\twidth" per line
void shellship_columns_reset(uint64_t id, uint32_t pane);
int32_t shellship_column_edge(int32_t left, int32_t left_least, int32_t right, int32_t right_least, int32_t by); // the new left width
int32_t shellship_column_least(void);
// How a tab's folder is shown, its groups, and the window with its options (views.rs).
char *shellship_view(uint64_t id);
void shellship_view_sort(uint64_t id, const char *column, bool descending);
void shellship_view_set(uint64_t id, const char *option, const char *value);
bool shellship_view_groups(uint64_t id, uint32_t *places, uint32_t n);
char *shellship_view_group(uint64_t id, uint32_t place, uint32_t count);
void shellship_view_group_toggle(uint64_t id, uint32_t place);
char *shellship_view_group_kinds(void);
void shellship_view_begin(uint64_t id);
char *shellship_view_rows(void);
char *shellship_view_row(const char *id);
void shellship_view_row_set(const char *id, const char *value);
char *shellship_view_back(void);
void shellship_view_go_back(void);
char *shellship_view_question(void);
void shellship_view_apply_to_all(void);
char *shellship_tag_colours(void);
char *shellship_toggle_tag(uint64_t id, const uint32_t *idx, uint32_t n, const char *tag);
char *shellship_workspaces(void);
char *shellship_workspace_tabs(const char *name, uint32_t pane, uint32_t *selected, uint32_t *active);
void shellship_save_workspace(const char *name, const char *left, uint32_t left_selected, const char *right, uint32_t right_selected, uint32_t active);
void shellship_delete_workspace(const char *name);

// Quick Select, Sync Browsing, locations.
bool shellship_pattern_matches(const char *patterns, const char *name);
char *shellship_mirror_step(const char *from, const char *to);
char *shellship_location_parent(const char *encoded);
char *shellship_location_join(const char *encoded, const char *name);
char *shellship_location_display(const char *encoded);

// Get Info, Preview, listing (results come as SHELLSHIP_EVENT_DONE / SHELLSHIP_EVENT_LISTED).
void shellship_total_size(uint64_t req, const char *targets);
// Permissions and owners (shellship-model's properties.rs). `form`: user, group, mode, enclosed (1/0), files inside, folders inside, by tabs.
void shellship_properties_load(uint64_t req, uint64_t id, const uint32_t *idx, uint32_t n);
char *shellship_properties_about(uint64_t req);
char *shellship_properties_rows(void);
char *shellship_properties_view(uint64_t req, const char *form);
char *shellship_properties_click(uint64_t req, const char *mode, uint32_t bit);
void shellship_properties_apply(uint64_t req, uint64_t sheet, const char *form);
void shellship_properties_free(uint64_t req);
void shellship_preview_fetch(uint64_t req, const char *encoded, uint64_t size);
bool shellship_is_image(const char *name);
char *shellship_text_of(const char *path, bool *cut);
void shellship_list(uint64_t req, const char *encoded);
char *shellship_listed(uint64_t req);

// Toolbar (shared with the GTK version): see src/toolbar.rs.
char *shellship_toolbar(void);
bool shellship_toolbar_shows_label(const char *id, bool action_label);
void shellship_toolbar_set_label(const char *id, int32_t shown);
void shellship_toolbar_set(const char *name, const char *value);
bool shellship_toolbar_drop(const char *payload, const char *zone, uint32_t index);
void shellship_toolbar_reset(void);
char *shellship_toolbar_items(void); // id, label, icon, tip, kind, action, main button (1/0); fields and rows as in options.rs
// The menu of the item at a place ("end:2", or empty): rows of do (id, label, 1 or 0 for one of a choice), action (id),
// sub (label) up to its end, and line.
char *shellship_toolbar_menu(const char *place);
void shellship_toolbar_act(const char *place, const char *id);
// The colours of the theme: name \t #rrggbb per line; empty: the desktop's.
char *shellship_theme(void);
void shellship_theme_reset(void);
char *shellship_colour_choices(const char *id); // for an option that is a colour: name \t #rrggbb per line
char *shellship_icon_svg(const char *name, const char *colour);
char *shellship_folder_svg(const char *colour);
// About ShellShip: name, version, what it is, copyright, address, address as it is read, licence; one per line.
char *shellship_about(void);
char *shellship_window(int32_t *width, int32_t *height, bool *maximized);
void shellship_save_window(int32_t width, int32_t height, bool maximized, const char *geometry);

// Names, keys and menus (actions.rs). An action: label, keys. A menu ("bar", "main", "selection", "folder", "tab",
// "connections", "top-connections" or "connections-button"): rows of do (id, label), sub (label) up to its
// end, heading (title), site (label, title, pinned), own (name) and line.
enum { SHELLSHIP_MENU_FILES = 1, SHELLSHIP_MENU_FOLDERS = 2, SHELLSHIP_MENU_LINK = 4, SHELLSHIP_MENU_ARCHIVE = 8, SHELLSHIP_MENU_REMOTE = 16 };
bool shellship_wide_tabs(void); // of the theme
// Where things are, for all front ends (arrange.rs).
bool shellship_menu_button_in_toolbar(bool toolbar, bool menu_bar);
int32_t shellship_program_icon(bool beside_tools, int32_t tool, int32_t text);
int32_t shellship_new_tab_place(int32_t tabs, int32_t start, int32_t end, int32_t width, int32_t gap); // tabs < 0: none
char *shellship_tip(const char *text, const char *id); // "text (Ctrl+R)"
char *shellship_hidden_items(uint32_t n);
char *shellship_action(const char *id);
// Rows for the list of shortcuts: heading (or empty), action, keys.
char *shellship_shortcuts(void);
char *shellship_menu(const char *name, int32_t facts);

// The measures of windows, from the size of a character, a line and the screen (layout.rs).
// A height of 0: as high as the content.
void shellship_window_size(const char *name, int32_t character, int32_t line, int32_t room_width, int32_t room_height, int32_t *width, int32_t *height);
int32_t shellship_window_highest(int32_t room);
int32_t shellship_layout_unit(int32_t line);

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
