/* Loaded into shellship with LD_PRELOAD (see docs/layout.md): writes what is wrong with
   the layout of the windows that are shown to the file $LAYOUT_CHECK. */
#include <adwaita.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static FILE *out;
static GHashTable *said;
static const char *title = "";

typedef struct { gboolean small; int left, right; char *name; GType type; GtkWidget *parent; } Edge;
static GArray *edges;

static void say(const char *what, const char *detail) {
    char *line = g_strdup_printf("%s\t%s\t%s", title, what, detail);
    if (g_hash_table_add(said, line)) {
        fprintf(out, "%s\n", line);
        fflush(out);
    }
}

static const char *text_of(GtkWidget *w) {
    if (GTK_IS_LABEL(w)) return gtk_label_get_text(GTK_LABEL(w));
    for (GtkWidget *c = gtk_widget_get_first_child(w); c; c = gtk_widget_get_next_sibling(c)) {
        const char *t = text_of(c);
        if (t && *t) return t;
    }
    const char *tip = gtk_widget_get_tooltip_text(w);
    return tip ? tip : "";
}

static char *name(GtkWidget *w) {
    char *t = g_strndup(text_of(w), 60), *end = NULL;
    g_utf8_validate(t, -1, (const char **)&end);
    if (end) *end = 0;
    g_strdelimit(t, "\n", ' ');
    char *s = g_strdup_printf("%s “%s”", G_OBJECT_TYPE_NAME(w), t);
    g_free(t);
    return s;
}

static gboolean is(GtkWidget *w, const char *type) {
    GType t = g_type_from_name(type);
    return t && g_type_is_a(G_OBJECT_TYPE(w), t);
}

static gboolean within(GtkWidget *w, const char *type) {
    for (; w; w = gtk_widget_get_parent(w))
        if (is(w, type)) return TRUE;
    return FALSE;
}

static gboolean control(GtkWidget *w) {
    // The arrows of a spin button and the parts of an entry belong to it.
    if (within(gtk_widget_get_parent(w), "GtkEditable") || within(gtk_widget_get_parent(w), "GtkSpinButton")) return FALSE;
    return GTK_IS_EDITABLE(w) || GTK_IS_BUTTON(w) || GTK_IS_SWITCH(w) || GTK_IS_DROP_DOWN(w) || GTK_IS_CHECK_BUTTON(w) || GTK_IS_MENU_BUTTON(w);
}

static gboolean loose(GtkWidget *w) {
    return GTK_IS_VIEWPORT(w) || GTK_IS_SCROLLED_WINDOW(w) || GTK_IS_STACK(w) || GTK_IS_REVEALER(w) || GTK_IS_OVERLAY(w) || GTK_IS_LIST_BASE(w) || GTK_IS_COLUMN_VIEW(w) || GTK_IS_EDITABLE(w) ||
        GTK_IS_TEXT_VIEW(w) || GTK_IS_WINDOW(w) || is(w, "AdwTabBar") || is(w, "AdwTabBox") || is(w, "AdwTab") || is(w, "AdwToolbarView") || is(w, "AdwDialog") || is(w, "AdwDialogHost") || is(w, "AdwFloatingSheet") || is(w, "AdwBreakpointBin") || is(w, "AdwEntryRow") || within(w, "AdwEntryRow") ||
        is(w, "GtkColumnListView") || is(w, "GtkColumnViewRowWidget") || is(w, "GtkSwitch") || is(w, "GtkScrollbar") || is(w, "GtkRange") || is(w, "GtkGizmo") || is(w, "AdwToastOverlay") || is(w, "AdwIndicatorBin") || is(w, "AdwFadingLabel") || GTK_IS_PICTURE(w) || GTK_IS_IMAGE(w);
}

/* The only thing in a button, if that is a picture. */
static GtkWidget *picture_of(GtkWidget *w) {
    GtkWidget *found = NULL;
    for (; w; w = found) {
        found = NULL;
        for (GtkWidget *c = gtk_widget_get_first_child(w); c; c = gtk_widget_get_next_sibling(c)) {
            if (!gtk_widget_get_mapped(c) || GTK_IS_NATIVE(c)) continue;
            if (found) return NULL;
            found = c;
        }
        if (found && GTK_IS_IMAGE(found)) return found;
    }
    return NULL;
}

/* The rule for buttons (docs/layout.md): a picture is in the middle of its button, a button in the middle of its line, and
   one at the end of a line of ours is as far from there as from the top and the bottom. */
static void button(GtkWidget *w) {
    GtkWidget *p = picture_of(w), *line = w, *last = NULL;
    graphene_rect_t own, r;
    if (!p || !gtk_widget_compute_bounds(w, w, &own)) return;
    float left, right, top, bottom;
#define GAPS(in, of) (left = of.origin.x - in.origin.x, right = in.origin.x + in.size.width - of.origin.x - of.size.width, \
                      top = of.origin.y - in.origin.y, bottom = in.origin.y + in.size.height - of.origin.y - of.size.height)
    char *n = name(w), *d = NULL;
    // The button with its padding, as it lights up.
    if (gtk_widget_compute_bounds(p, w, &r)) {
        GAPS(own, r);
        if (ABS(left - right) > 1 || ABS(top - bottom) > 1)
            say("a picture that is not in the middle", d = g_strdup_printf("%s %.0f left, %.0f right, %.0f above, %.0f below", n, left, right, top, bottom));
        g_clear_pointer(&d, g_free);
    }
    while (line && !GTK_IS_LIST_BOX_ROW(line) && !is(line, "AdwTab") && !gtk_widget_has_css_class(line, "line")) line = gtk_widget_get_parent(line);
    graphene_rect_t all;
    if (line && gtk_widget_get_valign(w) != GTK_ALIGN_START && gtk_widget_compute_bounds(line, line, &all) && gtk_widget_compute_bounds(w, line, &r)) {
        GAPS(all, r);
        // Lines of more than one part have buttons that belong to one of them.
        gboolean one = all.size.height < 60;
        say("measured", n);
        if (one && (ABS(top - bottom) > 1 || top < 3))
            say("a button that is not in the middle of its line", d = g_strdup_printf("%s %.0f above, %.0f below", n, top, bottom));
        g_clear_pointer(&d, g_free);
        // The lines of libadwaita have its own distance at the end.
        for (GtkWidget *c = gtk_widget_get_parent(w); c && c != line && !last; c = gtk_widget_get_parent(c))
            if (GTK_IS_BOX(c) && gtk_widget_get_last_child(c) != w) last = c;
        gboolean ours = !is(line, "AdwPreferencesRow");
        if (one && ours && !last && right < 40 && ABS(right - top) > 1)
            say("a button that is not at the end of its line", d = g_strdup_printf("%s %.0f to the end, %.0f above", n, right, top));
        g_free(d);
    }
    g_free(n);
}

static GtkWidget *named(GtkWidget *w, const char *id) {
    if (!g_strcmp0(gtk_widget_get_name(w), id)) return w;
    for (GtkWidget *c = gtk_widget_get_first_child(w); c; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget *found = named(c, id);
        if (found) return found;
    }
    return NULL;
}

/* The right edge of the last tab, or -1. */
static float last_tab(GtkWidget *w, GtkWidget *row) {
    graphene_rect_t r;
    if (is(w, "AdwTab")) return gtk_widget_get_mapped(w) && gtk_widget_compute_bounds(w, row, &r) && r.size.width > 0 ? r.origin.x + r.size.width : -1;
    float last = -1;
    for (GtkWidget *c = gtk_widget_get_first_child(w); c; c = gtk_widget_get_next_sibling(c)) last = MAX(last, last_tab(c, row));
    return last;
}

/* "+" is beside the last tab, unless the tabs need more room than there is. */
static void new_tab(GtkWidget *bar) {
    GtkWidget *row = gtk_widget_get_parent(bar), *add = named(row, "new-tab"), *end = adw_tab_bar_get_end_action_widget(ADW_TAB_BAR(bar));
    graphene_rect_t r, e;
    float last = last_tab(bar, row);
    say("measured", "new tab");
    if (!add || !gtk_widget_get_mapped(add) || !gtk_widget_compute_bounds(add, row, &r)) { say("no button for a new tab", ""); return; }
    if (last < 0 || !end || !gtk_widget_compute_bounds(end, row, &e) || last > e.origin.x) return;
    if (r.origin.x < last || r.origin.x - last > 12) {
        char *d = g_strdup_printf("%.0f after it", r.origin.x - last);
        say("+ is not beside the last tab", d);
        g_free(d);
    }
}

static GtkWidget *first_of(GtkWidget *w, const char *type) {
    if (is(w, type)) return w;
    for (GtkWidget *c = gtk_widget_get_first_child(w); c; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget *found = first_of(c, type);
        if (found) return found;
    }
    return NULL;
}

/* The window has â°, and nothing of the toolbar is after it. */
static void top(GtkWidget *window) {
    GtkWidget *more = named(window, "menu-button");
    say("measured", "toolbar");
    // Without a toolbar the menu bar has everything (menu_button in arrange.rs).
    GtkWidget *titles = first_of(window, "GtkPopoverMenuBar");
    if ((!more || !gtk_widget_get_mapped(more)) && !(titles && gtk_widget_get_mapped(titles))) say("no menu button", "");
    for (GtkWidget *c = more ? gtk_widget_get_next_sibling(more) : NULL; c; c = gtk_widget_get_next_sibling(c))
        if (gtk_widget_get_mapped(c) && !is(c, "GtkWindowControls")) say("something after the menu button", G_OBJECT_TYPE_NAME(c));
}

static void look(GtkWidget *w, GtkWidget *window) {
    // Nothing to see, or its place is not calculated yet.
    if (!gtk_widget_get_mapped(w) || gtk_widget_get_opacity(w) == 0 || gtk_widget_get_width(w) <= 0 || gtk_widget_get_height(w) <= 0) return;
    gboolean in_list = within(w, "GtkListItemBase") || within(w, "GtkListItemWidget") || within(w, "GtkColumnViewCellWidget") || within(w, "GtkListBase");
    // A path is as long as it is, and its end says what it is.
    if (GTK_IS_LABEL(w) && *gtk_label_get_text(GTK_LABEL(w)) != '/' && !in_list && pango_layout_is_ellipsized(gtk_label_get_layout(GTK_LABEL(w))) && !within(w, "AdwTab")) {
        char *n = name(w);
        say("text is cut", n);
        g_free(n);
    }
    if (is(w, "AdwTabBar")) new_tab(w);
    if (GTK_IS_BUTTON(w) && !within(w, "GtkSpinButton") && !within(w, "GtkScrollbar")) button(w);
    graphene_rect_t r;
    if (control(w) && !in_list && !GTK_IS_TEXT(w) && !within(w, "AdwHeaderBar") && !within(w, "AdwTabBar") && gtk_widget_compute_bounds(w, window, &r)) {
        char *n = name(w);
        // A window that opens or closes is drawn smaller: its own measure, and no edges.
        graphene_rect_t own = r;
        (void)!gtk_widget_compute_bounds(w, w, &own);
        if (MIN(own.size.width, own.size.height) < 20 && !GTK_IS_CHECK_BUTTON(w) && !within(gtk_widget_get_parent(w), "GtkEditable") && !within(w, "GtkSpinButton") && !within(w, "GtkSearchEntry")) {
            char *d = g_strdup_printf("%s %.0f x %.0f", n, own.size.width, own.size.height);
            say("small to click", d);
            g_free(d);
        }
        Edge e = {picture_of(w) != NULL, (int)r.origin.x, (int)(r.origin.x + r.size.width), n, G_OBJECT_TYPE(w), gtk_widget_get_parent(w)};
        // Of buttons in a row only the last one ends a line.
        GtkWidget *next = GTK_IS_BUTTON(w) ? gtk_widget_get_next_sibling(w) : NULL;
        if (next && GTK_IS_BUTTON(next) && gtk_widget_get_mapped(next)) e.right = -1000 * (int)edges->len;
        if (ABS(own.size.width - r.size.width) < 0.5) g_array_append_val(edges, e);
        else g_free(n);
    }
    gboolean free_parts = loose(w);
    for (GtkWidget *c = gtk_widget_get_first_child(w); c; c = gtk_widget_get_next_sibling(c)) {
        if (!gtk_widget_get_mapped(c) || GTK_IS_NATIVE(c)) continue;
        graphene_rect_t a, both;
        // Many tabs are scrolled, and a new one slides to its place.
        if (!free_parts && !in_list && !is(c, "AdwTab") && gtk_widget_compute_bounds(c, w, &a) && a.size.width > 0 && a.size.height > 0) {
            if (a.origin.x < -1 || a.origin.y < -1 || a.origin.x + a.size.width > gtk_widget_get_width(w) + 3 || a.origin.y + a.size.height > gtk_widget_get_height(w) + 3) {
                char *n = name(c), *p = name(w), *d = g_strdup_printf("%s in %s", n, p);
                say("outside of its place", d);
                g_free(n), g_free(p), g_free(d);
            }
            for (GtkWidget *o = gtk_widget_get_next_sibling(c); o; o = gtk_widget_get_next_sibling(o)) {
                graphene_rect_t b;
                if (!gtk_widget_get_mapped(o) || GTK_IS_NATIVE(o) || !gtk_widget_compute_bounds(o, w, &b)) continue;
                if (graphene_rect_intersection(&a, &b, &both) && both.size.width > 2 && both.size.height > 2) {
                    char *n = name(c), *p = name(o), *d = g_strdup_printf("%s and %s", n, p);
                    say("overlap", d);
                    g_free(n), g_free(p), g_free(d);
                }
            }
        }
        look(c, window);
    }
}

static gboolean near_to(int a, int b) { return a != b && ABS(a - b) <= 6; }

static void check(GtkWidget *w, const char *t, gboolean with_edges) {
    title = t && *t ? t : G_OBJECT_TYPE_NAME(w);
    edges = g_array_new(FALSE, FALSE, sizeof(Edge));
    look(w, w);
    for (guint i = 0; with_edges && i < edges->len; i++)
        for (guint j = i + 1; j < edges->len; j++) {
            Edge *a = &g_array_index(edges, Edge, i), *b = &g_array_index(edges, Edge, j);
            char *d = NULL;
            // Choices in a row that are centred, such as the themes and the accents, are no column.
            if ((a->type == GTK_TYPE_TOGGLE_BUTTON || b->type == GTK_TYPE_TOGGLE_BUTTON) && a->parent != b->parent) continue;
            // Columns: controls of one kind start at the same place, all end there.
            // A small button of a line and a button below the lines are only near by chance.
            if (a->type == b->type && a->small == b->small && near_to(a->left, b->left) && a->right != b->right) say("left edges differ", d = g_strdup_printf("%s %d / %s %d", a->name, a->left, b->name, b->left));
            g_clear_pointer(&d, g_free);
            if (a->type != GTK_TYPE_CHECK_BUTTON && b->type != GTK_TYPE_CHECK_BUTTON && near_to(a->right, b->right) && a->left != b->left) say("right edges differ", d = g_strdup_printf("%s %d / %s %d", a->name, a->right, b->name, b->right));
            g_free(d);
        }
    for (guint i = 0; i < edges->len; i++) g_free(g_array_index(edges, Edge, i).name);
    g_array_free(edges, TRUE);
}

/* The menus and lists that are open. */
static void popovers(GtkWidget *w) {
    for (GtkWidget *c = gtk_widget_get_first_child(w); c; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c) && gtk_widget_get_mapped(c)) check(c, "a menu", FALSE);
        popovers(c);
    }
}

/* A test looks at what is there four times a second; it is the walk that decides how long. */
static gboolean tick(gpointer data) {
    (void)data;
    if (!g_type_from_name("GtkWindow") || !gtk_is_initialized()) return TRUE;
    GListModel *all = gtk_window_get_toplevels();
    for (guint i = 0; i < g_list_model_get_n_items(all); i++) {
        GtkWidget *w = g_list_model_get_item(all, i);
        // The first frames of a window are not laid out yet.
        GdkFrameClock *clock = gtk_widget_get_frame_clock(w);
        if (gtk_widget_get_mapped(w) && clock && gdk_frame_clock_get_frame_counter(clock) > 5 && gtk_widget_get_width(w) > 0) {
            AdwDialog *d = ADW_IS_APPLICATION_WINDOW(w) ? adw_application_window_get_visible_dialog(ADW_APPLICATION_WINDOW(w)) : NULL;
            if (d) check(GTK_WIDGET(d), adw_dialog_get_title(d), TRUE);
            else check(w, gtk_window_get_title(GTK_WINDOW(w)), !ADW_IS_APPLICATION_WINDOW(w));
            if (!d && ADW_IS_APPLICATION_WINDOW(w)) top(w);
            popovers(w);
        }
        g_object_unref(w);
    }
    return TRUE;
}

/* ---- everything is pressed --------------------------------------------------------------------------------
   With $PRESS_ACTIONS, a file with the names of all actions, one in each line (scripts/press-everything.sh): does each of
   them, and presses everything in the main window and in each window that opens. What there is comes from the windows, so
   that nothing new is forgotten. $PRESS_RESET is a program that brings the files back before each action. */

static GPtrArray *targets; // "" is the main window itself
static guint at_target;
static GHashTable *pressed, *kinds;
static int waits, opened, phase;
static gboolean is_open, looked, more;

static void line(const char *what, const char *detail) {
    fprintf(out, "%s\t%s\t%s\n", title && *title ? title : "ShellShip", what, detail);
    fflush(out);
}

/* The dialogs of the system for files are not ours: with this library they are only asked for, and nobody answers. */
#define NO_FILE_DIALOG(name) void name(GtkFileDialog *d, GtkWindow *w, GCancellable *c, GAsyncReadyCallback f, gpointer data) { (void)d, (void)w, (void)c, (void)f, (void)data; if (out) line("press", "asks for a file"); }
NO_FILE_DIALOG(gtk_file_dialog_open)
NO_FILE_DIALOG(gtk_file_dialog_open_multiple)
NO_FILE_DIALOG(gtk_file_dialog_save)
NO_FILE_DIALOG(gtk_file_dialog_select_folder)

static GtkWidget *main_window(void) {
    GListModel *all = gtk_window_get_toplevels();
    for (guint i = 0; i < g_list_model_get_n_items(all); i++) {
        g_autoptr(GtkWidget) w = g_list_model_get_item(all, i);
        if (ADW_IS_APPLICATION_WINDOW(w)) return w;
    }
    return NULL;
}

static GtkWidget *popover_in(GtkWidget *w) {
    for (GtkWidget *c = gtk_widget_get_first_child(w); c; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget *deeper = popover_in(c);
        if (deeper) return deeper;
        if (GTK_IS_POPOVER(c) && gtk_widget_get_mapped(c)) return c;
    }
    return NULL;
}

/* What lies on top: a menu, a window inside the window, or another window. */
static GtkWidget *on_top(GtkWidget *window) {
    GListModel *all = gtk_window_get_toplevels();
    GtkWidget *found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(all); i++) {
        g_autoptr(GtkWidget) w = g_list_model_get_item(all, i);
        if (w != window && gtk_widget_get_mapped(w)) found = w;
    }
    // Each window can have a question inside.
    AdwDialog *inside = !found ? adw_application_window_get_visible_dialog(ADW_APPLICATION_WINDOW(window)) : ADW_IS_WINDOW(found) ? adw_window_get_visible_dialog(ADW_WINDOW(found)) : NULL;
    if (inside) found = GTK_WIDGET(inside);
    GtkWidget *menu = popover_in(found ? found : window);
    return menu ? menu : found;
}

static void close_one(GtkWidget *w) {
    if (GTK_IS_POPOVER(w)) {
        gtk_popover_popdown(GTK_POPOVER(w));
        gtk_widget_set_visible(w, FALSE);
    } else if (ADW_IS_DIALOG(w)) adw_dialog_force_close(ADW_DIALOG(w));
    else gtk_window_destroy(GTK_WINDOW(w));
}

static void close_all(GtkWidget *window) {
    GtkWidget *w;
    for (int n = 0; n < 20 && (w = on_top(window)); n++) close_one(w);
}

static gboolean can_press(GtkWidget *w) {
    if (within(gtk_widget_get_parent(w), "GtkSpinButton") || within(w, "GtkScrollbar") || within(w, "GtkWindowControls")) return FALSE;
    return GTK_IS_BUTTON(w) || GTK_IS_SWITCH(w) || GTK_IS_DROP_DOWN(w) || GTK_IS_CHECK_BUTTON(w) || GTK_IS_SPIN_BUTTON(w) || is(w, "GtkModelButton") || GTK_IS_TEXT(w) || (GTK_IS_LIST_BOX_ROW(w) && gtk_list_box_row_get_activatable(GTK_LIST_BOX_ROW(w)));
}

static const char *title_of(GtkWidget *w) {
    const char *t = NULL;
    for (; w && !t; w = gtk_widget_get_parent(w)) {
        if (ADW_IS_DIALOG(w)) t = adw_dialog_get_title(ADW_DIALOG(w));
        else if (GTK_IS_WINDOW(w)) t = gtk_window_get_title(GTK_WINDOW(w));
    }
    return t ? t : "";
}

/* The first one that was not pressed yet. Of many alike in one place, as the icons to choose from, 25 are enough. */
static GtkWidget *next_in(GtkWidget *w, const char *scope, char **key) {
    for (GtkWidget *c = gtk_widget_get_first_child(w); c; c = gtk_widget_get_next_sibling(c)) {
        if (!gtk_widget_get_mapped(c) || gtk_widget_get_opacity(c) == 0 || GTK_IS_POPOVER(c)) continue;
        if (can_press(c) && gtk_widget_is_sensitive(c)) {
            char *n = name(c), *k = g_strdup_printf("%s: %s", scope, n);
            char *kind = g_strdup_printf("%s: %s in %s", scope, G_OBJECT_TYPE_NAME(c), G_OBJECT_TYPE_NAME(gtk_widget_get_parent(c)));
            int so_many = GPOINTER_TO_INT(g_hash_table_lookup(kinds, kind));
            g_free(n);
            if (!g_hash_table_contains(pressed, k) && so_many < 25) {
                g_hash_table_insert(kinds, kind, GINT_TO_POINTER(so_many + 1));
                *key = k;
                return c;
            }
            g_free(k), g_free(kind);
        }
        GtkWidget *found = next_in(c, scope, key);
        if (found) return found;
    }
    return NULL;
}

/* A button that nothing listens to does nothing. */
static gboolean does_something(GtkWidget *w) {
    if (!GTK_IS_BUTTON(w) || GTK_IS_TOGGLE_BUTTON(w) || is(w, "GtkModelButton")) return TRUE;
    if (gtk_actionable_get_action_name(GTK_ACTIONABLE(w))) return TRUE;
    for (GtkWidget *p = gtk_widget_get_parent(w); p; p = gtk_widget_get_parent(p))
        if (GTK_IS_MENU_BUTTON(p) || GTK_IS_DROP_DOWN(p)) return TRUE;
    return g_signal_has_handler_pending(w, g_signal_lookup("clicked", GTK_TYPE_BUTTON), 0, TRUE);
}

static void press(GtkWidget *w) {
    if (!does_something(w)) line("a button that does nothing", name(w));
    if (GTK_IS_TEXT(w)) {
        if (gtk_editable_get_editable(GTK_EDITABLE(w))) gtk_editable_set_text(GTK_EDITABLE(w), "a");
        g_signal_emit_by_name(w, "activate");
    } else if (GTK_IS_SWITCH(w)) gtk_switch_set_active(GTK_SWITCH(w), !gtk_switch_get_active(GTK_SWITCH(w)));
    else if (GTK_IS_SPIN_BUTTON(w)) gtk_spin_button_spin(GTK_SPIN_BUTTON(w), GTK_SPIN_STEP_FORWARD, 1);
    else if (GTK_IS_DROP_DOWN(w)) {
        GListModel *m = gtk_drop_down_get_model(GTK_DROP_DOWN(w));
        guint n = m ? g_list_model_get_n_items(m) : 0;
        if (n > 1) gtk_drop_down_set_selected(GTK_DROP_DOWN(w), (gtk_drop_down_get_selected(GTK_DROP_DOWN(w)) + 1) % n);
    } else if (GTK_IS_BUTTON(w) || is(w, "GtkModelButton")) g_signal_emit_by_name(w, "clicked");
    else gtk_widget_activate(w);
}

static gboolean next_target(GtkWidget *window) {
    close_all(window);
    is_open = looked = more = FALSE;
    opened = 0;
    if (++at_target < targets->len) return TRUE;
    title = "all";
    line("pressed", g_strdup_printf("%u elements and %u actions", g_hash_table_size(pressed), targets->len - 1));
    _exit(0);
}

/* ---- the reference ----------------------------------------------------------------------------------------
   With $REFERENCE, a file: each action opens its window, nothing is pressed, and all that is in the window is written down
   with its place. scripts/reference.sh compares it with the one in the repo, so that nothing changes without being seen. */

static FILE *reference;

/* Times, and the places of the test. */
static void plain_text(const char *t) {
    const char *home = getenv("HOME");
    for (; *t; t++) {
        if (home && g_str_has_prefix(t, home)) { fputs("~", reference); t += strlen(home) - 1; }
        else if (*t == '\n') fputs("\\n", reference);
        else if (g_ascii_isdigit(*t)) { fputc('0', reference); while (g_ascii_isdigit(t[1])) t++; }
        else fputc(*t, reference);
    }
}

static void write_down(GtkWidget *w, GtkWidget *in) {
    if (!gtk_widget_get_mapped(w) || gtk_widget_get_opacity(w) == 0 || GTK_IS_NATIVE(w) && w != in) return;
    graphene_rect_t r;
    const char *text = NULL;
    char value[64] = "";
    gboolean leaf = FALSE;
    if (GTK_IS_LABEL(w)) text = gtk_label_get_text(GTK_LABEL(w));
    else if (GTK_IS_IMAGE(w)) text = gtk_image_get_icon_name(GTK_IMAGE(w));
    else if (control(w) && !GTK_IS_TEXT(w)) {
        text = gtk_widget_get_tooltip_text(w);
        if (GTK_IS_EDITABLE(w)) text = gtk_editable_get_text(GTK_EDITABLE(w)), leaf = TRUE;
        if (GTK_IS_SWITCH(w)) g_snprintf(value, sizeof value, gtk_switch_get_active(GTK_SWITCH(w)) ? " on" : " off"), leaf = TRUE;
        if (GTK_IS_CHECK_BUTTON(w)) g_snprintf(value, sizeof value, gtk_check_button_get_active(GTK_CHECK_BUTTON(w)) ? " on" : " off");
        if (GTK_IS_TOGGLE_BUTTON(w)) g_snprintf(value, sizeof value, gtk_toggle_button_get_active(GTK_TOGGLE_BUTTON(w)) ? " on" : " off");
    }
    if ((text || (control(w) && !GTK_IS_TEXT(w))) && gtk_widget_compute_bounds(w, in, &r) && r.size.width > 0) {
        fprintf(reference, "%4.0f %4.0f %4.0f %4.0f %s%s%s ", r.origin.x, r.origin.y, r.size.width, r.size.height, G_OBJECT_TYPE_NAME(w), value, gtk_widget_is_sensitive(w) ? "" : " disabled");
        plain_text(text ? text : "");
        fputc('\n', reference);
    }
    for (GtkWidget *c = leaf ? NULL : gtk_widget_get_first_child(w); c; c = gtk_widget_get_next_sibling(c)) write_down(c, in);
}

static void refer(const char *action, GtkWidget *w) {
    fprintf(reference, "\n== %s: ", *action ? action : "main window");
    plain_text(title_of(w));
    fprintf(reference, " %d x %d\n", gtk_widget_get_width(w), gtk_widget_get_height(w));
    write_down(w, w);
    fflush(reference);
    static int pictures;
    if (getenv("PICTURES")) {
        g_autofree char *c = g_strdup_printf("/usr/bin/magick import -window root '%s/%03d-%s.png'", getenv("PICTURES"), ++pictures, *action ? action : "main-window");
        (void)!system(c);
    }
}

/* The next page of a window that has several. */
static gboolean next_page(GtkWidget *w) {
    static GtkWidget *of;
    static guint at;
    GtkWidget *stack = NULL, *list = NULL;
    GQueue all = G_QUEUE_INIT;
    g_queue_push_tail(&all, w);
    for (GtkWidget *c; (c = g_queue_pop_head(&all));) {
        if (ADW_IS_VIEW_STACK(c) && gtk_widget_get_mapped(c)) { stack = c; break; }
        if (GTK_IS_LIST_BOX(c) && gtk_widget_has_css_class(c, "navigation-sidebar") && !strcmp(title_of(w), "Settings")) { list = c; break; }
        for (GtkWidget *i = gtk_widget_get_first_child(c); i; i = gtk_widget_get_next_sibling(i)) g_queue_push_tail(&all, i);
    }
    g_queue_clear(&all);
    if (list) {
        GtkListBoxRow *now = gtk_list_box_get_selected_row(GTK_LIST_BOX(list)), *next = gtk_list_box_get_row_at_index(GTK_LIST_BOX(list), now ? gtk_list_box_row_get_index(now) + 1 : 0);
        if (next) gtk_list_box_select_row(GTK_LIST_BOX(list), next);
        return next != NULL;
    }
    if (!stack) return FALSE;
    if (of != stack) of = stack, at = 0;
    g_autoptr(GtkSelectionModel) pages = adw_view_stack_get_pages(ADW_VIEW_STACK(stack));
    if (++at >= g_list_model_get_n_items(G_LIST_MODEL(pages))) return of = NULL, FALSE;
    gtk_selection_model_select_item(pages, at, TRUE);
    return TRUE;
}

static gboolean step(gpointer data) {
    (void)data;
    GtkWidget *window = gtk_is_initialized() && g_type_from_name("AdwApplicationWindow") ? main_window() : NULL;
    // The first second is for the folders and the first pictures.
    static int begun;
    if (!window || !gtk_widget_get_mapped(window) || ++begun < 25) return TRUE;
    const char *action = g_ptr_array_index(targets, at_target);
    if (!is_open) {
        // Back to the files as they were, wherever the last one has gone, and all of them selected.
        const char *reset = getenv("PRESS_RESET");
        if (phase == 0) {
            if (opened++ == 0 && reset) (void)!system(reset);
            gtk_widget_activate_action(window, "win.go-home", NULL);
            gtk_widget_activate_action(window, "win.reload", NULL);
        }
        if (++phase < 8) return TRUE;
        if (phase == 8) {
            gtk_widget_activate_action(window, "win.select-all", NULL);
            return TRUE;
        }
        phase = 0;
        is_open = TRUE, looked = more = FALSE, waits = 0;
        title = "action";
        if (!*action) return TRUE;
        line("press", action);
        char *plain = NULL;
        GVariant *value = NULL;
        g_action_parse_detailed_name(action, &plain, &value, NULL);
        if (!plain || !g_action_group_has_action(G_ACTION_GROUP(window), plain)) {
            line("an action that is not there", action);
            return next_target(window);
        }
        if (g_action_group_get_action_enabled(G_ACTION_GROUP(window), plain)) g_action_group_activate_action(G_ACTION_GROUP(window), plain, value);
        else line("disabled", action);
        return TRUE;
    }
    GtkWidget *top = on_top(window);
    if (!top && *action) {
        // It takes a moment, and some have no window. One that was closed by a button is opened again for the others.
        if (++waits < 5) return TRUE;
        if (!more || opened > 60) return next_target(window);
        is_open = FALSE;
        return TRUE;
    }
    GtkWidget *scope = top ? top : window;
    if (!looked) {
        // Drawn, and at its place.
        if (++waits < 5) return TRUE;
        tick(NULL);
        looked = TRUE;
        if (reference) {
            refer(action, scope);
            if (top && next_page(top)) looked = FALSE, waits = 0;
            else return next_target(window);
            return TRUE;
        }
    }
    char *key = NULL, *where = g_strdup_printf("%s%s", title_of(scope), GTK_IS_POPOVER(scope) ? " (menu)" : "");
    GtkWidget *w = next_in(scope, where, &key);
    if (w) {
        title = where;
        line("press", key);
        g_hash_table_add(pressed, key);
        more = TRUE, waits = 0;
        press(w);
        looked = on_top(window) == top;
        return TRUE;
    }
    if (top) {
        // All of it is done; what is below it goes on.
        close_one(top);
        looked = FALSE, waits = 0, more = FALSE;
        return TRUE;
    }
    return next_target(window);
}

__attribute__((constructor)) static void start(void) {
    const char *file = getenv("LAYOUT_CHECK");
    char exe[256] = "";
    if (!file || readlink("/proc/self/exe", exe, sizeof exe - 1) < 0 || !g_str_has_suffix(exe, "/shellship")) return;
    out = fopen(file, "a");
    if (!out) return;
    said = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    char *actions = NULL;
    if (!getenv("PRESS_ACTIONS") || !g_file_get_contents(getenv("PRESS_ACTIONS"), &actions, NULL, NULL)) {
        g_timeout_add(250, tick, NULL);
        return;
    }
    if (getenv("REFERENCE")) reference = fopen(getenv("REFERENCE"), "w");
    targets = g_ptr_array_new();
    g_ptr_array_add(targets, "");
    for (char **l = g_strsplit(g_strstrip(actions), "\n", -1); *l; l++) g_ptr_array_add(targets, *l);
    pressed = g_hash_table_new(g_str_hash, g_str_equal);
    kinds = g_hash_table_new(g_str_hash, g_str_equal);
    g_timeout_add(40, step, NULL);
}
