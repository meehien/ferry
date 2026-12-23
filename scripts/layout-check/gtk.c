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

typedef struct { int left, right; char *name; GType type; GtkWidget *parent; } Edge;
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

static void look(GtkWidget *w, GtkWidget *window) {
    // Nothing to see, or its place is not calculated yet.
    if (!gtk_widget_get_mapped(w) || gtk_widget_get_opacity(w) == 0 || gtk_widget_get_width(w) <= 0 || gtk_widget_get_height(w) <= 0) return;
    gboolean in_list = within(w, "GtkListItemBase") || within(w, "GtkListItemWidget") || within(w, "GtkColumnViewCellWidget") || within(w, "GtkListBase");
    if (GTK_IS_LABEL(w) && !in_list && pango_layout_is_ellipsized(gtk_label_get_layout(GTK_LABEL(w))) && !within(w, "AdwTab")) {
        char *n = name(w);
        say("text is cut", n);
        g_free(n);
    }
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
        Edge e = {(int)r.origin.x, (int)(r.origin.x + r.size.width), n, G_OBJECT_TYPE(w), gtk_widget_get_parent(w)};
        if (ABS(own.size.width - r.size.width) < 0.5) g_array_append_val(edges, e);
        else g_free(n);
    }
    gboolean free_parts = loose(w);
    for (GtkWidget *c = gtk_widget_get_first_child(w); c; c = gtk_widget_get_next_sibling(c)) {
        if (!gtk_widget_get_mapped(c) || GTK_IS_NATIVE(c)) continue;
        graphene_rect_t a, both;
        if (!free_parts && !in_list && gtk_widget_compute_bounds(c, w, &a) && a.size.width > 0 && a.size.height > 0) {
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
            if (a->type == b->type && near_to(a->left, b->left) && a->right != b->right) say("left edges differ", d = g_strdup_printf("%s %d / %s %d", a->name, a->left, b->name, b->left));
            g_clear_pointer(&d, g_free);
            if (a->type != GTK_TYPE_CHECK_BUTTON && b->type != GTK_TYPE_CHECK_BUTTON && near_to(a->right, b->right) && a->left != b->left) say("right edges differ", d = g_strdup_printf("%s %d / %s %d", a->name, a->right, b->name, b->right));
            g_free(d);
        }
    for (guint i = 0; i < edges->len; i++) g_free(g_array_index(edges, Edge, i).name);
    g_array_free(edges, TRUE);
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
        }
        g_object_unref(w);
    }
    return TRUE;
}

__attribute__((constructor)) static void start(void) {
    const char *file = getenv("LAYOUT_CHECK");
    char exe[256] = "";
    if (!file || readlink("/proc/self/exe", exe, sizeof exe - 1) < 0 || !g_str_has_suffix(exe, "/shellship")) return;
    out = fopen(file, "a");
    if (!out) return;
    said = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    g_timeout_add(250, tick, NULL);
}
