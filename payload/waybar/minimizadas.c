#include <gtk/gtk.h>
#include <gio/gdesktopappinfo.h>
#include <json-glib/json-glib.h>

/* Build with: cc -shared -fPIC -o minimizadas.so minimizadas.c $(pkg-config --cflags --libs gtk+-3.0 gio-unix-2.0 json-glib-1.0) */
const size_t wbcffi_version = 2;

typedef struct {
    void *obj;
    const char *version;
    GtkContainer *(*get_root_widget)(void *);
    void (*queue_update)(void *);
} ModuleInfo;

typedef struct {
    GtkWidget *buttons;
    char *signature;
    guint refresh_source;
} MinimizedWindows;

static void restore(GtkButton *button, gpointer data)
{
    char *id = g_object_get_data(G_OBJECT(button), "umbriel-window-id");
    char *argv[] = {"/usr/bin/umbriel", "msg", "window-focus", id, NULL};
    g_autoptr(GError) error = NULL;
    if (!g_spawn_async(NULL, argv, NULL, G_SPAWN_STDOUT_TO_DEV_NULL,
                       NULL, NULL, NULL, &error))
        g_warning("Waybar minimizadas: %s", error->message);
}

static const char *window_label(JsonObject *window)
{
    const char *app = json_object_get_string_member_with_default(window, "app_id", "");
    const char *title = json_object_get_string_member_with_default(window, "title", "");
    if (g_str_equal(app, "LeagueClientUx"))
        return "League of Legends";
    return *title ? title : (*app ? app : "Janela");
}

static GtkWidget *window_image(JsonObject *window)
{
    const char *app = json_object_get_string_member_with_default(window, "app_id", "");
    const char *bundle_icon = NULL;
    if (g_str_equal(app, "LeagueClientUx") || g_str_equal(app, "LeagueofLegends"))
        bundle_icon = "league.png";
    else if (g_str_equal(app, "Riot Client") || g_str_equal(app, "RiotClientServices"))
        bundle_icon = "riot.png";

    g_autoptr(GIcon) icon = NULL;
    if (bundle_icon) {
        g_autofree char *path = g_build_filename(g_get_user_config_dir(), "waybar",
                                                 bundle_icon, NULL);
        if (g_file_test(path, G_FILE_TEST_IS_REGULAR)) {
            g_autoptr(GFile) file = g_file_new_for_path(path);
            icon = g_file_icon_new(file);
        }
    } else if (*app) {
        g_autofree char *desktop_id = g_str_has_suffix(app, ".desktop")
            ? g_strdup(app) : g_strconcat(app, ".desktop", NULL);
        g_autoptr(GDesktopAppInfo) info = g_desktop_app_info_new(desktop_id);
        GIcon *app_icon = info ? g_app_info_get_icon(G_APP_INFO(info)) : NULL;
        if (app_icon)
            icon = g_object_ref(app_icon);
        else if (gtk_icon_theme_has_icon(gtk_icon_theme_get_default(), app))
            icon = g_themed_icon_new(app);
    }
    if (!icon)
        icon = g_themed_icon_new("window-restore-symbolic");

    GtkWidget *image = gtk_image_new_from_gicon(icon, GTK_ICON_SIZE_MENU);
    gtk_image_set_pixel_size(GTK_IMAGE(image), 16);
    return image;
}

static gboolean refresh(gpointer data)
{
    MinimizedWindows *module = data;
    char *argv[] = {"/usr/bin/timeout", "0.2s", "/usr/bin/umbriel", "windows", "--json", NULL};
    g_autofree char *response = NULL;
    int status = 0;
    if (!g_spawn_sync(NULL, argv, NULL, G_SPAWN_STDERR_TO_DEV_NULL, NULL, NULL,
                      &response, NULL, &status, NULL) || status != 0)
        return G_SOURCE_CONTINUE;

    g_autoptr(JsonParser) parser = json_parser_new();
    if (!json_parser_load_from_data(parser, response, -1, NULL) ||
        !JSON_NODE_HOLDS_ARRAY(json_parser_get_root(parser)))
        return G_SOURCE_CONTINUE;

    g_autoptr(GPtrArray) windows = g_ptr_array_new();
    g_autoptr(GString) signature = g_string_new(NULL);
    JsonArray *list = json_node_get_array(json_parser_get_root(parser));
    for (guint i = 0; i < json_array_get_length(list); ++i) {
        JsonObject *window = json_array_get_object_element(list, i);
        if (!window || !json_object_get_boolean_member_with_default(window, "minimized", FALSE))
            continue;
        const char *id = json_object_get_string_member_with_default(window, "id", "");
        if (!*id)
            continue;
        const char *label = window_label(window);
        g_string_append_printf(signature, "%s:%zu:%s;", id, strlen(label), label);
        g_ptr_array_add(windows, window);
    }

    if (g_strcmp0(module->signature, signature->str) == 0)
        return G_SOURCE_CONTINUE;

    g_free(module->signature);
    module->signature = g_strdup(signature->str);
    GList *children = gtk_container_get_children(GTK_CONTAINER(module->buttons));
    for (GList *child = children; child; child = child->next)
        gtk_widget_destroy(child->data);
    g_list_free(children);

    for (guint i = 0; i < windows->len; ++i) {
        JsonObject *window = g_ptr_array_index(windows, i);
        GtkWidget *button = gtk_button_new();
        gtk_button_set_relief(GTK_BUTTON(button), GTK_RELIEF_NONE);
        GtkWidget *image = window_image(window);
        gtk_container_add(GTK_CONTAINER(button), image);
        gtk_widget_show(image);
        atk_object_set_name(gtk_widget_get_accessible(button), window_label(window));
        gtk_widget_set_can_focus(button, FALSE);
        g_object_set_data_full(G_OBJECT(button), "umbriel-window-id",
            g_strdup(json_object_get_string_member(window, "id")), g_free);
        g_signal_connect(button, "clicked", G_CALLBACK(restore), NULL);
        gtk_container_add(GTK_CONTAINER(module->buttons), button);
        gtk_widget_show(button);
    }
    gtk_widget_set_visible(module->buttons, windows->len > 0);
    return G_SOURCE_CONTINUE;
}

void *wbcffi_init(const ModuleInfo *info, const void *entries, size_t count)
{
    MinimizedWindows *module = g_new0(MinimizedWindows, 1);
    module->buttons = g_object_ref_sink(gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0));
    gtk_widget_set_name(module->buttons, "minimizadas");
    gtk_widget_set_no_show_all(module->buttons, TRUE);
    gtk_container_add(info->get_root_widget(info->obj), module->buttons);
    module->refresh_source = g_timeout_add_seconds(2, refresh, module);
    refresh(module);
    return module;
}

void wbcffi_deinit(void *data)
{
    MinimizedWindows *module = data;
    g_source_remove(module->refresh_source);
    gtk_widget_destroy(module->buttons);
    g_object_unref(module->buttons);
    g_free(module->signature);
    g_free(module);
}
