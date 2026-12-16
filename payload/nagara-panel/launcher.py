#!/usr/bin/python
"""Icon launcher for the Nagara desktop."""

import locale
from pathlib import Path

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
gi.require_version("GtkLayerShell", "0.1")
from gi.repository import Gdk, Gio, GLib, Gtk, GtkLayerShell

from launcher_catalog import catalog
from preferences import LAUNCHER_CONFIG, launcher_configuration
from settings_widgets import box, folded, styled
from theme import load_style
from runtime import register_dismiss


DIRECTORY = Path(__file__).resolve().parent
TILE_SIZE = 58
SPACING = 6


class Launcher(Gtk.ApplicationWindow):
    def __init__(self, application):
        super().__init__(application=application, title="Aplicativos", decorated=False)
        self.set_name("nagara-launcher")
        options = launcher_configuration()
        self.visible_apps = options["visible_apps"]
        self.scroll_speed = options["scroll_speed"] / 100
        row_width = self.visible_apps * (TILE_SIZE + SPACING) - SPACING
        if visual := self.get_screen().get_rgba_visual():
            self.set_visual(visual)
        self.layered = GtkLayerShell.is_supported()
        if self.layered:
            GtkLayerShell.init_for_window(self)
            GtkLayerShell.set_namespace(self, "launcher")
            GtkLayerShell.set_layer(self, GtkLayerShell.Layer.OVERLAY)
            GtkLayerShell.set_anchor(self, GtkLayerShell.Edge.BOTTOM, True)
            GtkLayerShell.set_margin(self, GtkLayerShell.Edge.BOTTOM, 14)
            GtkLayerShell.set_exclusive_zone(self, -1)
            GtkLayerShell.set_keyboard_mode(self, GtkLayerShell.KeyboardMode.EXCLUSIVE)

        provider = Gtk.CssProvider()
        load_style(provider, DIRECTORY / "launcher.css")
        Gtk.StyleContext.add_provider_for_screen(self.get_screen(), provider,
                                                Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)
        providers = [provider]
        if not options["theme_opacity"]:
            opacity = Gtk.CssProvider()
            opacity.load_from_data((
                "#nagara-launcher .launcher-dock, #nagara-launcher entry { "
                f"background-color: alpha(@panel_bg, {options['opacity'] / 100:.2f}); }}"
            ).encode())
            Gtk.StyleContext.add_provider_for_screen(self.get_screen(), opacity,
                                                    Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION + 1)
            providers.append(opacity)

        def release_style(_window):
            for current in providers:
                Gtk.StyleContext.remove_provider_for_screen(self.get_screen(), current)

        self.connect("destroy", release_style)

        entrance = Gtk.Revealer(transition_type=Gtk.RevealerTransitionType.SLIDE_UP,
                                transition_duration=options["animation_duration"])
        entrance.set_size_request(row_width, 2)
        self.add(entrance)
        stack = box(spacing=7)
        entrance.add(stack)
        self.entry = Gtk.SearchEntry(placeholder_text="Buscar aplicativos")
        self.entry.connect("changed", self.filter_apps)
        self.entry.connect("activate", self.launch_selected)
        self.search = Gtk.SearchBar()
        self.search.connect_entry(self.entry)
        self.search.add(self.entry)
        self.entry.set_size_request(row_width, -1)
        stack.pack_start(self.search, False, False, 0)

        dock = styled(box(), "launcher-dock")
        stack.pack_start(dock, False, False, 0)
        self.scroller = Gtk.ScrolledWindow()
        self.scroller.set_policy(Gtk.PolicyType.EXTERNAL, Gtk.PolicyType.NEVER)
        self.scroller.set_size_request(row_width, TILE_SIZE)
        self.scroller.set_overlay_scrolling(False)
        dock.add(self.scroller)
        self.row = box(True, SPACING)
        self.scroller.add(self.row)
        self.scroll = self.scroller.get_hadjustment()
        self.scroll_target = 0.0
        self.scroll_tick = 0
        self.scroller.connect("scroll-event", self.scroll_apps)

        self.empty = styled(Gtk.Label(label="Nenhum aplicativo encontrado"), "launcher-empty")
        self.empty.set_no_show_all(True)
        self.empty.set_size_request(row_width, TILE_SIZE)
        dock.add(self.empty)
        self.apps = []
        self.selected = None
        self.dismiss_surfaces = []
        self.icon_size = options["icon_size"]
        self.catalog_refresh = 0
        self.monitor = Gio.AppInfoMonitor.get()
        self.monitor_handler = self.monitor.connect("changed", self.queue_catalog_refresh)
        self.catalog_watch = Gio.File.new_for_path(str(LAUNCHER_CONFIG.parent)).monitor_directory(
            Gio.FileMonitorFlags.WATCH_MOVES, None)
        self.catalog_watch.connect("changed", self.catalog_changed)
        self.connect("destroy", self.stop_catalog_watches)
        self.refresh_catalog()
        self.connect("key-press-event", self.handle_key)
        self.connect("destroy", self.clear_dismiss_surfaces)
        if self.layered:
            self.show_dismiss_surfaces()
        else:
            self.connect("focus-out-event", self.dismiss_outside)
        self.show_all()
        self.filter_apps()
        entrance.set_reveal_child(True)
        if options["search_on_open"]:
            self.search.set_search_mode(True)
            self.entry.grab_focus()

    def show_dismiss_surfaces(self):
        display = self.get_display()
        # The dock maps after these surfaces and receives its own clicks.
        for index in range(display.get_n_monitors()):
            surface = Gtk.Window(decorated=False)
            surface.set_name("nagara-launcher-dismiss")
            surface.set_visual(surface.get_screen().get_rgba_visual())
            GtkLayerShell.init_for_window(surface)
            GtkLayerShell.set_namespace(surface, "nagara-launcher-dismiss")
            GtkLayerShell.set_monitor(surface, display.get_monitor(index))
            GtkLayerShell.set_layer(surface, GtkLayerShell.Layer.OVERLAY)
            GtkLayerShell.set_keyboard_mode(surface, GtkLayerShell.KeyboardMode.NONE)
            GtkLayerShell.set_exclusive_zone(surface, -1)
            for edge in (GtkLayerShell.Edge.TOP, GtkLayerShell.Edge.BOTTOM,
                         GtkLayerShell.Edge.LEFT, GtkLayerShell.Edge.RIGHT):
                GtkLayerShell.set_anchor(surface, edge, True)
            surface.add_events(Gdk.EventMask.BUTTON_PRESS_MASK)
            surface.connect("button-press-event", self.dismiss_outside)
            self.dismiss_surfaces.append(surface)
            surface.show()

    def dismiss_outside(self, _surface, _event):
        self.destroy()
        return True

    def clear_dismiss_surfaces(self, _window):
        for surface in self.dismiss_surfaces:
            surface.destroy()
        self.dismiss_surfaces.clear()

    def catalog_changed(self, _monitor, file, other, _event):
        if LAUNCHER_CONFIG.name in {item.get_basename() for item in (file, other) if item}:
            self.queue_catalog_refresh()

    def queue_catalog_refresh(self, *_args):
        if not self.catalog_refresh:
            self.catalog_refresh = GLib.timeout_add(150, self.refresh_catalog)

    def stop_catalog_watches(self, _window):
        self.monitor.disconnect(self.monitor_handler)
        self.catalog_watch.cancel()
        if self.catalog_refresh:
            GLib.source_remove(self.catalog_refresh)

    def refresh_catalog(self):
        self.catalog_refresh = 0
        self.set_selection(None)
        for _, _, button in self.apps:
            button.destroy()
        self.apps.clear()
        for app in catalog():
            button = styled(Gtk.Button(), "launcher-app")
            button.set_size_request(TILE_SIZE, TILE_SIZE)
            button.get_accessible().set_name(app.name)
            button.set_no_show_all(True)
            image = Gtk.Image.new_from_gicon(app.icon, Gtk.IconSize.DIALOG)
            image.set_pixel_size(self.icon_size)
            button.add(image)
            image.show()
            button.connect("clicked", self.launch_app, app)
            button.connect("focus-in-event", self.reveal_focused)
            self.row.pack_start(button, False, False, 0)
            self.apps.append((app, app.terms, button))
        self.filter_apps()
        return GLib.SOURCE_REMOVE

    def filter_apps(self, *_args):
        self.set_selection(None)
        query = folded(self.entry.get_text()).split()
        found = False
        for _, terms, button in self.apps:
            matches = all(word in terms for word in query)
            button.set_visible(matches)
            found |= matches
        self.scroller.set_visible(found)
        self.empty.set_visible(not found)
        self.move_scroll(0, animate=False)

    def set_selection(self, button):
        if self.selected is not None:
            self.selected.get_style_context().remove_class("launcher-selected")
        self.selected = button
        if button is not None:
            button.get_style_context().add_class("launcher-selected")

    def move_selection(self, distance):
        buttons = [button for _, _, button in self.apps if button.get_visible()]
        if not buttons:
            return
        if self.selected in buttons:
            index = max(0, min(len(buttons) - 1, buttons.index(self.selected) + distance))
        else:
            left = self.scroll.get_value()
            index = next((i for i, button in enumerate(buttons)
                          if button.get_allocation().x + TILE_SIZE > left), 0)
        button = buttons[index]
        self.set_selection(button)
        self.scroll_to_button(button, animate=True)

    def launch_selected(self, _entry=None):
        matches = [(app, button) for app, _, button in self.apps if button.get_visible()]
        if matches:
            app, button = next((item for item in matches if item[1] is self.selected), matches[0])
            self.launch_app(button, app)

    def launch_app(self, _button, app):
        try:
            app.launch(self.get_display().get_app_launch_context())
        except (GLib.Error, ValueError, OSError) as error:
            dialog = Gtk.MessageDialog(transient_for=self, modal=True,
                                       message_type=Gtk.MessageType.ERROR,
                                       buttons=Gtk.ButtonsType.CLOSE,
                                       text=f"Não foi possível abrir {app.name}")
            dialog.format_secondary_text(str(error))
            dialog.connect("response", lambda window, _response: window.destroy())
            dialog.show()
            return
        self.destroy()

    def handle_key(self, _window, event):
        search_open = self.search.get_search_mode()
        if event.keyval == Gdk.KEY_Escape:
            if search_open:
                self.entry.set_text("")
                self.search.set_search_mode(False)
            else:
                self.destroy()
            return True
        modifiers = (Gdk.ModifierType.CONTROL_MASK | Gdk.ModifierType.MOD1_MASK |
                     Gdk.ModifierType.SUPER_MASK | Gdk.ModifierType.SHIFT_MASK)
        if not event.state & modifiers:
            steps = {
                Gdk.KEY_Left: -1, Gdk.KEY_Up: -1, Gdk.KEY_KP_Left: -1, Gdk.KEY_KP_Up: -1,
                Gdk.KEY_Right: 1, Gdk.KEY_Down: 1, Gdk.KEY_KP_Right: 1, Gdk.KEY_KP_Down: 1,
                Gdk.KEY_Page_Up: -self.visible_apps, Gdk.KEY_Page_Down: self.visible_apps,
            }
            if event.keyval in steps:
                self.move_selection(steps[event.keyval])
                return True
            if event.keyval in (Gdk.KEY_Return, Gdk.KEY_KP_Enter):
                self.launch_selected()
                return True
        return self.search.handle_event(event) if not search_open else False

    def reveal_focused(self, button, _event):
        # Tab can focus icons outside the current viewport.
        self.set_selection(button)
        self.scroll_to_button(button, animate=False)
        return False

    def scroll_to_button(self, button, animate):
        x = button.get_allocation().x
        left = self.scroll_target if self.scroll_tick else self.scroll.get_value()
        width = self.scroll.get_page_size()
        if x < left:
            self.move_scroll(x, animate=animate)
        elif x + TILE_SIZE > left + width:
            self.move_scroll(x + TILE_SIZE - width, animate=animate)

    def scroll_apps(self, _widget, event):
        smooth, dx, dy = event.get_scroll_deltas()
        if smooth:
            delta = (dx if abs(dx) > abs(dy) else dy) * (TILE_SIZE + SPACING)
        elif event.direction in (Gdk.ScrollDirection.UP, Gdk.ScrollDirection.LEFT):
            delta = -2 * (TILE_SIZE + SPACING)
        else:
            delta = 2 * (TILE_SIZE + SPACING)
        self.scroll_by(delta * self.scroll_speed)
        return True

    def scroll_by(self, distance):
        position = self.scroll_target if self.scroll_tick else self.scroll.get_value()
        self.move_scroll(position + distance)

    def move_scroll(self, position, animate=True):
        if self.scroll_tick:
            self.remove_tick_callback(self.scroll_tick)
            self.scroll_tick = 0

        end = max(0, self.scroll.get_upper() - self.scroll.get_page_size())
        self.scroll_target = min(end, max(0, position))
        start = self.scroll.get_value()
        if (not animate or start == self.scroll_target
                or not self.get_settings().get_property("gtk-enable-animations")):
            self.scroll.set_value(self.scroll_target)
            return

        start_time = None

        def tick(_widget, frame_clock):
            nonlocal start_time
            now = frame_clock.get_frame_time()
            if start_time is None:
                start_time = now
            fraction = min(1.0, (now - start_time) / 180_000)
            eased = 1 - (1 - fraction) ** 3
            self.scroll.set_value(start + (self.scroll_target - start) * eased)
            if fraction == 1:
                self.scroll_tick = 0
                return GLib.SOURCE_REMOVE
            return GLib.SOURCE_CONTINUE

        self.scroll_tick = self.add_tick_callback(tick)


def toggle(app):
    if windows := app.get_windows():
        windows[0].destroy()
    else:
        Launcher(app)


if __name__ == "__main__":
    locale.setlocale(locale.LC_COLLATE, "")
    application = Gtk.Application(application_id="local.nagara.Launcher")
    register_dismiss(application, lambda window: window.destroy())
    application.connect("activate", toggle)
    raise SystemExit(application.run(None))
