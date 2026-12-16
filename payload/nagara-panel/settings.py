#!/usr/bin/python
"""Nagara settings, using the same wallpaper palette as the sidebar."""

import json
from math import radians
from pathlib import Path
from threading import Thread

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
gi.require_foreign("cairo")
gi.require_version("PangoCairo", "1.0")
from gi.repository import Gdk, GdkPixbuf, Gio, GLib, Gtk, Pango

from panel import SpotifyCard, SystemCard
from bluetooth_settings import BluetoothPage
from monitor_layout import MonitorLayout
from launcher_catalog import catalog
from launcher_catalog_dialog import CatalogDialog
from settings_widgets import box, button, folded, icon, label, styled
import preferences as prefs
from runtime import command
from theme import PALETTE, WINDOW_CONFIG, WINDOW_COLORS, load_style


APP_ID = "local.nagara.Settings"
DIRECTORY = Path(__file__).resolve().parent
PAGES = {
    "appearance": ("Aparência", "applications-graphics-symbolic"),
    "bar": ("Barra superior", "view-more-symbolic"),
    "launcher": ("Lançador", "view-app-grid-symbolic"),
    "windows": ("Janelas", "view-restore-symbolic"),
    "displays": ("Monitores", "video-display-symbolic"),
    "shortcuts": ("Atalhos", "input-keyboard-symbolic"),
    "notifications": ("Notificações", "preferences-system-notifications-symbolic"),
    "audio": ("Áudio", "audio-speakers-symbolic"),
    "media": ("Mídia", "audio-x-generic-symbolic"),
    "capture": ("Captura", "camera-photo-symbolic"),
    "network": ("Conexões", "network-wireless-symbolic"),
    "bluetooth": ("Bluetooth", "bluetooth-symbolic"),
    "system": ("Sistema", "computer-symbolic"),
}
SHORTCUT_ACTIONS = {
    "window-close": "Fechar janela",
    "window-toggle-fullscreen": "Alternar tela cheia",
    "window-toggle-maximize-to-edges": "Maximizar até as bordas",
    "window-toggle-floating": "Alternar janela flutuante",
    "window-focus-left": "Focar janela à esquerda",
    "window-focus-right": "Focar janela à direita",
    "window-focus-last": "Voltar à última janela",
    "column-move-left": "Mover coluna para a esquerda",
    "column-move-right": "Mover coluna para a direita",
    "column-toggle-tabbed": "Alternar abas da coluna",
    "overview-toggle": "Visão geral das janelas",
    "workspace-previous": "Workspace anterior",
    "workspace-next": "Próximo workspace",
    "workspace-set-layout toggle stacking scrolling": "Alternar Scrolling e Stacking",
    "output-focus-next": "Focar o próximo monitor",
    "spawn kitty": "Abrir terminal",
    "spawn nautilus": "Abrir arquivos",
    "spawn fuzzel": "Abrir Fuzzel",
    f"spawn /usr/bin/python {DIRECTORY / 'launcher.py'}": "Abrir lançador",
    f"spawn {command('launcher')[0]} launcher": "Abrir lançador",
    f"spawn /usr/bin/python {DIRECTORY / 'panel.py'}": "Menu lateral",
}
OUTPUT = "@DEFAULT_AUDIO_SINK@"
MICROPHONE = "@DEFAULT_AUDIO_SOURCE@"


class Wallpaper(Gtk.DrawingArea):
    def __init__(self):
        super().__init__(height_request=177)
        self.preview = None
        self.connect("draw", self.draw_preview)

    def set_preview(self, preview):
        self.preview = preview
        self.queue_draw()

    def draw_preview(self, _widget, cr):
        width, height = self.get_allocated_width(), self.get_allocated_height()
        radius = min(9, width / 2, height / 2)
        for x, y, a in ((width-radius, radius, -90), (width-radius, height-radius, 0),
                        (radius, height-radius, 90), (radius, radius, 180)):
            cr.arc(x, y, radius, radians(a), radians(a + 90))
        cr.close_path()
        cr.clip()
        if self.preview:
            pw, ph = self.preview.get_width(), self.preview.get_height()
            scale = max(width / pw, height / ph)
            cr.save()
            cr.translate((width - pw * scale) / 2, (height - ph * scale) * 0.43)
            cr.scale(scale, scale)
            Gdk.cairo_set_source_pixbuf(cr, self.preview, 0, 0)
            cr.paint()
            cr.restore()
        return False


class Settings(Gtk.ApplicationWindow):
    def __init__(self, app, initial_page):
        super().__init__(application=app, title="Configurações")
        self.set_name("nagara-settings")
        self.set_default_size(1030, 740)
        self.set_size_request(650, 470)
        self.set_decorated(False)
        self.set_visual(self.get_screen().get_rgba_visual())
        self.setup_theme()
        self.closing = False
        self.busy = False
        self.theme_cache = None
        self.theme_pending = None
        self.rendered_palettes = None
        self.bar_clock_timer = 0
        self.now_playing_timer = 0
        self.system_timer = 0
        self.search_items = []
        self.scrollers = {}
        self.navigation = {}
        self.active_page = initial_page
        self.connect("key-press-event", self.on_key)
        self.connect("destroy", self.cleanup)

        shell = styled(box(True), "settings-frame")
        self.frame_provider = Gtk.CssProvider()
        shell.get_style_context().add_provider(self.frame_provider, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION + 1)
        self.update_frame()
        self.add(shell)
        sidebar = styled(box(spacing=12), "settings-sidebar")
        sidebar.set_size_request(194, -1)
        shell.pack_start(sidebar, False, False, 0)

        brand = styled(box(True, 10), "settings-brand")
        badge = styled(box(), "brand-icon")
        badge.add(icon("emblem-system-symbolic", 18))
        brand.pack_start(badge, False, False, 0)
        brand.pack_start(label("Configurações", "brand-name"), True, True, 0)
        sidebar.pack_start(brand, False, False, 0)
        navigation_scroll = Gtk.ScrolledWindow()
        navigation_scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        navigation_box = box(spacing=5)
        navigation_scroll.add(navigation_box)
        sidebar.pack_start(navigation_scroll, True, True, 0)
        for key, (title, symbol) in PAGES.items():
            item = button(title, lambda page=key: self.navigate(page), "nav-button", symbol)
            navigation_box.pack_start(item, False, False, 0)
            self.navigation[key] = item

        main = styled(box(), "settings-main")
        shell.pack_start(main, True, True, 0)
        drag_area = Gtk.EventBox(visible_window=False)
        drag_area.add_events(Gdk.EventMask.BUTTON_PRESS_MASK)
        drag_area.connect("button-press-event", self.begin_drag)
        header = styled(box(True, 12), "settings-header")
        drag_area.add(header)
        main.pack_start(drag_area, False, False, 0)
        self.header = label("Configurações", "headline")
        header.pack_start(self.header, True, True, 0)
        self.search = styled(Gtk.SearchEntry(placeholder_text="Buscar ajustes"), "settings-search")
        self.search.set_width_chars(17)
        self.search.connect("search-changed", self.search_changed)
        self.search.connect("activate", self.activate_search)
        header.pack_start(self.search, False, False, 0)
        close = button("", self.close, "close-button", "window-close-symbolic")
        close.set_tooltip_text("Fechar")
        close.get_accessible().set_name("Fechar")
        header.pack_end(close, False, False, 0)

        self.stack = Gtk.Stack(transition_type=Gtk.StackTransitionType.SLIDE_UP_DOWN,
                               transition_duration=175)
        self.stack.set_hhomogeneous(False)
        self.stack.set_vhomogeneous(False)
        main.pack_start(self.stack, True, True, 0)

        self.status = styled(label(), "settings-status")
        self.status.set_no_show_all(True)
        self.status.set_line_wrap(True)
        main.pack_end(self.status, False, False, 0)

        self.ensure_page("appearance")
        self.results = self.make_page("search")
        self.navigate(initial_page, reset_search=False)
        self.watchers = []
        for path in (PALETTE, prefs.DESKTOP_STATE, WINDOW_CONFIG.resolve(), WINDOW_COLORS):
            monitor = Gio.File.new_for_path(str(path.parent)).monitor_directory(
                Gio.FileMonitorFlags.WATCH_MOVES, None)
            monitor.connect("changed", self.theme_file_changed, path.name)
            self.watchers.append(monitor)

    def setup_theme(self):
        self.provider = Gtk.CssProvider()
        self.reload_style()
        Gtk.StyleContext.add_provider_for_screen(
            self.get_screen(), self.provider, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)

    def reload_style(self):
        load_style(self.provider, DIRECTORY / "settings.css")

    def theme_file_changed(self, _monitor, file, other, event, name):
        names = {item.get_basename() for item in (file, other) if item}
        if name in names and event in (
            Gio.FileMonitorEvent.CHANGES_DONE_HINT, Gio.FileMonitorEvent.RENAMED,
            Gio.FileMonitorEvent.CREATED, Gio.FileMonitorEvent.MOVED_IN,
        ):
            if name in (WINDOW_CONFIG.name, WINDOW_COLORS.name):
                self.reload_style()
                self.update_frame()
                if name == WINDOW_COLORS.name and "windows" in self.scrollers:
                    self.sync_border_choice()
            else:
                if name == PALETTE.name:
                    self.reload_style()
                    if "windows" in self.scrollers:
                        self.sync_border_choice()
                self.refresh_theme()

    def make_page(self, key):
        scroller = styled(Gtk.ScrolledWindow(), "settings-scroll")
        scroller.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        content = styled(box(spacing=13), "settings-page")
        scroller.add(content)
        self.scrollers[key] = scroller
        self.stack.add_named(scroller, key)
        return content

    def ensure_page(self, key):
        if key not in self.scrollers:
            content = self.make_page(key)
            getattr(self, "page_" + key)(content)
            content.show_all()

    def section(self, page, title):
        page.pack_start(label(title, "section-title"), False, False, 0)
        group = styled(box(spacing=0), "settings-card")
        page.pack_start(group, False, False, 0)
        return group

    def row(self, group, page, symbol, title, description, control):
        if group.get_children():
            group.pack_start(Gtk.Separator(), False, False, 0)
        row = styled(box(True, 12), "setting-row")
        row.pack_start(styled(icon(symbol), "row-icon"), False, False, 0)
        prose = box(spacing=3, valign=Gtk.Align.CENTER)
        prose.pack_start(label(title, "setting-title"), False, False, 0)
        if description:
            prose.pack_start(label(description, "setting-detail"), False, False, 0)
        row.pack_start(prose, True, True, 0)
        row.pack_end(control, False, False, 0)
        group.pack_start(row, False, False, 0)
        self.search_items.append((page, title, description, row))
        return row

    def slider(self, value, minimum, maximum, suffix, apply, preview=None):
        control = box(True, 8, valign=Gtk.Align.CENTER)
        scale = Gtk.Scale.new_with_range(Gtk.Orientation.HORIZONTAL, minimum, maximum, 1)
        scale.set_size_request(103, -1)
        scale.set_draw_value(False)
        scale.set_value(value)
        indicator = label("", "setting-value")
        indicator.set_width_chars(5)
        indicator.set_xalign(1)
        action = button("Aplicar", lambda: apply(round(scale.get_value())))
        action.set_sensitive(False)

        def value_changed(widget):
            number = round(widget.get_value())
            indicator.set_text(f"{number}{suffix}")
            action.set_sensitive(number != value)
            if preview:
                preview(number)

        def sync(new_value):
            nonlocal value
            value = new_value
            scale.set_value(value)
            value_changed(scale)

        scale.connect("value-changed", value_changed)
        value_changed(scale)
        control.add(scale)
        control.add(indicator)
        control.add(action)
        return control, sync

    def run_task(self, work, message=None, finished=None, changing=False, failed=None):
        if changing:
            if self.busy:
                return
            self.busy = True
            self.show_status("Aplicando…")

        def deliver(result, error):
            if self.closing:
                return
            if changing:
                self.busy = False
            if error:
                if failed:
                    failed()
                self.show_status(error, error=True)
            else:
                if finished:
                    finished(result)
                if message:
                    self.show_status(message)
                elif changing:
                    self.status.hide()
            return GLib.SOURCE_REMOVE

        def run():
            try:
                result = work()
            except Exception as error:
                GLib.idle_add(deliver, None, str(error))
            else:
                GLib.idle_add(deliver, result, None)

        Thread(target=run, daemon=True).start()

    def show_status(self, text, error=False):
        css = self.status.get_style_context()
        if error:
            css.add_class("status-error")
        else:
            css.remove_class("status-error")
        self.status.set_text(text)
        self.status.show()

    def launch(self, *command):
        try:
            Gio.Subprocess.new([str(arg) for arg in command], Gio.SubprocessFlags.NONE)
        except GLib.Error as error:
            self.show_status(error.message, error=True)

    def navigate(self, page, reset_search=True):
        if reset_search:
            self.search.set_text("")
        if self.active_page == "bluetooth" and page != "bluetooth":
            self.bluetooth.leave()
        if self.active_page == "bar" and page != "bar":
            self.stop_bar_clock()
        if page != "media" and self.now_playing_timer:
            GLib.source_remove(self.now_playing_timer)
            self.now_playing_timer = 0
        if page != "system" and self.system_timer:
            GLib.source_remove(self.system_timer)
            self.system_timer = 0
        self.ensure_page(page)
        self.active_page = page
        self.header.set_text(PAGES[page][0])
        self.scrollers[page].show()
        self.stack.set_visible_child_name(page)
        for key, widget in self.navigation.items():
            css = widget.get_style_context()
            css.add_class("nav-active") if key == page else css.remove_class("nav-active")
        self.status.hide()
        if page in ("appearance", "bar", "launcher"):
            self.refresh_theme()
        if page == "bar" and not self.bar_clock_timer:
            self.update_bar_clock()
            self.bar_clock_timer = GLib.timeout_add_seconds(1, self.update_bar_clock)
        if page == "audio":
            self.refresh_audio()
        if page == "displays" and not self.monitor_before:
            self.refresh_displays()
        if page == "shortcuts":
            self.refresh_shortcuts()
        if page == "capture":
            self.refresh_capture_keys()
        if page == "windows":
            self.refresh_window_keys()
        if page == "notifications":
            self.refresh_quiet()
        if page == "media":
            self.spotify.update()
            if not self.now_playing_timer:
                self.now_playing_timer = GLib.timeout_add_seconds(2, self.update_media)
        if page == "system":
            self.metrics.update()
            if not self.system_timer:
                self.system_timer = GLib.timeout_add_seconds(2, self.update_system)
        if page == "bluetooth":
            self.bluetooth.enter()
            if not self.bluetooth_audio.get_children():
                self.refresh_bluetooth_audio()
        if page == "network":
            self.refresh_network()

    def search_changed(self, entry):
        terms = folded(entry.get_text()).split()
        if not terms:
            self.navigate(self.active_page, reset_search=False)
            return
        for page in PAGES:
            self.ensure_page(page)
        for child in self.results.get_children():
            child.destroy()
        page_order = {page: index for index, page in enumerate(PAGES)}
        count = 0
        for page, title, description, row in sorted(self.search_items, key=lambda item: page_order[item[0]]):
            category, symbol = PAGES[page]
            haystack = folded(f"{category} {title} {description}")
            if not all(word in haystack for word in terms):
                continue
            result = button(f"{title}   ·   {category}",
                            lambda p=page, r=row: self.jump_to(p, r), "search-result", symbol)
            self.results.pack_start(result, False, False, 0)
            count += 1
        if not count:
            self.results.pack_start(label("Nenhum ajuste encontrado", "setting-detail"), False, False, 0)
        self.results.show_all()
        self.header.set_text("Resultados")
        self.stack.set_visible_child_name("search")
        self.status.hide()

    def activate_search(self, _entry):
        results = self.results.get_children()
        if self.stack.get_visible_child_name() == "search" and results and isinstance(results[0], Gtk.Button):
            results[0].clicked()

    def jump_to(self, page, row):
        self.navigate(page)
        if page == "bluetooth" and row:
            if row.is_ancestor(self.bluetooth_audio):
                self.bluetooth.headphones.set_expanded(True)
            if row == self.bluetooth.adapter_options:
                self.bluetooth.adapter_options.set_expanded(True)
        if page == "audio" and row:
            target = self.audio_device_page if row.is_ancestor(self.audio_device_page) else self.audio_app_page
            self.audio_stack.set_visible_child(target)
        if row:
            scroller = self.scrollers[page]
            def scroll():
                translated = row.translate_coordinates(scroller.get_child().get_child(), 0, 0)
                if translated:
                    scroller.get_vadjustment().set_value(max(0, translated[1] - 10))
                return GLib.SOURCE_REMOVE
            GLib.idle_add(scroll)

    def begin_drag(self, _widget, event):
        if event.button == 1:
            self.begin_move_drag(event.button, int(event.x_root), int(event.y_root), event.time)
            return True
        return False

    def on_key(self, _widget, event):
        if event.keyval == Gdk.KEY_Escape:
            if self.search.get_text():
                self.search.set_text("")
            else:
                self.close()
            return True
        if event.keyval == Gdk.KEY_f and event.state & Gdk.ModifierType.CONTROL_MASK:
            self.search.grab_focus()
            return True
        return False

    def cleanup(self, _widget):
        self.closing = True
        if "bluetooth" in self.scrollers:
            self.bluetooth.close()
        self.stop_bar_clock()
        for watcher in self.watchers:
            watcher.cancel()
        if self.now_playing_timer:
            GLib.source_remove(self.now_playing_timer)
        if self.system_timer:
            GLib.source_remove(self.system_timer)

    def page_appearance(self, page):
        hero = styled(Gtk.Overlay(), "wallpaper-hero")
        self.wallpaper = Wallpaper()
        hero.add(self.wallpaper)
        overlay = box(True, 10, valign=Gtk.Align.END)
        overlay.set_margin_start(13)
        overlay.set_margin_end(13)
        overlay.set_margin_bottom(13)
        overlay.pack_start(button("Trocar wallpaper", self.choose_wallpaper, "primary",
                                  "preferences-desktop-wallpaper-symbolic"), False, False, 0)
        self.wallpaper_name = label("", "wallpaper-name")
        self.wallpaper_name.set_max_width_chars(26)
        overlay.pack_end(self.wallpaper_name, False, False, 0)
        hero.add_overlay(overlay)
        page.pack_start(hero, False, False, 0)
        page.add(label("Paletas", "appearance-heading"))
        collection = styled(box(spacing=9), "appearance-palettes")
        self.palette_grid = Gtk.Grid(column_homogeneous=True, column_spacing=9, row_spacing=8)
        collection.add(label("Do wallpaper", "appearance-subheading"))
        collection.add(self.palette_grid)
        self.fixed_grid = Gtk.Grid(column_homogeneous=True, column_spacing=9)
        fixed = label("Fixas", "appearance-subheading")
        fixed.set_margin_top(4)
        collection.add(fixed)
        collection.add(self.fixed_grid)
        page.add(collection)
        self.presets = {}
        self.palette_options = None
        self.search_items.append(("appearance", "Trocar wallpaper", "papel de parede imagem", hero))
        divider = styled(Gtk.Separator(), "appearance-divider")
        page.add(divider)
        page.add(label("Personalização", "appearance-heading"))
        controls = styled(box(spacing=9), "appearance-options")
        page.add(controls)
        group = self.section(controls, "Ponteiro")
        cursor = prefs.window_options().get("input", {}).get("cursor", {})
        self.row(group, "appearance", "input-mouse-symbolic", "Tamanho do ponteiro",
                 "Tamanho do cursor dentro da sessão",
                 self.saved_slider(cursor.get("size", 24), 16, 72, " px",
                                   lambda value: prefs.set_umbriel("input.cursor", "size", value)))
        typography = self.section(controls, "Tipografia")
        self.interface = Gio.Settings.new("org.gnome.desktop.interface")
        fonts = styled(Gtk.FontButton(font=self.interface.get_string("font-name"),
                                      title="Fonte dos aplicativos GTK"), "action")
        fonts.set_use_font(True)
        fonts.connect("font-set", self.choose_font)
        fonts.set_sensitive(self.interface.is_writable("font-name"))
        self.row(typography, "appearance", "preferences-desktop-font-symbolic", "Fonte dos aplicativos GTK",
                 "Selecionar família e tamanho", fonts)

    def page_bar(self, page):
        try:
            current = prefs.bar_configuration()
        except (OSError, ValueError):
            current = {"height": 32, "clock": "time", "modules": {}, "tray_click": True}

        preview = styled(Gtk.Overlay(), "wallpaper-hero")
        self.bar_wallpaper = Wallpaper()
        self.bar_wallpaper.set_size_request(-1, 144)
        preview.add(self.bar_wallpaper)
        strip = box(True, 8, valign=Gtk.Align.START, halign=Gtk.Align.FILL)
        left = styled(box(True, 5), "bar-preview")
        right = styled(box(True, 5), "bar-preview")
        strip.pack_start(left, False, False, 0)
        strip.pack_end(right, False, False, 0)
        space = styled(label("1"), "bar-preview-workspace")
        left.pack_start(space, False, False, 0)
        left.pack_start(label("2"), False, False, 0)
        self.bar_clock = styled(label(), "bar-preview-clock")
        self.bar_clock_format = current["clock"]
        left.pack_start(self.bar_clock, False, False, 0)
        module_icons = {
            "custom/notificacoes": icon("preferences-system-notifications-symbolic", 17),
            "pulseaudio": icon("audio-volume-high-symbolic", 17),
            "group/aplicativos": icon("pan-start-symbolic", 14),
        }
        for widget in module_icons.values():
            right.pack_end(widget, False, False, 0)
        preview_modules = {"clock": self.bar_clock, **module_icons}

        def show_module(name, visible):
            widget = preview_modules[name]
            widget.set_no_show_all(not visible)
            widget.set_visible(visible)

        for name in preview_modules:
            show_module(name, current["modules"].get(name, True))
        self.update_bar_clock()
        preview.add_overlay(strip)
        page.pack_start(preview, False, False, 0)
        fill = Gtk.CssProvider()
        for group in (left, right):
            group.get_style_context().add_provider(fill, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION + 1)
        rounded = Gtk.CssProvider()
        space.get_style_context().add_provider(rounded, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION + 1)

        def preview_opacity(percent):
            self.preview_opacity = percent
            color = preview.get_style_context().lookup_color("panel_bg")[1].to_string()
            css = f".bar-preview {{ background-color: alpha({color}, {percent / 100:.2f}); }}"
            fill.load_from_data(css.encode())

        def preview_icons(size):
            for widget in (module_icons["custom/notificacoes"], module_icons["pulseaudio"]):
                widget.set_pixel_size(size)

        def preview_corners(radius):
            rounded.load_from_data(f".bar-preview-workspace {{ border-radius: {radius}px; }}".encode())

        self.preview_bar = preview_opacity
        surfaces = self.section(page, "Fundo e tamanho")
        self.row(surfaces, "bar", "view-more-symbolic", "Opacidade do fundo",
                 "Veja a transparência sobre o seu wallpaper",
                 self.saved_slider(prefs.bar_value("opacity"), 0, 100, "%",
                                   lambda value: prefs.set_bar_value("opacity", value), preview=preview_opacity))
        self.row(surfaces, "bar", "view-fullscreen-symbolic", "Altura da barra",
                 "Altura dos blocos da barra",
                 self.saved_slider(current["height"], 28, 48, " px", prefs.set_bar_height,
                                   preview=lambda height: strip.set_size_request(-1, height)))
        self.row(surfaces, "bar", "preferences-system-notifications-symbolic", "Tamanho dos ícones",
                 "Notificações e volume",
                 self.saved_slider(prefs.bar_value("icons"), 14, 29, " px",
                                   lambda value: prefs.set_bar_value("icons", value), preview=preview_icons))

        menu_group = self.section(page, "Menu lateral")
        self.row(menu_group, "bar", "input-keyboard-symbolic", "Atalho do menu",
                 "Edite a combinação que alterna o painel lateral",
                 button("Ver atalhos", self.open_menu_shortcut))

        modules = self.section(page, "O que aparece na barra")
        for name, title, symbol in (
            ("clock", "Relógio", "preferences-system-time-symbolic"),
            ("group/aplicativos", "Bandeja de aplicativos", "view-app-grid-symbolic"),
            ("pulseaudio", "Volume", "audio-volume-high-symbolic"),
            ("custom/notificacoes", "Notificações", "preferences-system-notifications-symbolic"),
        ):
            self.row(modules, "bar", symbol, title, "",
                     self.setting_switch(current["modules"].get(name, True),
                                         lambda state, node=name: prefs.set_bar_module(node, state),
                                         applied=lambda state, node=name: show_module(node, state)))

        clock = self.section(page, "Relógio e bandeja")
        self.row(clock, "bar", "preferences-system-time-symbolic", "Formato do relógio",
                 "Escolha como a data e a hora aparecem",
                 self.saved_choice(current["clock"], [(key, spec[0]) for key, spec in prefs.BAR_CLOCKS.items()],
                                   prefs.set_bar_clock, applied=self.set_bar_preview_clock))
        self.row(clock, "bar", "input-mouse-symbolic", "Como revelar a bandeja",
                 "Escolha como os ícones dos aplicativos aparecem",
                 self.saved_choice("click" if current["tray_click"] else "hover",
                                   (("click", "Ao clicar"), ("hover", "Ao passar o mouse")),
                                   lambda value: prefs.set_bar_tray_click(value == "click")))

        spaces = self.section(page, "Workspaces")
        self.row(spaces, "bar", "view-grid-symbolic", "Cantos do destaque",
                 "Raio do fundo atrás do número do workspace",
                 self.saved_slider(prefs.bar_value("workspace_radius"), 0, 9, " px",
                                   lambda value: prefs.set_bar_value("workspace_radius", value),
                                   preview=preview_corners))

    def page_launcher(self, page):
        options = prefs.launcher_configuration()
        picture = styled(Gtk.Overlay(), "wallpaper-hero")
        self.launcher_wallpaper = Wallpaper()
        self.launcher_wallpaper.set_size_request(-1, 144)
        picture.add(self.launcher_wallpaper)

        preview = box(spacing=5, halign=Gtk.Align.CENTER, valign=Gtk.Align.END)
        preview.set_margin_bottom(8)
        search = styled(box(True, 7), "launcher-preview-surface")
        search.pack_start(icon("system-search-symbolic", 14), False, False, 0)
        search.pack_start(label("Buscar aplicativos"), True, True, 0)
        search.show_all()
        search.set_no_show_all(True)
        preview.pack_start(search, False, False, 0)
        dock = styled(box(True, 4), "launcher-preview-surface")
        preview.pack_start(dock, False, False, 0)
        images = []

        def update_preview():
            for tile, _ in images:
                tile.destroy()
            images.clear()
            for app in catalog()[:prefs.LAUNCHER_RANGES["visible_apps"][2]]:
                tile = styled(box(halign=Gtk.Align.CENTER), "launcher-preview-tile")
                tile.set_size_request(34, 34)
                image = Gtk.Image.new_from_gicon(app.icon, Gtk.IconSize.DIALOG)
                tile.add(image)
                image.show()
                tile.set_no_show_all(True)
                dock.pack_start(tile, False, False, 0)
                images.append((tile, image))
            preview_value("visible_apps", options["visible_apps"])

        picture.add_overlay(preview)
        page.pack_start(picture, False, False, 0)

        fill = Gtk.CssProvider()
        for surface in (dock, search):
            surface.get_style_context().add_provider(fill, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION + 1)

        def preview_value(key, value):
            options[key] = value
            for index, (tile, image) in enumerate(images):
                image.set_pixel_size(round(options["icon_size"] * 0.62))
                tile.set_visible(index < options["visible_apps"])
            search.set_visible(options["search_on_open"])
            background = ("@panel_glass" if options["theme_opacity"]
                          else f"alpha(@panel_bg, {options['opacity'] / 100:.2f})")
            fill.load_from_data((
                f".launcher-preview-surface {{ background-color: {background}; }}"
            ).encode())

        def slider(key, units, live=False):
            _, low, high = prefs.LAUNCHER_RANGES[key]
            return self.saved_slider(options[key], low, high, units,
                                     lambda value: prefs.set_launcher_value(key, value),
                                     preview=(lambda value: preview_value(key, value)) if live else None)

        update_preview()
        apps = self.section(page, "Aplicativos")
        self.row(apps, "launcher", "view-app-grid-symbolic", "Gerenciar aplicativos e atalhos",
                 "Adicione arquivos, Flatpaks ou comandos e oculte os ícones que quiser",
                 button("Gerenciar", lambda: CatalogDialog(self, update_preview)))

        appearance = self.section(page, "Aparência")
        self.row(appearance, "launcher", "view-app-grid-symbolic", "Ícones por fileira",
                 "Quantos aplicativos aparecem de uma vez", slider("visible_apps", "", live=True))
        self.row(appearance, "launcher", "view-fullscreen-symbolic", "Tamanho dos ícones",
                 "Tamanho dos símbolos na barra", slider("icon_size", " px", live=True))
        opacity = slider("opacity", "%", live=True)

        def use_theme(enabled):
            preview_value("theme_opacity", enabled)
            opacity.set_sensitive(not enabled)

        self.row(appearance, "launcher", "preferences-desktop-theme-symbolic", "Usar transparência do tema",
                 "Acompanha a opacidade das superfícies do Nagara",
                 self.setting_switch(options["theme_opacity"],
                                     lambda value: prefs.set_launcher_value("theme_opacity", value),
                                     applied=use_theme))
        self.row(appearance, "launcher", "view-more-symbolic", "Opacidade do lançador",
                 "Ajuste disponível com a transparência do tema desligada", opacity)
        use_theme(options["theme_opacity"])

        behavior = self.section(page, "Comportamento")
        self.row(behavior, "launcher", "system-search-symbolic", "Mostrar busca ao abrir",
                 "Deixe a busca pronta ou faça aparecer quando começar a digitar",
                 self.setting_switch(options["search_on_open"],
                                     lambda value: prefs.set_launcher_value("search_on_open", value),
                                     applied=lambda value: preview_value("search_on_open", value)))
        self.row(behavior, "launcher", "input-mouse-symbolic", "Velocidade da rolagem",
                 "Ajusta o deslocamento por movimento da roda ou do touchpad",
                 slider("scroll_speed", "%"))
        self.row(behavior, "launcher", "go-up-symbolic", "Duração da animação de entrada",
                 "Use 0 ms para abrir imediatamente", slider("animation_duration", " ms"))
        self.row(behavior, "launcher", "input-keyboard-symbolic", "Testar lançador",
                 "Abre o lançador com as preferências aplicadas",
                 button("Abrir", lambda: self.launch(*command("launcher"))))

    def set_bar_preview_clock(self, value):
        self.bar_clock_format = value
        self.update_bar_clock()

    def update_bar_clock(self):
        display = prefs.BAR_CLOCKS[self.bar_clock_format][1]
        self.bar_clock.set_text(GLib.DateTime.new_now_local().format(display))
        return GLib.SOURCE_CONTINUE

    def stop_bar_clock(self):
        if self.bar_clock_timer:
            GLib.source_remove(self.bar_clock_timer)
            self.bar_clock_timer = 0

    def open_menu_shortcut(self):
        self.navigate("shortcuts")
        self.shortcut_filter.set_text("menu lateral")

    def choose_font(self, control):
        if self.interface.set_string("font-name", control.get_font()):
            self.show_status("Fonte aplicada aos aplicativos GTK")
        else:
            control.set_font(self.interface.get_string("font-name"))
            self.show_status("Não foi possível salvar a fonte", error=True)

    def populate_palettes(self, options, selected):
        if options != self.palette_options:
            self.palette_options = options
            old_tiles = {tile for tile, _swatches in self.presets.values()}
            self.search_items = [item for item in self.search_items if item[3] not in old_tiles]
            for grid in (self.palette_grid, self.fixed_grid):
                for child in grid.get_children():
                    child.destroy()
            self.presets.clear()
            positions = {self.palette_grid: 0, self.fixed_grid: 0}
            for number, (key, (_name, hint, colors)) in enumerate(options.items(), 1):
                name = f"Paleta {number}"
                grid = self.fixed_grid if key in {"matte-black", "tokyo-night"} else self.palette_grid
                tile = styled(Gtk.Button(), "theme-tile")
                content = box(True, 7)
                content.pack_start(label(name, "setting-title"), True, True, 0)
                swatches = Gtk.DrawingArea(width_request=59, height_request=19, valign=Gtk.Align.CENTER)
                swatches.connect("draw", self.draw_swatches, [colors[i] for i in (0, 2, 3, 1)])
                content.pack_end(swatches, False, False, 0)
                tile.add(content)
                tile.set_tooltip_text(hint)
                tile.connect("clicked", lambda _tile, value=key: self.apply_theme(value))
                index = positions[grid]
                grid.attach(tile, index % 3, index // 3, 1, 1)
                positions[grid] += 1
                self.presets[key] = (tile, swatches)
                self.search_items.append(("appearance", name, hint + " tema paleta", tile))
            self.palette_grid.show_all()
            self.fixed_grid.show_all()
        for key, (tile, _swatches) in self.presets.items():
            css = tile.get_style_context()
            if key == selected:
                css.add_class("theme-active")
            else:
                css.remove_class("theme-active")

    def draw_swatches(self, _widget, context, colors):
        for index, color in enumerate(colors):
            rgb = Gdk.RGBA()
            if rgb.parse(color):
                context.arc(7 + index * 14, 9.5, 4.4, 0, 6.2831853)
                context.set_source_rgba(rgb.red, rgb.green, rgb.blue, 1)
                context.fill_preserve()
                context.set_source_rgba(1, 1, 1, 0.20)
                context.set_line_width(1)
                context.stroke()
        return False

    def refresh_theme(self):
        preset, path = prefs.theme_state()
        preset = "nagara" if preset == "manuscrito" else preset
        try:
            metadata = path.stat() if path else None
        except OSError:
            path, metadata = None, None
        key = (path, metadata.st_mtime_ns, metadata.st_size) if metadata else (None,)
        self.wallpaper_name.set_text(path.name if path else "Papel de parede")
        self.wallpaper_name.set_tooltip_text(str(path) if path else None)
        self.requested_theme_image = key

        if self.theme_cache and self.theme_cache[0] == key:
            options, preview = self.theme_cache[1]
            self.wallpaper.set_preview(preview)
            if "bar" in self.scrollers:
                self.bar_wallpaper.set_preview(preview)
                self.preview_bar(self.preview_opacity)
            if "launcher" in self.scrollers:
                self.launcher_wallpaper.set_preview(preview)
            if self.rendered_palettes != (key, preset):
                self.populate_palettes(options, preset)
                self.rendered_palettes = (key, preset)
            return
        if self.theme_pending:
            return
        self.theme_pending = key

        def read():
            options = json.loads(prefs.run(prefs.EOS_THEME, "theme", "palettes", timeout=12))
            preview = GdkPixbuf.Pixbuf.new_from_file_at_scale(str(path), 1050, 670, True) if path else None
            return options, preview

        def show(result):
            self.theme_cache = (key, result)
            self.theme_pending = None
            self.refresh_theme()

        def failed():
            self.theme_pending = None
            if self.requested_theme_image != key:
                self.refresh_theme()

        self.run_task(read, finished=show, failed=failed)

    def choose_wallpaper(self):
        self.run_task(lambda: prefs.run(prefs.EOS_THEME, "theme", "wallpaper", timeout=None),
                      finished=lambda _result: (self.status.hide(), self.refresh_theme()), changing=True)

    def apply_theme(self, name):
        if name != prefs.theme_state()[0]:
            self.run_task(lambda: prefs.run(prefs.EOS_THEME, "theme", "refresh", "--preset", name, timeout=None),
                          "Paleta aplicada", finished=lambda _result: self.refresh_theme(), changing=True)

    def update_frame(self):
        appearance = prefs.window_options().get("appearance", {})
        radius = max(0, appearance.get("corner_radius", 5))
        self.frame_provider.load_from_data(f".settings-frame {{ border-radius: {radius}px; }}".encode())
        if hasattr(self, "window_sample"):
            border = max(0, appearance.get("border_width", 1))
            self.sample_provider.load_from_data(
                (f".window-sample-frame {{ border-radius: {radius}px; border-width: {border}px; }}").encode())

    def saved_switch(self, active, section, key):
        return self.setting_switch(active, lambda value: prefs.set_umbriel(section, key, value))

    def setting_switch(self, active, write, applied=None):
        widget = Gtk.Switch(active=active, valign=Gtk.Align.CENTER)

        def change(control, selected):
            previous = control.get_state()
            def settle(_result):
                self.sync_switch(control, selected, handler)
                if applied:
                    applied(selected)

            self.run_task(lambda: write(selected), "Preferência salva",
                          finished=settle,
                          failed=lambda: self.sync_switch(control, previous, handler), changing=True)
            return True

        handler = widget.connect("state-set", change)
        return widget

    def saved_choice(self, current, choices, write, applied=None):
        combo = styled(Gtk.ComboBoxText(), "settings-combo")
        controls = box(True, 8, valign=Gtk.Align.CENTER)
        for value, title in choices:
            combo.append(value, title)
        combo.set_active_id(current)

        def apply():
            selected = combo.get_active_id()

            def settle(_result):
                nonlocal current
                current = selected
                confirm.set_sensitive(combo.get_active_id() != current)
                if applied:
                    applied(selected)

            self.run_task(lambda: write(selected), "Preferência salva", changing=True, finished=settle)

        confirm = button("Aplicar", apply)
        confirm.set_sensitive(False)
        combo.connect("changed", lambda control: confirm.set_sensitive(
            bool(control.get_active_id()) and control.get_active_id() != current))
        controls.add(combo)
        controls.add(confirm)
        return controls

    def saved_slider(self, value, minimum, maximum, units, write, preview=None):
        def apply(value):
            self.run_task(lambda: write(value), "Preferência salva",
                          finished=lambda _result: (sync(value), self.update_frame()), changing=True)
        control, sync = self.slider(value, minimum, maximum, units, apply, preview)
        return control

    def page_windows(self, page):
        radius, gap, animation = prefs.window_settings()
        config = prefs.window_options()
        appearance = config.get("appearance", {})
        blur = appearance.get("blur", {})
        opening = self.section(page, "Como os aplicativos abrem")
        self.row(opening, "windows", "view-fullscreen-symbolic", "Modo de abertura",
                 "Aplica às próximas janelas. Diálogos e regras específicas mantêm seu comportamento.",
                 self.saved_choice(prefs.opening_mode(),
                                   [(key, title) for key, (title, _) in prefs.OPENING_MODES.items()],
                                   prefs.set_opening_mode))
        finish = self.section(page, "Bordas e cantos")
        sample = styled(box(), "window-sample")
        self.window_sample = styled(box(halign=Gtk.Align.CENTER, valign=Gtk.Align.CENTER),
                                    "window-sample-frame")
        self.sample_provider = Gtk.CssProvider()
        self.window_sample.get_style_context().add_provider(
            self.sample_provider, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION + 1)
        self.window_sample.add(label("Prévia da janela"))
        sample.add(self.window_sample)
        finish.add(sample)
        self.update_frame()
        self.row(finish, "windows", "view-restore-symbolic", "Arredondamento do sistema",
                 "Janelas, menu lateral, lançador, históricos e widgets",
                 self.saved_slider(radius, 0, 24, " px", lambda value: prefs.set_umbriel("appearance", "corner_radius", value)))
        self.row(finish, "windows", "view-restore-symbolic", "Espessura do contorno",
                 "Contorno compartilhado pelas janelas e superfícies do Nagara",
                 self.saved_slider(appearance.get("border_width", 1), 0, 6, " px",
                                   lambda value: prefs.set_umbriel("appearance", "border_width", value)))
        colors = box(True, 8)
        fixed = Gtk.ColorButton(title="Cor do contorno")
        fixed.get_accessible().set_name("Escolher cor do contorno")
        automatic = button("Do wallpaper", lambda: save_color(""))

        def sync_color():
            current = prefs.border_color()
            color = Gdk.RGBA()
            if current:
                color.parse(current)
            else:
                color = self.get_style_context().lookup_color("panel_accent")[1]
            fixed.set_rgba(color)
            automatic.set_sensitive(bool(current))

        def save_color(value):
            self.run_task(lambda: prefs.set_border_color(value), "Cor do contorno aplicada",
                          finished=lambda _result: (self.reload_style(), sync_color()),
                          failed=sync_color, changing=True)

        def choose_color(widget):
            color = widget.get_rgba()
            save_color("#" + "".join(f"{round(channel * 255):02x}"
                                     for channel in (color.red, color.green, color.blue)))

        self.sync_border_choice = sync_color
        fixed.connect("color-set", choose_color)
        colors.add(fixed)
        colors.add(automatic)
        sync_color()
        self.row(finish, "windows", "applications-graphics-symbolic", "Cor do contorno",
                 "Escolha uma cor fixa ou acompanhe o wallpaper", colors)
        self.row(finish, "windows", "image-filter-symbolic", "Sombra",
                 "Sombra projetada pelas janelas",
                 self.saved_switch(appearance.get("shadow", {}).get("enabled", True), "appearance.shadow", "enabled"))
        self.row(finish, "windows", "image-filter-symbolic", "Desfoque",
                 "Suaviza o que aparece atrás das superfícies com desfoque",
                 self.saved_switch(blur.get("enabled", True), "appearance.blur", "enabled"))
        self.row(finish, "windows", "image-filter-symbolic", "Raio do desfoque",
                 "Intensidade do desfoque no fundo",
                 self.saved_slider(blur.get("radius", 5), 0, 24, " px",
                                   lambda value: prefs.set_umbriel("appearance.blur", "radius", value)))
        group = self.section(page, "Layout")
        self.row(group, "windows", "view-grid-symbolic", "Espaçamento entre janelas",
                 "Distância usada no layout Scrolling",
                 self.saved_slider(gap, 0, 24, " px", lambda value: prefs.set_umbriel("layout", "gap", value)))
        self.window_bind_labels = {}
        for symbol, title, description, action in (
            ("view-sort-ascending-symbolic", "Scrolling e Stacking", "Alternar o layout do workspace atual",
             "workspace-set-layout toggle stacking scrolling"),
            ("view-fullscreen-symbolic", "Tela cheia", "Ocupar o monitor com o aplicativo atual",
             "window-toggle-fullscreen"),
        ):
            self.window_bind_labels[action] = label("", "shortcut")
            self.row(group, "windows", symbol, title, description, self.window_bind_labels[action])
        motion = self.section(page, "Movimento e foco")
        self.row(motion, "windows", "media-playback-start-symbolic", "Animações do Umbriel",
                 "Movimento, redimensionamento e transições de workspace",
                 self.saved_switch(animation, "animation", "enabled"))
        focus = config.get("input", {}).get("focus", {})
        self.row(motion, "windows", "input-mouse-symbolic", "Foco da janela",
                 "Escolha como o ponteiro muda a janela ativa",
                 self.saved_choice(focus.get("follows_mouse") or "off",
                                   (("off", "Ao clicar"), ("sloppy", "Ao passar o mouse"),
                                    ("always", "Seguir ponteiro")),
                                   lambda value: prefs.set_umbriel("input.focus", "follows_mouse", value)))

    def refresh_window_keys(self):
        bindings = prefs.shortcut_bindings()
        for action, control in self.window_bind_labels.items():
            match = next((chord for chord, value in bindings.items()
                          if (value if isinstance(value, str) else value.get("action")) == action), "")
            control.set_text(self.shortcut_text(match) if match else "Sem atalho")

    @staticmethod
    def sync_switch(widget, selected, handler):
        widget.handler_block(handler)
        try:
            widget.set_state(selected)
            widget.set_active(selected)
        finally:
            widget.handler_unblock(handler)

    def page_notifications(self, page):
        group = self.section(page, "Avisos na tela")
        self.quiet = Gtk.Switch(valign=Gtk.Align.CENTER)
        self.quiet_handler = self.quiet.connect("state-set", self.quiet_changed)
        self.row(group, "notifications", "notifications-disabled-symbolic", "Não perturbe",
                 "Silenciar avisos na tela enquanto o modo estiver ativo", self.quiet)
        self.row(group, "notifications", "alarm-symbolic", "Tempo na tela",
                 "Duração padrão de cada aviso", self.saved_slider(
                     prefs.notification_timeout(), 3, 30, " s", prefs.set_notification_timeout))
        self.row(group, "notifications", "find-location-symbolic", "Posição dos avisos",
                 "Onde as notificações aparecem",
                 self.saved_choice(prefs.mako_option("anchor", "top-center"),
                                   (("top-center", "Superior central"), ("top-right", "Superior direito"), ("top-left", "Superior esquerdo"),
                                    ("bottom-right", "Inferior direito"), ("bottom-left", "Inferior esquerdo")),
                                   lambda value: prefs.set_mako_option("anchor", value)))
        self.row(group, "notifications", "view-list-symbolic", "Avisos simultâneos",
                 "Quantidade máxima de notificações na tela",
                 self.saved_slider(prefs.mako_option("max-visible", 5), 1, 10, "",
                                   lambda value: prefs.set_mako_option("max-visible", value)))
        history = self.section(page, "Histórico")
        self.row(history, "notifications", "preferences-system-notifications-symbolic",
                 "Notificações recentes", "O mesmo histórico do sino na barra",
                 button("Abrir", lambda: self.launch(prefs.CONFIG / "waybar/notificacoes")))

    def quiet_changed(self, widget, selected):
        previous = widget.get_state()
        self.run_task(lambda: prefs.set_quiet(selected),
                      finished=lambda state: self.sync_switch(widget, state, self.quiet_handler),
                      failed=lambda: self.sync_switch(widget, previous, self.quiet_handler),
                      changing=True)
        return True

    def refresh_quiet(self):
        self.run_task(prefs.is_quiet,
                      finished=lambda state: self.sync_switch(self.quiet, state, self.quiet_handler))

    def page_audio(self, page):
        self.audio_stack = Gtk.Stack(transition_type=Gtk.StackTransitionType.SLIDE_LEFT_RIGHT,
                                    transition_duration=165, homogeneous=False)
        switcher = styled(Gtk.StackSwitcher(stack=self.audio_stack, halign=Gtk.Align.START), "settings-tabs")
        page.pack_start(switcher, False, False, 0)
        page.pack_start(self.audio_stack, False, False, 0)
        self.audio_app_page = box(spacing=13)
        self.audio_device_page = box(spacing=13)
        self.audio_stack.add_titled(self.audio_app_page, "apps", "Aplicativos")
        self.audio_stack.add_titled(self.audio_device_page, "devices", "Dispositivos")
        self.audio_controls = {}
        self.audio_defaults = {}
        self.audio_devices = {}
        for target, section, symbol, title, detail in (
            (OUTPUT, "Saída", "audio-speakers-symbolic", "Volume dos alto-falantes",
             "Dispositivo de saída padrão do PipeWire"),
            (MICROPHONE, "Entrada", "audio-input-microphone-symbolic", "Ganho do microfone",
             "Dispositivo de entrada padrão do PipeWire"),
        ):
            group = self.section(self.audio_device_page, section)
            kind = "sink" if target == OUTPUT else "source"
            device_combo = styled(Gtk.ComboBoxText(), "settings-combo")
            device_combo.set_size_request(170, -1)
            for renderer in device_combo.get_cells():
                renderer.set_property("ellipsize", Pango.EllipsizeMode.END)
                renderer.set_property("width-chars", 18)
                renderer.set_property("max-width-chars", 22)
            device_combo.get_accessible().set_name(f"Dispositivo de {section.lower()}")
            apply_device = button("Aplicar", lambda key=kind: self.choose_audio_device(key))
            apply_device.set_sensitive(False)
            device_combo.connect("changed", lambda widget, key=kind, apply=apply_device:
                                 apply.set_sensitive(bool(widget.get_active_id())
                                                     and widget.get_active_id() != self.audio_defaults.get(key)))
            self.audio_devices[kind] = (device_combo, apply_device)
            select = box(True, 8)
            select.add(device_combo)
            select.add(apply_device)
            self.row(group, "audio", symbol, f"Dispositivo de {section.lower()}",
                     "Dispositivo padrão do sistema", select)
            controls = box(True, 8, valign=Gtk.Align.CENTER)
            slider, sync = self.slider(0, 0, 100, "%",
                                       lambda value, node=target: self.set_audio(node, value))
            controls.add(slider)
            self.row(group, "audio", symbol, title, detail, controls)
            mute = button("Silenciar", lambda node=target: self.toggle_audio(node))
            self.row(group, "audio", symbol, f"Silenciar {section.lower()}", "", mute)
            self.audio_controls[target] = (sync, mute)
        heading = box(True, 8)
        heading.pack_start(label("Aplicativos em reprodução", "section-title"), True, True, 0)
        heading.add(button("Atualizar", self.refresh_audio, symbol="view-refresh-symbolic"))
        self.audio_app_page.pack_start(heading, False, False, 0)
        self.audio_streams = styled(box(spacing=9), "audio-apps")
        self.audio_app_page.pack_start(self.audio_streams, False, False, 0)
        self.search_items.append(("audio", "Áudio por aplicativo", "rotear saída volume mixer spotify discord", heading))
        self.row(self.section(self.audio_device_page, "Mixer"), "audio", "preferences-system-symbolic", "Mixer completo",
                 "Perfis de hardware, canais e aplicativos em gravação",
                 button("Abrir", lambda: self.launch("pavucontrol")))

    def render_audio_devices(self, snapshot):
        sinks, sources, sink, source, streams = snapshot
        for kind, devices, active in (("sink", sinks, sink), ("source", sources, source)):
            combo, apply = self.audio_devices[kind]
            apply.set_sensitive(False)
            combo.remove_all()
            for device in devices:
                name = device["name"]
                if name == "sunshine_game" and name != active:
                    continue
                combo.append(name, device["description"])
            self.audio_defaults[kind] = active
            combo.set_active_id(active)
            combo.set_sensitive(bool(devices))
        for child in self.audio_streams.get_children():
            child.destroy()
        apps = {}
        for stream in streams:
            app = prefs.audio_app(stream)
            if app:
                apps.setdefault(app, []).append(stream)
        for app, playing in sorted(apps.items(), key=lambda item: item[0][1].casefold()):
            self.audio_app_card(app, playing, sinks)
        if not apps:
            empty = styled(box(), "settings-card")
            empty.add(styled(label("Abra um aplicativo e reproduza algum áudio para escolher a saída.",
                                   "setting-detail"), "setting-row"))
            self.audio_streams.add(empty)
        self.audio_streams.show_all()

    def audio_app_card(self, app, streams, sinks):
        _, name = app
        card = styled(box(), "settings-card")
        self.audio_streams.add(card)
        candidates = prefs.output_choices(app, sinks)
        route = styled(Gtk.ComboBoxText(), "settings-combo")
        route.get_accessible().set_name(f"Saída de {name}")
        for renderer in route.get_cells():
            renderer.set_property("ellipsize", Pango.EllipsizeMode.END)
            renderer.set_property("width-chars", 18)
            renderer.set_property("max-width-chars", 24)
        current = {item["sink"] for item in streams}
        active_id = next((device["name"] for device in candidates if current == {device["index"]}), None)
        if not active_id:
            route.append("", "Saídas diferentes" if len(current) > 1 else "Escolher saída")
        for device in candidates:
            route.append(device["name"], device["description"])
        route.set_active_id(active_id or "")
        apply = button("Mover", lambda: self.move_app(app, route.get_active_id()), "action")
        apply.set_sensitive(False)
        route.connect("changed", lambda combo: apply.set_sensitive(
            bool(combo.get_active_id()) and combo.get_active_id() != active_id))
        controls = box(True, 8)
        controls.add(route)
        controls.add(apply)
        self.row(card, "audio", "audio-headphones-symbolic", name, "Saída de áudio", controls)
        self.search_items.pop()
        for stream in streams:
            if not stream.get("volume"):
                continue
            properties = stream["properties"]
            index = stream["index"]
            serial = properties.get("object.serial")
            values = [float(channel["value_percent"].rstrip("%")) for channel in stream["volume"].values()]
            controls = box(True, 8)
            level = round(max(values))
            volume, _sync = self.slider(level, 0, max(100, level), "%",
                                       lambda value, i=index, sid=serial: self.apply_stream(i, sid, "volume", f"{value}%"))
            controls.add(volume)
            muted = bool(stream["mute"])
            controls.add(button("Reativar" if muted else "Silenciar",
                                lambda i=index, sid=serial, m=muted: self.apply_stream(i, sid, "mute", "0" if m else "1")))
            title = "Volume" if len(streams) == 1 else properties.get("media.name", "Volume do fluxo")
            self.row(card, "audio", "audio-volume-medium-symbolic", title, "", controls)
            self.search_items.pop()

    def move_app(self, app, device):
        self.run_task(lambda: prefs.move_application(app, device), "Saída do aplicativo atualizada",
                      changing=True, finished=lambda _result: self.refresh_audio(), failed=self.refresh_audio)

    def choose_audio_device(self, kind):
        combo, _apply = self.audio_devices[kind]
        device = combo.get_active_id()
        if device and device != self.audio_defaults.get(kind):
            self.run_task(lambda: prefs.run("pactl", f"set-default-{kind}", device), "Dispositivo padrão atualizado",
                          changing=True, finished=lambda _result: self.refresh_audio(), failed=self.refresh_audio)

    def apply_stream(self, index, serial, operation, value):
        self.run_task(lambda: prefs.change_audio_stream(index, serial, operation, value), "Áudio atualizado",
                      changing=True, finished=lambda _result: self.refresh_audio(), failed=self.refresh_audio)

    def sync_audio(self, target, state):
        value, muted = state
        sync, mute = self.audio_controls[target]
        sync(value)
        mute.set_label("Reativar" if muted else "Silenciar")

    def refresh_audio(self):
        self.run_task(prefs.audio_snapshot, finished=self.render_audio_devices)
        for target in self.audio_controls:
            self.run_task(lambda node=target: prefs.audio_level(node),
                          finished=lambda state, node=target: self.sync_audio(node, state))

    def set_audio(self, target, value):
        def apply():
            prefs.run("wpctl", "set-volume", "-l", "1", target, f"{value}%")
            return prefs.audio_level(target)
        self.run_task(apply, finished=lambda state: self.sync_audio(target, state), changing=True)

    def toggle_audio(self, target):
        def apply():
            prefs.run("wpctl", "set-mute", target, "toggle")
            return prefs.audio_level(target)
        self.run_task(apply, finished=lambda state: self.sync_audio(target, state), changing=True)

    def page_media(self, page):
        self.spotify = styled(SpotifyCard(art_size=76), "settings-card")
        page.pack_start(self.spotify, False, False, 0)
        group = self.section(page, "Reprodutor")
        self.row(group, "media", "audio-x-generic-symbolic", "Spotify", "Abrir o aplicativo de música",
                 button("Abrir", lambda: self.launch("gtk-launch", "spotify-launcher")))

    def update_media(self):
        if self.stack.get_visible_child_name() == "media":
            self.spotify.update()
        return GLib.SOURCE_CONTINUE

    def page_capture(self, page):
        group = self.section(page, "Shotori")
        self.capture_keys = {}
        for symbol, title, description, key in (
            ("document-edit-symbolic", "Editor de captura", "Selecionar, desenhar e anotar", "editor"),
            ("video-display-symbolic", "Monitor em foco", "Copiar direto para a área de transferência", "monitor"),
            ("view-dual-symbolic", "Todos os monitores", "Copiar em uma única imagem", "all"),
            ("edit-select-all-symbolic", "Copiar texto da imagem", "OCR dentro da seleção", "Ctrl + O"),
            ("document-save-symbolic", "Salvar manualmente", "Salvar a partir do editor", "Ctrl + S"),
        ):
            control = label(key if key.startswith("Ctrl") else "", "shortcut")
            self.capture_keys[key] = control
            self.row(group, "capture", symbol, title, description, control)
        tools = self.section(page, "Ferramentas")
        self.row(tools, "capture", "camera-photo-symbolic", "Capturar agora", "",
                 button("Abrir editor", lambda: self.launch(prefs.CONFIG / "shotori/umbriel-capture")))
        self.row(tools, "capture", "folder-pictures-symbolic", "Pasta de capturas",
                 "~/Pictures/Screenshots", button("Abrir", lambda: self.launch(
                     "xdg-open", prefs.HOME / "Pictures/Screenshots")))
        self.row(tools, "capture", "preferences-system-symbolic", "Opções do Shotori",
                 "Ferramentas do editor, exportação e OCR", button("Abrir", lambda: self.launch(
                     prefs.HOME / ".local/bin/shotori", "settings")))
        self.row(tools, "capture", "edit-paste-symbolic", "Área de transferência",
                 "Consultar textos e imagens copiados", button("Abrir", lambda: self.launch(
                     *command("clipboard"))))

    def refresh_capture_keys(self):
        matches = {"editor": [], "monitor": [], "all": []}
        for chord, value in prefs.shortcut_bindings().items():
            action = value if isinstance(value, str) else value.get("action", "")
            if action.endswith("/umbriel-capture"):
                matches["editor"].append(chord)
            elif "/umbriel-capture full --screen" in action:
                matches["monitor"].append(chord)
            elif "/shotori full --full" in action:
                matches["all"].append(chord)
        for key, chords in matches.items():
            preferred = {"editor": "Mod+Shift+S", "monitor": "submap[shotori-monitor],Mod+S", "all": ""}[key]
            display = preferred if preferred in chords else next(
                (chord for chord in chords if chord.startswith("submap[")), next(iter(chords), ""))
            self.capture_keys[key].set_text(self.shortcut_text(display) if display else "Sem atalho")

    def page_displays(self, page):
        group = self.section(page, "Disposição das telas")
        instructions = label("Arraste os monitores como estão na sua mesa", "setting-detail")
        instructions.set_margin_start(14)
        instructions.set_margin_top(11)
        group.add(instructions)
        self.monitor_map = styled(MonitorLayout(self.sync_monitor), "monitor-map")
        group.add(self.monitor_map)
        self.monitor_before = {}
        controls = styled(box(True, 10), "setting-row")
        self.monitor_select = styled(Gtk.ComboBoxText(), "settings-combo")
        self.monitor_select.connect("changed", self.select_monitor)
        self.monitor_select.get_accessible().set_name("Selecionar monitor")
        controls.pack_start(self.monitor_select, True, True, 0)
        self.monitor_coordinates = []
        for axis in ("X", "Y"):
            controls.add(label(axis, "setting-value"))
            control = Gtk.SpinButton.new_with_range(-32768, 32767, 1)
            control.set_width_chars(6)
            control.set_numeric(True)
            control.connect("value-changed", self.position_monitor)
            control.get_accessible().set_name(f"Posição {axis} do monitor")
            controls.add(control)
            self.monitor_coordinates.append(control)
        group.add(controls)
        actions = styled(box(True, 8), "setting-row")
        actions.add(button("Recarregar", self.refresh_displays, symbol="view-refresh-symbolic"))
        self.monitor_status = label("", "setting-detail")
        self.monitor_status.set_line_wrap(True)
        self.monitor_status.set_ellipsize(Pango.EllipsizeMode.NONE)
        actions.pack_start(self.monitor_status, True, True, 0)
        self.monitor_reset = button("Desfazer", self.reset_monitors)
        actions.add(self.monitor_reset)
        self.monitor_apply = button("Aplicar", self.apply_displays, "primary")
        actions.add(self.monitor_apply)
        group.add(actions)
        self.monitor_info = self.section(page, "Monitores ativos")
        self.search_items.append(("displays", "Disposição das telas",
                                  "arrastar monitores resolução posição monitor tela", group))
        self.sync_monitor()

    def refresh_displays(self):
        baseline = self.monitor_map.positions.copy()
        self.run_task(prefs.connected_outputs, finished=lambda outputs:
                      self.fill_monitors(outputs) if baseline == self.monitor_map.positions else None)

    def fill_monitors(self, outputs):
        self.monitor_before = prefs.output_positions(outputs)
        self.monitor_map.load(outputs, self.monitor_map.selected)
        self.monitor_select.remove_all()
        for name, output in outputs.items():
            model = output.get("model")
            caption = f"{model} · {name}" if model and model != name else name
            self.monitor_select.append(name, caption)
        self.sync_monitor()
        for child in self.monitor_info.get_children():
            child.destroy()
        for name, output in outputs.items():
            size = output["logical_size"]
            model = output.get("model") or name
            mode = next((mode for mode in output.get("modes", []) if mode.get("current")), {})
            refresh = mode.get("refresh_mhz")
            maker = output.get("make")
            detail = f"{maker} · {name}" if maker and maker != "headless" else name
            detail += f"  ·  Escala {output['scale']:g}×"
            if isinstance(refresh, (float, int)) and refresh:
                detail += f"  ·  {refresh / 1000:g} Hz"
            row = self.row(self.monitor_info, "displays", "video-display-symbolic", model,
                           detail, label(f'{size["width"]} × {size["height"]}', "shortcut"))
            self.search_items.pop()
            row.show_all()

    def sync_monitor(self):
        selected = self.monitor_map.selected
        self.monitor_select.set_active_id(selected)
        for control, value in zip(self.monitor_coordinates, self.monitor_map.positions.get(selected, (0, 0))):
            control.set_sensitive(selected is not None)
            control.handler_block_by_func(self.position_monitor)
            control.set_value(value)
            control.handler_unblock_by_func(self.position_monitor)
        pending = self.monitor_map.positions != self.monitor_before
        self.monitor_reset.set_sensitive(pending)
        try:
            prefs.check_layout(self.monitor_map.outputs, self.monitor_map.positions)
            warning = ""
        except RuntimeError as error:
            warning = str(error)
        self.monitor_apply.set_sensitive(pending and not warning)
        self.monitor_status.set_text(warning or ("Posições alteradas" if pending else ""))

    def select_monitor(self, control):
        name = control.get_active_id()
        if name and name != self.monitor_map.selected:
            self.monitor_map.selected = name
            self.monitor_map.queue_draw()
            self.sync_monitor()

    def position_monitor(self, _control):
        name = self.monitor_map.selected
        if name:
            self.monitor_map.positions[name] = tuple(control.get_value_as_int()
                                                     for control in self.monitor_coordinates)
            self.monitor_map.queue_draw()
            self.sync_monitor()

    def reset_monitors(self):
        self.monitor_map.positions = self.monitor_before.copy()
        self.monitor_map.queue_draw()
        self.sync_monitor()

    def apply_displays(self):
        before = self.monitor_before.copy()
        positions = self.monitor_map.positions.copy()
        self.run_task(lambda: prefs.save_outputs(before, positions), "Posições salvas",
                      finished=lambda _result: GLib.timeout_add(500, self.reload_monitor_positions),
                      changing=True)

    def reload_monitor_positions(self):
        self.refresh_displays()
        return GLib.SOURCE_REMOVE

    def page_shortcuts(self, page):
        keyboard = prefs.window_options().get("input", {}).get("keyboard", {})
        group = self.section(page, "Repetição do teclado")
        for key, title, detail, default, low, high, units in (
            ("repeat_rate", "Velocidade de repetição", "Pressionamentos por segundo", 25, 0, 100, "/s"),
            ("repeat_delay", "Espera inicial", "Tempo até a primeira repetição", 600, 150, 1000, " ms"),
        ):
            self.row(group, "shortcuts", "input-keyboard-symbolic", title, detail,
                     self.saved_slider(keyboard.get(key, default), low, high, units,
                                       lambda value, option=key: prefs.set_umbriel("input.keyboard", option, value)))
        heading = box(True, 8)
        heading.pack_start(label("Atalhos do sistema", "section-title"), True, True, 0)
        self.shortcut_filter = styled(Gtk.SearchEntry(placeholder_text="Filtrar atalhos"), "settings-search")
        self.shortcut_filter.set_width_chars(15)
        self.shortcut_filter.connect("search-changed", lambda _entry: self.render_shortcuts())
        heading.add(self.shortcut_filter)
        heading.add(button("Novo atalho", lambda: self.edit_shortcut(), "primary", "list-add-symbolic"))
        page.add(heading)
        self.shortcut_items = styled(box(), "settings-card")
        page.pack_start(self.shortcut_items, False, False, 0)
        self.search_items.append(("shortcuts", "Atalhos do sistema",
                                  "teclado combinações atalhos super tecla adicionar", heading))
        self.bindings = {}

    @staticmethod
    def shortcut_text(chord):
        if chord.startswith("submap[shotori-monitor],"):
            chord = chord.rsplit(",", 1)[1].replace("Mod+", "Mod+Caps+", 1)
        return chord.replace("Mod+", "Super+").replace("+", " + ")

    @staticmethod
    def shortcut_title(value):
        action = value if isinstance(value, str) else value.get("action", "")
        if action in SHORTCUT_ACTIONS:
            return SHORTCUT_ACTIONS[action]
        for needle, title in (
            ("umbriel-capture full", "Capturar monitor em foco"),
            ("umbriel-capture", "Abrir editor de capturas"),
            ("shotori full", "Capturar todos os monitores"),
            ("nagara-panel/panel.py", "Menu lateral"),
            ("eos-theme wallpaper", "Trocar wallpaper"),
            ("eos-theme choose", "Escolher paleta"),
            ("eos-desktop clipboard", "Área de transferência"),
            ("workspace-set-layout", "Alternar Scrolling e Stacking"),
            ("toggle-float", "Alternar janela flutuante"),
            ("desktop half-width", "Reduzir janela à metade da largura"),
            ("pan-stacking", "Rolar janelas no Stacking"),
            ("cycle-app", "Alternar janelas do mesmo aplicativo"),
            ("zen-browser", "Abrir Zen Browser"),
            ("nautilus", "Abrir arquivos"),
            ("kitty", "Abrir terminal"),
            ("fuzzel", "Abrir lançador"),
            ("pavucontrol", "Abrir mixer de áudio"),
            ("wpctl set-volume", "Ajustar volume"),
            ("mic-toggle", "Silenciar microfone"),
            ("eos-desktop lock", "Bloquear sessão"),
            ("workspace-switch", "Ir para o workspace"),
            ("window-move-to-workspace", "Mover janela para o workspace"),
            ("column-move-to-workspace", "Mover coluna para o workspace"),
        ):
            if needle in action:
                return title
        return action.replace("-", " ").capitalize()

    def refresh_shortcuts(self):
        self.bindings = prefs.shortcut_bindings()
        self.render_shortcuts()

    def render_shortcuts(self):
        for child in self.shortcut_items.get_children():
            child.destroy()
        query = folded(self.shortcut_filter.get_text())
        for chord, action in sorted(self.bindings.items(), key=lambda item: (self.shortcut_title(item[1]), item[0])):
            if isinstance(action, dict) and str(action.get("action", "")).startswith("submap "):
                continue
            title = self.shortcut_title(action)
            keys = self.shortcut_text(chord)
            description = action if isinstance(action, str) else action.get("action", "")
            if query and not all(word in folded(f"{title} {keys} {chord} {description}")
                                 for word in query.split()):
                continue
            control = box(True, 9)
            control.add(label(keys, "shortcut"))
            control.add(button("Alterar", lambda key=chord: self.edit_shortcut(key)))
            control.add(button("Apagar", lambda key=chord: self.delete_shortcut(key)))
            row = self.row(self.shortcut_items, "shortcuts", "input-keyboard-symbolic", title, "", control)
            row.set_tooltip_text(description)
            self.search_items.pop()
        if not self.shortcut_items.get_children():
            empty = styled(label("Nenhum atalho encontrado.", "setting-detail"), "setting-row")
            self.shortcut_items.add(empty)
        self.shortcut_items.show_all()

    def edit_shortcut(self, chord=None):
        dialog = Gtk.Dialog(title="Alterar atalho" if chord else "Novo atalho",
                            transient_for=self, modal=True, use_header_bar=True)
        dialog.set_default_size(405, -1)
        dialog.add_button("Cancelar", Gtk.ResponseType.CANCEL)
        confirm = dialog.add_button("Salvar", Gtk.ResponseType.OK)
        confirm.get_style_context().add_class("suggested-action")
        dialog.set_default_response(Gtk.ResponseType.OK)
        content = dialog.get_content_area()
        content.set_spacing(10)
        content.set_border_width(16)
        expected = self.bindings.get(chord)
        actions = Gtk.ComboBoxText()
        if chord is None:
            for action, title in SHORTCUT_ACTIONS.items():
                actions.append(action, title)
            actions.set_active(0)
            content.add(actions)
        else:
            content.add(label(self.shortcut_title(expected), "section-title"))
        combination = Gtk.Entry(placeholder_text="Ex. Super+Alt+J", activates_default=True)
        if chord:
            combination.set_text(chord.rsplit(",", 1)[-1].replace("Mod+", "Super+"))
        combination.get_accessible().set_name("Combinação de teclas")
        content.add(combination)
        hint = ("Com Super e Caps pressionados, use a combinação abaixo."
                if chord and chord.startswith("submap[shotori-monitor],")
                else "Digite as teclas separadas por +.")
        detail = Gtk.Label(label=hint, xalign=0, wrap=True, max_width_chars=42)
        content.add(detail)
        dialog.show_all()
        combination.grab_focus()
        response = dialog.run()
        keys = combination.get_text()
        new_action = actions.get_active_id()
        dialog.destroy()
        if response == Gtk.ResponseType.OK:
            self.run_task(lambda: prefs.save_shortcut(chord, keys, new_action, expected),
                          "Atalho salvo", changing=True, finished=lambda _result: self.refresh_shortcuts())

    def delete_shortcut(self, chord):
        expected = self.bindings[chord]
        dialog = Gtk.MessageDialog(
            transient_for=self, modal=True, message_type=Gtk.MessageType.QUESTION,
            text=f"Apagar o atalho {self.shortcut_text(chord)}?",
            secondary_text=self.shortcut_title(expected),
        )
        dialog.add_button("Cancelar", Gtk.ResponseType.CANCEL)
        remove = dialog.add_button("Apagar", Gtk.ResponseType.OK)
        remove.get_style_context().add_class("destructive-action")
        dialog.set_default_response(Gtk.ResponseType.CANCEL)
        response = dialog.run()
        dialog.destroy()
        if response == Gtk.ResponseType.OK:
            self.run_task(lambda: prefs.delete_shortcut(chord, expected),
                          "Atalho apagado", changing=True, finished=lambda _result: self.refresh_shortcuts())

    def page_bluetooth(self, page):
        self.bluetooth = BluetoothPage(self)
        page.pack_start(self.bluetooth, False, False, 0)
        self.search_items.append(("bluetooth", "Dispositivos Bluetooth", "parear controle headset fone bateria",
                                  self.bluetooth))
        self.bluetooth_audio = self.bluetooth.audio
        self.search_items.append(("bluetooth", "Adaptador e visibilidade", "visível descobrir bluetooth",
                                  self.bluetooth.adapter_options))

    def refresh_bluetooth_audio(self):
        automatic = "bluetooth.autoswitch-to-headset-profile"
        profile = "bluetooth.profile-preference"

        def read():
            return prefs.wireplumber_setting(automatic), prefs.wireplumber_setting(profile)

        def render(state):
            if self.bluetooth_audio.get_children():
                return
            enabled, preference = state
            self.row(self.bluetooth_audio, "bluetooth", "audio-input-microphone-symbolic", "Microfone automático",
                     "Alternar para o perfil com microfone ao iniciar uma gravação",
                     self.setting_switch(enabled, lambda value: prefs.set_wireplumber_setting(automatic, value)))
            self.row(self.bluetooth_audio, "bluetooth", "audio-headphones-symbolic", "Preferência de áudio",
                     "Escolha o perfil quando houver mais de um codec disponível",
                     self.saved_choice(preference, (("quality", "Qualidade"), ("latency", "Menor latência")),
                                       lambda value: prefs.set_wireplumber_setting(profile, value)))
            self.bluetooth_audio.show_all()

        self.run_task(read, finished=render)

    def page_network(self, page):
        group = self.section(page, "Conectividade")
        self.wifi = Gtk.Switch(valign=Gtk.Align.CENTER, sensitive=False)
        self.wifi.get_accessible().set_name("Wi-Fi")
        self.wifi_handler = self.wifi.connect("state-set", self.toggle_wifi)
        self.row(group, "network", "network-wireless-symbolic", "Wi-Fi", "Rádio sem fio do NetworkManager", self.wifi)
        self.row(group, "network", "network-wired-symbolic", "Perfis de rede",
                 "Wi-Fi, rede cabeada, VPN e DNS",
                 button("Gerenciar", lambda: self.launch("nm-connection-editor")))
        self.row(group, "network", "bluetooth-symbolic", "Bluetooth",
                 "Parear e gerenciar dispositivos",
                 button("Abrir", lambda: self.navigate("bluetooth")))

    def refresh_network(self):
        def render(state):
            self.sync_switch(self.wifi, state == "enabled", self.wifi_handler)
            self.wifi.set_sensitive(state in ("enabled", "disabled"))
        self.run_task(lambda: prefs.run("nmcli", "-t", "radio", "wifi"), finished=render)

    def toggle_wifi(self, widget, selected):
        previous = widget.get_state()
        self.run_task(lambda: prefs.run("nmcli", "radio", "wifi", "on" if selected else "off"),
                      finished=lambda _result: self.refresh_network(),
                      failed=lambda: self.sync_switch(widget, previous, self.wifi_handler),
                      changing=True)
        return True

    def page_system(self, page):
        performance = self.section(page, "Desempenho")
        self.metrics = styled(SystemCard(), "system-metrics")
        performance.add(self.metrics)
        self.search_items.append(("system", "Desempenho", "cpu ram temperatura gpu", self.metrics))
        group = self.section(page, "Sessão")
        self.row(group, "system", "view-grid-symbolic", "Menu lateral",
                 "Calendário, atalhos, mídia e controles rápidos",
                 button("Abrir", lambda: self.launch(*command("panel"))))

    def update_system(self):
        if self.stack.get_visible_child_name() == "system":
            self.metrics.update()
        return GLib.SOURCE_CONTINUE


def main():
    GLib.set_prgname(APP_ID)
    app = Gtk.Application(application_id=APP_ID)
    app.connect("activate", activate)
    return app.run(None)


def activate(app):
    window = next(iter(app.get_windows()), None)
    if window is None:
        window = Settings(app, "appearance")
        window.show_all()
    window.present()


if __name__ == "__main__":
    raise SystemExit(main())
