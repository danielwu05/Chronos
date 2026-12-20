#include "my_application.h"

#include <flutter_linux/flutter_linux.h>
#ifdef GDK_WINDOWING_WAYLAND
#include <gdk/gdkwayland.h>
#endif
#ifdef GDK_WINDOWING_X11
#include <gdk/gdkx.h>
#endif

#include "flutter/generated_plugin_registrant.h"

struct _MyApplication {
  GtkApplication parent_instance;
  char** dart_entrypoint_arguments;
  // Single instance: later activations (menu/autostart) re-present this window.
  GtkWindow* main_window;
  // Activation token / startup-id forwarded from a remote launch (Wayland/X11).
  gchar* pending_startup_id;
};

G_DEFINE_TYPE(MyApplication, my_application, GTK_TYPE_APPLICATION)

static gchar* take_pending_startup_id(MyApplication* self) {
  gchar* startup_id = self->pending_startup_id;
  self->pending_startup_id = nullptr;
  return startup_id;
}

static void apply_startup_id(GtkWindow* window, const gchar* startup_id) {
  if (window == nullptr || startup_id == nullptr || startup_id[0] == '\0') {
    return;
  }
  GdkDisplay* display = gtk_widget_get_display(GTK_WIDGET(window));
#ifdef GDK_WINDOWING_WAYLAND
  if (display != nullptr && GDK_IS_WAYLAND_DISPLAY(display)) {
    gdk_wayland_display_set_startup_notification_id(display, startup_id);
  }
#endif
#ifdef GDK_WINDOWING_X11
  if (display != nullptr && GDK_IS_X11_DISPLAY(display)) {
    gdk_x11_display_set_startup_notification_id(display, startup_id);
  }
#endif
  gtk_window_set_startup_id(window, startup_id);
}

// Called when first Flutter frame received.
static void first_frame_cb(MyApplication* self, FlView* view) {
  gtk_widget_show(gtk_widget_get_toplevel(GTK_WIDGET(view)));
}

// Implements GApplication::activate.
static void my_application_activate(GApplication* application) {
  MyApplication* self = MY_APPLICATION(application);
  if (self->main_window != nullptr) {
    // Chronos keeps running in the background when its window is closed; opening it
    // again from the app menu or tray just brings the existing window back.
    gchar* startup_id = take_pending_startup_id(self);
    apply_startup_id(self->main_window, startup_id);
    g_free(startup_id);

    gtk_widget_show(GTK_WIDGET(self->main_window));
    gtk_window_deiconify(self->main_window);
    guint32 timestamp = GDK_CURRENT_TIME;
#ifdef GDK_WINDOWING_X11
    GdkWindow* gdk_window = gtk_widget_get_window(GTK_WIDGET(self->main_window));
    if (gdk_window != nullptr && GDK_IS_X11_WINDOW(gdk_window)) {
      timestamp = gdk_x11_get_server_time(gdk_window);
    }
#endif
    gtk_window_present_with_time(self->main_window, timestamp);
    return;
  }
  GtkWindow* window =
      GTK_WINDOW(gtk_application_window_new(GTK_APPLICATION(application)));
  self->main_window = window;

  // Use a header bar only when running in GNOME desktop.
  // In tiling window managers (Hyprland, Sway, Omarchy) and non-GNOME environments,
  // do not use GtkHeaderBar to prevent Wayland CSD coordinate offsets and duplicate titlebars.
  gboolean use_header_bar = FALSE;
  const gchar* xdg_desktop = g_getenv("XDG_CURRENT_DESKTOP");
  if (xdg_desktop != nullptr && g_strstr_len(xdg_desktop, -1, "GNOME") != nullptr) {
    use_header_bar = TRUE;
  }
#ifdef GDK_WINDOWING_X11
  GdkScreen* screen = gtk_window_get_screen(window);
  if (GDK_IS_X11_SCREEN(screen)) {
    const gchar* wm_name = gdk_x11_screen_get_window_manager_name(screen);
    if (g_strcmp0(wm_name, "GNOME Shell") != 0) {
      use_header_bar = FALSE;
    }
  }
#endif
  if (use_header_bar) {
    GtkHeaderBar* header_bar = GTK_HEADER_BAR(gtk_header_bar_new());
    gtk_widget_show(GTK_WIDGET(header_bar));
    gtk_header_bar_set_title(header_bar, "chronos_app");
    gtk_header_bar_set_show_close_button(header_bar, TRUE);
    gtk_window_set_titlebar(window, GTK_WIDGET(header_bar));
  } else {
    gtk_window_set_title(window, "chronos_app");
  }

  gtk_window_set_default_size(window, 1100, 760);

  g_autoptr(FlDartProject) project = fl_dart_project_new();
  fl_dart_project_set_dart_entrypoint_arguments(
      project, self->dart_entrypoint_arguments);

  FlView* view = fl_view_new(project);
  GdkRGBA background_color;
  // Set background color to match Chronos dark theme (#121417)
  gdk_rgba_parse(&background_color, "#121417");
  fl_view_set_background_color(view, &background_color);
  gtk_widget_show(GTK_WIDGET(view));
  gtk_container_add(GTK_CONTAINER(window), GTK_WIDGET(view));

  // Show the window when Flutter renders.
  // Requires the view to be realized so we can start rendering.
  g_signal_connect_swapped(view, "first-frame", G_CALLBACK(first_frame_cb),
                           self);
  gtk_widget_realize(GTK_WIDGET(view));

  fl_register_plugins(FL_PLUGIN_REGISTRY(view));

  gchar* startup_id = take_pending_startup_id(self);
  apply_startup_id(window, startup_id);
  g_free(startup_id);

  // Immediately map and show window on Wayland to guarantee active frame clocks and redraws
  gtk_widget_show_all(GTK_WIDGET(window));
  gtk_widget_grab_focus(GTK_WIDGET(view));
}

// Implements GApplication::add_platform_data.
// Remote instances call this before GtkApplication::startup (no GdkDisplay yet)
// and GTK 3 ignores XDG_ACTIVATION_TOKEN, so forward both explicitly.
static void my_application_add_platform_data(GApplication* application,
                                             GVariantBuilder* builder) {
  const gchar* activation_token = g_getenv("XDG_ACTIVATION_TOKEN");
  const gchar* desktop_startup_id = g_getenv("DESKTOP_STARTUP_ID");
  const gchar* token =
      (activation_token != nullptr && activation_token[0] != '\0')
          ? activation_token
          : desktop_startup_id;
  if (token != nullptr && token[0] != '\0') {
    g_variant_builder_add(builder, "{sv}", "activation-token",
                          g_variant_new_string(token));
    g_variant_builder_add(builder, "{sv}", "desktop-startup-id",
                          g_variant_new_string(token));
  }
  G_APPLICATION_CLASS(my_application_parent_class)
      ->add_platform_data(application, builder);
}

// Implements GApplication::before_emit.
static void my_application_before_emit(GApplication* application,
                                       GVariant* platform_data) {
  MyApplication* self = MY_APPLICATION(application);
  g_clear_pointer(&self->pending_startup_id, g_free);

  if (platform_data != nullptr &&
      g_variant_is_of_type(platform_data, G_VARIANT_TYPE_VARDICT)) {
    const gchar* token = nullptr;
    if (!g_variant_lookup(platform_data, "activation-token", "&s", &token) ||
        token == nullptr || token[0] == '\0') {
      if (!g_variant_lookup(platform_data, "desktop-startup-id", "&s",
                            &token)) {
        token = nullptr;
      }
    }
    if (token != nullptr && token[0] != '\0') {
      self->pending_startup_id = g_strdup(token);
    }
  }

  G_APPLICATION_CLASS(my_application_parent_class)
      ->before_emit(application, platform_data);
}

// Implements GApplication::local_command_line.
static gboolean my_application_local_command_line(GApplication* application,
                                                  gchar*** arguments,
                                                  int* exit_status) {
  MyApplication* self = MY_APPLICATION(application);
  // Strip out the first argument as it is the binary name.
  self->dart_entrypoint_arguments = g_strdupv(*arguments + 1);

  g_autoptr(GError) error = nullptr;
  if (!g_application_register(application, nullptr, &error)) {
    g_warning("Failed to register: %s", error->message);
    *exit_status = 1;
    return TRUE;
  }

  g_application_activate(application);
  *exit_status = 0;

  return TRUE;
}

// Implements GApplication::startup.
static void my_application_startup(GApplication* application) {
  // MyApplication* self = MY_APPLICATION(object);

  // Perform any actions required at application startup.

  G_APPLICATION_CLASS(my_application_parent_class)->startup(application);
}

// Implements GApplication::shutdown.
static void my_application_shutdown(GApplication* application) {
  // MyApplication* self = MY_APPLICATION(object);

  // Perform any actions required at application shutdown.

  G_APPLICATION_CLASS(my_application_parent_class)->shutdown(application);
}

// Implements GObject::dispose.
static void my_application_dispose(GObject* object) {
  MyApplication* self = MY_APPLICATION(object);
  g_clear_pointer(&self->dart_entrypoint_arguments, g_strfreev);
  g_clear_pointer(&self->pending_startup_id, g_free);
  G_OBJECT_CLASS(my_application_parent_class)->dispose(object);
}

static void my_application_class_init(MyApplicationClass* klass) {
  G_APPLICATION_CLASS(klass)->activate = my_application_activate;
  G_APPLICATION_CLASS(klass)->local_command_line =
      my_application_local_command_line;
  G_APPLICATION_CLASS(klass)->add_platform_data =
      my_application_add_platform_data;
  G_APPLICATION_CLASS(klass)->before_emit = my_application_before_emit;
  G_APPLICATION_CLASS(klass)->startup = my_application_startup;
  G_APPLICATION_CLASS(klass)->shutdown = my_application_shutdown;
  G_OBJECT_CLASS(klass)->dispose = my_application_dispose;
}

static void my_application_init(MyApplication* self) {}

MyApplication* my_application_new() {
  // Set the program name to the application ID, which helps various systems
  // like GTK and desktop environments map this running application to its
  // corresponding .desktop file. This ensures better integration by allowing
  // the application to be recognized beyond its binary name.
  g_set_prgname(APPLICATION_ID);

  // G_APPLICATION_DEFAULT_FLAGS only exists since GLib 2.74 (the CI builds on Ubuntu
  // 22.04 with 2.72); G_APPLICATION_FLAGS_NONE is deprecated (-Werror) on newer GLib.
#if GLIB_CHECK_VERSION(2, 74, 0)
  const GApplicationFlags app_flags = G_APPLICATION_DEFAULT_FLAGS;
#else
  const GApplicationFlags app_flags = G_APPLICATION_FLAGS_NONE;
#endif
  return MY_APPLICATION(g_object_new(my_application_get_type(),
                                     "application-id", APPLICATION_ID, "flags",
                                     app_flags, nullptr));
}
