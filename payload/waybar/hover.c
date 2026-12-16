#include <gtk/gtk.h>
#include <gtk-layer-shell.h>

/* Waybar CFFI ABI. Each output owns an independent instance. */
const size_t wbcffi_version = 2;
typedef struct {
    void *obj;
    const char *version;
    GtkContainer *(*get_root_widget)(void *);
    void (*queue_update)(void *);
} ModuleInfo;

typedef struct {
    GtkWidget *root;
    GtkWidget *bar;
    guint pending;
    guint pending_hide;
    guint panel_watch;
    GDBusActionGroup *panel_actions;
} Hover;

/* Leave a one-pixel trigger above the visible portion of the bar. */
static void set_hidden(Hover *hover, gboolean hidden)
{
    GtkWidget *bar = hover->bar;
    if (!gtk_widget_get_window(bar)) return;
    GtkStyleContext *style = gtk_widget_get_style_context(bar);
    int width = gtk_widget_get_allocated_width(bar);
    int left = 0;
    if (gtk_style_context_has_class(style, "nagara-panel-open")) {
        for (GtkWidget *widget = hover->root; widget && widget != bar;
             widget = gtk_widget_get_parent(widget)) {
            if (!gtk_style_context_has_class(gtk_widget_get_style_context(widget), "modules-left"))
                continue;
            int x, y;
            if (gtk_widget_translate_coordinates(widget, bar, 0, 0, &x, &y))
                left = CLAMP(x + gtk_widget_get_allocated_width(widget), 0, width);
            break;
        }
    }
    cairo_rectangle_int_t area = {left, 0, width - left,
                                  hidden ? 1 : gtk_widget_get_allocated_height(bar)};
    cairo_region_t *input = hidden || left ? cairo_region_create_rectangle(&area) : NULL;
    gtk_widget_input_shape_combine_region(bar, input);
    if (input) cairo_region_destroy(input);
    if (hidden)
        gtk_style_context_add_class(style, "nagara-hidden");
    else
        gtk_style_context_remove_class(style, "nagara-hidden");
}

static void resized(GtkWidget *bar, GtkAllocation *size, gpointer data)
{
    GtkStyleContext *style = gtk_widget_get_style_context(bar);
    gboolean hidden = gtk_style_context_has_class(style, "nagara-hidden");
    if (hidden || gtk_style_context_has_class(style, "nagara-panel-open"))
        set_hidden(data, hidden);
}

static gboolean hide_after_menu(gpointer data)
{
    Hover *hover = data;
    if (hover->bar && GTK_IS_MENU_SHELL(gtk_grab_get_current()))
        return G_SOURCE_CONTINUE;
    hover->pending_hide = 0;
    if (hover->bar)
        set_hidden(hover, TRUE);
    return G_SOURCE_REMOVE;
}

static gboolean crossed(GtkWidget *bar, GdkEventCrossing *event, gpointer data)
{
    Hover *hover = data;
    if (event->detail == GDK_NOTIFY_INFERIOR || event->mode != GDK_CROSSING_NORMAL)
        return FALSE;
    g_clear_handle_id(&hover->pending_hide, g_source_remove);
    if (event->type == GDK_ENTER_NOTIFY)
        set_hidden(hover, FALSE);
    else
        hover->pending_hide = g_timeout_add(80, hide_after_menu, hover);
    return FALSE;
}

/* The dashboard exports its monitor as an application action state. */
static void update_panel_state(Hover *hover)
{
    if (!hover->bar) return;
    GdkMonitor *monitor = gtk_layer_get_monitor(GTK_WINDOW(hover->bar));
    if (!monitor)
        monitor = gdk_display_get_monitor_at_window(gtk_widget_get_display(hover->bar),
                                                    gtk_widget_get_window(hover->bar));
    GVariant *state = hover->panel_actions ?
        g_action_group_get_action_state(G_ACTION_GROUP(hover->panel_actions), "panel-monitor") : NULL;
    gboolean same_monitor = FALSE;
    if (monitor && state && g_variant_is_of_type(state, G_VARIANT_TYPE_STRING)) {
        GdkRectangle geometry;
        gdk_monitor_get_geometry(monitor, &geometry);
        gchar *position = g_strdup_printf("%d,%d", geometry.x, geometry.y);
        same_monitor = g_str_equal(g_variant_get_string(state, NULL), position);
        g_free(position);
    }
    g_clear_pointer(&state, g_variant_unref);
    GtkStyleContext *style = gtk_widget_get_style_context(hover->bar);
    if (same_monitor == gtk_style_context_has_class(style, "nagara-panel-open"))
        return;
    g_clear_handle_id(&hover->pending_hide, g_source_remove);
    if (same_monitor)
        gtk_style_context_add_class(style, "nagara-panel-open");
    else
        gtk_style_context_remove_class(style, "nagara-panel-open");
    set_hidden(hover, gtk_style_context_has_class(style, "nagara-hidden"));
}

static void panel_action_added(GActionGroup *group, const gchar *action, gpointer data)
{
    if (g_str_equal(action, "panel-monitor"))
        update_panel_state(data);
}

static void panel_action_changed(GActionGroup *group, const gchar *action, GVariant *state,
                                 gpointer data)
{
    panel_action_added(group, action, data);
}

static void panel_appeared(GDBusConnection *connection, const gchar *name,
                           const gchar *owner, gpointer data)
{
    Hover *hover = data;
    hover->panel_actions = g_dbus_action_group_get(connection, owner, "/local/nagara/Dashboard");
    g_signal_connect(hover->panel_actions, "action-added", G_CALLBACK(panel_action_added), hover);
    g_signal_connect(hover->panel_actions, "action-state-changed", G_CALLBACK(panel_action_changed), hover);
    update_panel_state(hover);
}

static void panel_vanished(GDBusConnection *connection, const gchar *name, gpointer data)
{
    Hover *hover = data;
    if (hover->panel_actions)
        g_signal_handlers_disconnect_by_data(hover->panel_actions, hover);
    g_clear_object(&hover->panel_actions);
    update_panel_state(hover);
}

static gboolean attach(gpointer data)
{
    Hover *hover = data;
    hover->pending = 0;
    GtkWidget *bar = gtk_widget_get_toplevel(hover->root);
    if (!GTK_IS_WINDOW(bar) || !gtk_widget_get_mapped(bar)) return G_SOURCE_REMOVE;
    if (!hover->bar) {
        hover->bar = bar;
        /* Keep the top bar on the monitor edge when a lateral dock reserves space. */
        if (gtk_layer_is_layer_window(GTK_WINDOW(bar)))
            gtk_layer_set_exclusive_zone(GTK_WINDOW(bar), -1);
        g_object_add_weak_pointer(G_OBJECT(bar), (gpointer *)&hover->bar);
        gtk_widget_add_events(bar, GDK_ENTER_NOTIFY_MASK | GDK_LEAVE_NOTIFY_MASK);
        g_signal_connect(bar, "enter-notify-event", G_CALLBACK(crossed), hover);
        g_signal_connect(bar, "leave-notify-event", G_CALLBACK(crossed), hover);
        g_signal_connect(bar, "size-allocate", G_CALLBACK(resized), hover);
        hover->panel_watch = g_bus_watch_name(G_BUS_TYPE_SESSION, "local.nagara.Dashboard",
                                             G_BUS_NAME_WATCHER_FLAGS_NONE, panel_appeared,
                                             panel_vanished, hover, NULL);
    }
    set_hidden(hover, TRUE);
    return G_SOURCE_REMOVE;
}

static void schedule_attach(GtkWidget *root, Hover *hover)
{
    if (!hover->pending) hover->pending = g_idle_add(attach, hover);
}

void *wbcffi_init(const ModuleInfo *info, const void *entries, size_t count)
{
    Hover *hover = g_new0(Hover, 1);
    hover->root = g_object_ref(GTK_WIDGET(info->get_root_widget(info->obj)));
    g_signal_connect(hover->root, "map", G_CALLBACK(schedule_attach), hover);
    schedule_attach(hover->root, hover);
    return hover;
}

void wbcffi_deinit(void *data)
{
    Hover *hover = data;
    if (hover->pending) g_source_remove(hover->pending);
    g_clear_handle_id(&hover->pending_hide, g_source_remove);
    if (hover->panel_watch) g_bus_unwatch_name(hover->panel_watch);
    panel_vanished(NULL, NULL, hover);
    if (hover->bar) {
        g_signal_handlers_disconnect_by_data(hover->bar, hover);
        set_hidden(hover, FALSE);
        g_object_remove_weak_pointer(G_OBJECT(hover->bar), (gpointer *)&hover->bar);
    }
    g_signal_handlers_disconnect_by_data(hover->root, hover);
    g_object_unref(hover->root);
    g_free(hover);
}
