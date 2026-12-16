#!/usr/bin/python
"""A floating Nagara widget whose artwork is made of ASCII glyphs."""

import argparse
from pathlib import Path
import re
import secrets
import subprocess
import sys
from threading import Thread

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
gi.require_version("GioUnix", "2.0")
gi.require_foreign("cairo")
from gi.repository import Gdk, GdkPixbuf, Gio, GioUnix, GLib, Gtk, Pango

import backend as service

DIRECTORY = Path(__file__).resolve().parent
sys.path.insert(0, str(DIRECTORY.parent / "nagara-panel"))
from theme import PALETTE, WINDOW_CONFIG, WINDOW_COLORS, load_style


def styled(widget, name):
    widget.get_style_context().add_class(name)
    return widget


def caption(string, name):
    return styled(Gtk.Label(label=string, xalign=0, ellipsize=Pango.EllipsizeMode.END), name)


def pixbuf_from_bytes(data):
    content = GLib.Bytes.new(data)
    return GdkPixbuf.Pixbuf.new_from_stream(Gio.MemoryInputStream.new_from_bytes(content), None)


def pixbuf(image):
    return pixbuf_from_bytes(service.encode_image(image))


def desktop_icon(info):
    raw_icon = info.get_icon()
    icon = raw_icon.to_string() if raw_icon else ""
    if isinstance(raw_icon, Gio.ThemedIcon):
        icon = raw_icon.get_names()[0]
    elif isinstance(raw_icon, Gio.FileIcon):
        icon = raw_icon.get_file().get_path() or ""
    if re.search(r"[\x00-\x1f]", icon):
        icon = ""
    return icon


def catalog():
    games = service.steam_games()
    by_name = {application.name.casefold(): application for application in games.values()}
    used_games = set()
    applications = []
    for info in Gio.AppInfo.get_all():
        if not info.should_show():
            continue
        name = info.get_display_name()
        icon = desktop_icon(info)
        command = info.get_commandline() or ""
        match = re.search(r"(?:steam_icon_|steam://rungameid/|steam://run/)(\d+)", icon + " " + command)
        game = games.get(match[1]) if match else by_name.get(name.casefold())
        appid = match[1] if match else game.steam if game else ""
        folder = (info.get_string("Path") or "") if isinstance(info, Gio.DesktopAppInfo) else ""
        if appid:
            used_games.add(appid)
        applications.append(service.Application(
            name, icon, appid, folder or (game.folder if game else ""), info.get_id() or "",
        ))
    applications.extend(game for key, game in games.items() if key not in used_games)
    return sorted(applications, key=lambda item: item.name.casefold())


def pick_application():
    apps = catalog()
    lines = [" ".join(item.name.split()) + ("\0icon\x1f" + item.icon if item.icon else "") for item in apps]
    choice = subprocess.run(("fuzzel", "--dmenu", "--index", "--prompt", "Aplicativo › ",
                             "--cache", "/dev/null"), input="\n".join(lines) + "\n",
                            text=True, capture_output=True, timeout=180)
    selected = choice.stdout.strip()
    if choice.returncode == 0 and selected.isdecimal() and int(selected) < len(apps):
        return apps[int(selected)]
    return None


class ArtView(Gtk.DrawingArea):
    REST_INSET = 7
    HOVER_INSET = 6

    def __init__(self):
        super().__init__(height_request=92)
        self.source = None
        self.picture = None
        self.motion = 0.0
        self.timer = 0
        self.resize_timer = 0
        self.rendering = False
        self.revision = 0
        self.previous_size = (0, 0)
        self.ascii_enabled = True
        self.disposed = False
        self.connect("size-allocate", self.resized)
        self.connect("notify::scale-factor", lambda *_: self.schedule_render() if self.ascii_enabled else None)
        self.connect("draw", self.draw_art)
        self.connect("destroy", self.dispose)
        self.get_accessible().set_name("Arte da Janelinha")

    def dispose(self, _widget):
        self.disposed = True
        if self.resize_timer:
            GLib.source_remove(self.resize_timer)
        if self.timer:
            self.remove_tick_callback(self.timer)

    def resized(self, _widget, allocation):
        size = allocation.width, allocation.height
        if size != self.previous_size:
            self.previous_size = size
            if self.ascii_enabled or self.picture is None:
                self.schedule_render()

    def set_source(self, image, ascii_enabled):
        self.source = image
        self.ascii_enabled = ascii_enabled
        self.schedule_render()

    def schedule_render(self):
        if self.source is None:
            return
        self.revision += 1
        if self.resize_timer:
            GLib.source_remove(self.resize_timer)
        self.resize_timer = GLib.timeout_add(45, self.render)

    def render(self):
        self.resize_timer = 0
        if self.rendering or not min(self.previous_size) or self.disposed:
            return GLib.SOURCE_REMOVE
        image = self.source
        ascii_enabled = self.ascii_enabled
        scale_factor = self.get_scale_factor()
        width, height = self.previous_size
        revision = self.revision
        self.rendering = True

        def deliver(payload):
            self.rendering = False
            if self.disposed:
                return GLib.SOURCE_REMOVE
            if revision != self.revision:
                if not self.resize_timer:
                    self.render()
                return GLib.SOURCE_REMOVE
            if payload is not None:
                self.picture = pixbuf_from_bytes(payload)
                self.queue_draw()
            return GLib.SOURCE_REMOVE

        def work():
            try:
                if ascii_enabled:
                    inset = self.HOVER_INSET * 2
                    image_to_show = service.ascii_art(image, width - inset, height - inset, scale_factor)
                else:
                    image_to_show = image
                result = service.encode_image(image_to_show)
            except (OSError, ValueError, RuntimeError):
                result = None
            GLib.idle_add(deliver, result)

        Thread(target=work, daemon=True).start()
        return GLib.SOURCE_REMOVE

    def set_hovered(self, hovered):
        target = float(hovered)
        if self.timer:
            self.remove_tick_callback(self.timer)
            self.timer = 0
        if self.motion == target:
            return
        if self.picture is None or not self.get_settings().get_property("gtk-enable-animations"):
            self.motion = target
            self.queue_draw()
            return

        initial = self.motion
        start = None

        def step(_widget, clock):
            nonlocal start
            now = clock.get_frame_time()
            if start is None:
                start = now
            fraction = min(1.0, (now - start) / 160_000)
            eased = fraction * fraction * (3 - 2 * fraction)
            self.motion = initial + (target - initial) * eased
            self.queue_draw()
            if fraction >= 1:
                self.timer = 0
                return GLib.SOURCE_REMOVE
            return GLib.SOURCE_CONTINUE

        self.timer = self.add_tick_callback(step)

    def draw_art(self, _widget, context):
        if self.picture is None:
            return False
        w, h = self.get_allocated_width(), self.get_allocated_height()
        width, height = self.picture.get_width(), self.picture.get_height()
        inset = self.REST_INSET + (self.HOVER_INSET - self.REST_INSET) * self.motion
        available_width, available_height = w - 2 * inset, h - 2 * inset
        scale = min(available_width / width, available_height / height)
        if scale <= 0:
            return False
        context.save()
        context.rectangle(inset, inset, available_width, available_height)
        context.clip()
        context.translate(w / 2, h / 2)
        context.scale(scale, scale)
        Gdk.cairo_set_source_pixbuf(context, self.picture, -width / 2, -height / 2)
        context.paint()
        context.restore()
        return False


class Card(Gtk.ApplicationWindow):
    def __init__(self, application, card_id, record):
        super().__init__(application=application, title="Janelinha")
        self.card_id = card_id
        self.spec = service.Application(**record["application"]) if record and record.get("application") else None
        self.ascii_enabled = record.get("ascii", True) if record else True
        self.fixed = bool(record)
        self.source = None
        self.busy = False
        self.closed = False
        self.hovered = False
        self.press = None
        self.status_timer = 0
        self.set_name("nagara-ascii-widget")
        self.set_default_size(334, 214)
        self.set_size_request(186, 130)
        self.set_decorated(False)
        self.set_visual(self.get_screen().get_rgba_visual())
        self.connect("destroy", self.shutdown)
        self.connect("key-press-event", self.context_key)
        self.css = Gtk.CssProvider()
        self.reload_style()
        Gtk.StyleContext.add_provider_for_screen(self.get_screen(), self.css, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)
        self.style_monitors = []
        for path in (PALETTE, WINDOW_CONFIG.resolve(), WINDOW_COLORS):
            monitor = Gio.File.new_for_path(str(path.parent)).monitor_directory(
                Gio.FileMonitorFlags.WATCH_MOVES, None)
            monitor.connect("changed", self.palette_changed, path.name)
            self.style_monitors.append(monitor)

        self.pointer = Gtk.EventControllerMotion.new(self)
        self.pointer.set_propagation_phase(Gtk.PropagationPhase.CAPTURE)
        self.pointer.connect("enter", lambda _controller, _x, _y: self.hover_pin(True))
        self.pointer.connect("leave", lambda _controller: self.hover_pin(False))
        area = Gtk.Overlay()
        self.add(area)
        self.art = ArtView()
        self.art.add_events(Gdk.EventMask.BUTTON_PRESS_MASK | Gdk.EventMask.BUTTON_RELEASE_MASK
                          | Gdk.EventMask.POINTER_MOTION_MASK)
        self.art.connect("button-press-event", self.touch_art)
        self.art.connect("button-release-event", self.release_art)
        self.art.connect("motion-notify-event", self.drag_art)
        area.add(self.art)
        self.placeholder = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6,
                                   halign=Gtk.Align.CENTER, valign=Gtk.Align.CENTER)
        self.placeholder.set_no_show_all(True)
        for label, action in (("Escolher aplicativo", self.choose_application),
                              ("Escolher foto", self.choose_photo)):
            button = styled(Gtk.Button(label=label), "widget-action")
            button.connect("clicked", lambda _button, callback=action: callback())
            self.placeholder.add(button)
            button.show()
        area.add_overlay(self.placeholder)

        self.status = caption("", "widget-status")
        self.status.set_halign(Gtk.Align.CENTER)
        self.status.set_valign(Gtk.Align.END)
        self.status.set_margin_bottom(10)
        self.status.set_max_width_chars(30)
        self.status.set_no_show_all(True)
        area.add_overlay(self.status)
        area.set_overlay_pass_through(self.status, True)

        self.pin_revealer = Gtk.Revealer(transition_type=Gtk.RevealerTransitionType.CROSSFADE,
                                        transition_duration=125, halign=Gtk.Align.END, valign=Gtk.Align.START)
        self.pin_revealer.set_margin_end(11)
        self.pin_revealer.set_margin_top(10)
        self.pin = styled(Gtk.Button.new_from_icon_name("view-pin-symbolic", Gtk.IconSize.MENU), "widget-pin")
        self.pin.connect("clicked", lambda _button: self.fix())
        self.pin_revealer.add(self.pin)
        area.add_overlay(self.pin_revealer)
        self.show_all()
        self.update_pin()

        if record and record.get("art"):
            self.work(lambda: service.open_image(service.ART / Path(record["art"]).name),
                      lambda image: self.show_art(self.spec, image))
        else:
            self.placeholder.show()

    def shutdown(self, _window):
        self.closed = True
        for monitor in self.style_monitors:
            monitor.cancel()
        if self.status_timer:
            GLib.source_remove(self.status_timer)

    def reload_style(self):
        load_style(self.css, DIRECTORY / "style.css")

    def palette_changed(self, _watch, url, other, event, name):
        files = {item.get_basename() for item in (url, other) if item}
        if name in files and event in (Gio.FileMonitorEvent.CHANGES_DONE_HINT,
                                               Gio.FileMonitorEvent.RENAMED,
                                               Gio.FileMonitorEvent.MOVED_IN):
            self.reload_style()
            self.art.queue_draw()

    def work(self, operation, finished):
        if self.busy:
            return
        self.busy = True
        self.pin.set_sensitive(False)
        self.placeholder.set_sensitive(False)

        def deliver(result, error):
            if self.closed:
                return GLib.SOURCE_REMOVE
            self.busy = False
            self.update_pin()
            self.placeholder.set_sensitive(True)
            self.status.hide()
            if error:
                self.show_status(error, temporary=True)
            else:
                finished(result)
            return GLib.SOURCE_REMOVE

        def worker():
            try:
                result = operation()
            except Exception as error:
                GLib.idle_add(deliver, None, str(error))
            else:
                GLib.idle_add(deliver, result, None)

        Thread(target=worker, daemon=True).start()

    def hover_pin(self, hovered):
        if hovered != self.hovered:
            self.hovered = hovered
            self.pin_revealer.set_reveal_child(hovered and self.source is not None)
            self.art.set_hovered(hovered)

    def show_status(self, message, temporary=False):
        if self.status_timer:
            GLib.source_remove(self.status_timer)
            self.status_timer = 0
        self.status.set_text(message)
        self.status.set_tooltip_text(message)
        self.status.show()
        if temporary:
            self.status_timer = GLib.timeout_add_seconds(5, self.hide_status)

    def hide_status(self):
        self.status_timer = 0
        self.status.hide()
        return GLib.SOURCE_REMOVE

    def update_pin(self):
        self.pin_revealer.set_reveal_child(self.hovered and self.source is not None)
        hint = ("Fixada para o login. Clique para salvar a posição atual." if self.fixed
                else "Clique para fixar nesta posição para o próximo login.")
        self.pin.set_tooltip_text(hint)
        self.pin.get_accessible().set_name(hint)
        css = self.pin.get_style_context()
        if self.fixed:
            css.add_class("widget-fixed")
        else:
            css.remove_class("widget-fixed")
        self.pin.set_sensitive(bool(self.source) and not self.busy)

    def touch_art(self, _widget, event):
        if event.button == 3:
            self.press = None
            self.context(event)
            return True
        if event.button == 1:
            self.press = int(event.x_root), int(event.y_root)
            return True
        return False

    def drag_art(self, widget, event):
        if self.press is None or not event.state & Gdk.ModifierType.BUTTON1_MASK:
            return False
        x, y = int(event.x_root), int(event.y_root)
        if widget.drag_check_threshold(*self.press, x, y):
            self.press = None
            self.begin_move_drag(1, x, y, event.time)
            return True
        return False

    def release_art(self, widget, event):
        if event.button != 1 or self.press is None:
            return False
        x, y = int(event.x_root), int(event.y_root)
        was_drag = widget.drag_check_threshold(*self.press, x, y)
        self.press = None
        if not was_drag and self.spec is not None and not self.busy:
            self.launch_app(event.time)
        return True

    def launch_app(self, timestamp):
        spec = self.spec
        info = GioUnix.DesktopAppInfo.new(spec.desktop_id) if spec.desktop_id else None
        if not spec.desktop_id:
            matches = [item for item in Gio.AppInfo.get_all()
                       if isinstance(item, GioUnix.DesktopAppInfo) and item.should_show()
                       and item.get_display_name() == spec.name and desktop_icon(item) == spec.icon]
            if len(matches) == 1:
                info = matches[0]
        context = self.get_display().get_app_launch_context()
        context.set_timestamp(timestamp)
        try:
            if info:
                info.launch([], context)
            elif not spec.desktop_id and spec.steam.isdecimal():
                Gio.AppInfo.launch_default_for_uri("steam://rungameid/" + spec.steam, context)
            else:
                self.show_status("Atalho indisponível. Reconfigure com o botão direito.", temporary=True)
        except GLib.Error as error:
            self.show_status(error.message, temporary=True)

    def context_key(self, _window, event):
        if event.keyval == Gdk.KEY_Menu or (event.keyval == Gdk.KEY_F10 and
                                          event.state & Gdk.ModifierType.SHIFT_MASK):
            self.context(None)
            return True
        return False

    def context(self, event):
        menu = styled(Gtk.Menu(), "widget-menu")
        for title, action, ready in (
            ("Reconfigurar aplicativo…" if self.spec else "Escolher aplicativo…", self.choose_application, True),
            ("Trocar arte…", lambda: self.load_options(self.spec), bool(self.spec)),
            ("Escolher foto…", self.choose_photo, True),
            ("Mostrar foto original" if self.ascii_enabled else "Converter para ASCII",
             self.toggle_ascii, self.source is not None),
            ("Fixada · salvar nova posição" if self.fixed else "Fixar para o login", self.fix, bool(self.source)),
            ("Desafixar", self.unfix, self.fixed),
            ("Fechar widget", self.close, True),
        ):
            if title == "Fechar widget":
                menu.append(Gtk.SeparatorMenuItem())
            item = Gtk.MenuItem(label=title)
            item.set_sensitive(ready and not self.busy)
            item.connect("activate", lambda _item, callback=action: callback())
            menu.append(item)
        menu.connect("selection-done", lambda _menu: menu.destroy())
        menu.show_all()
        if event:
            menu.popup_at_pointer(event)
        else:
            menu.popup_at_widget(self.art, Gdk.Gravity.NORTH_WEST, Gdk.Gravity.SOUTH_WEST, None)

    def choose_application(self):
        self.work(pick_application, lambda spec: self.load_options(spec) if spec else None)

    def load_options(self, spec):
        self.show_status("Buscando arte…")
        self.work(lambda: service.local_art(spec), lambda options: self.choose_art(spec, options))

    @staticmethod
    def themed_image(spec):
        theme = Gtk.IconTheme.get_default()
        try:
            if spec.icon.startswith("/"):
                icon = GdkPixbuf.Pixbuf.new_from_file_at_scale(spec.icon, 192, 192, True)
            else:
                icon = theme.load_icon(spec.icon or "application-x-executable", 192, Gtk.IconLookupFlags.FORCE_SIZE)
        except GLib.Error:
            icon = theme.load_icon("application-x-executable", 192, Gtk.IconLookupFlags.FORCE_SIZE)
        return service.image_from_bytes(icon.save_to_bufferv("png", [], [])[1])

    def choose_art(self, spec, options):
        options = list(options)
        if not any(title == "Ícone do aplicativo" for title, _image in options):
            options.append(("Ícone do aplicativo", self.themed_image(spec)))
        dialog = Gtk.Dialog(title=f"Arte de {spec.name}", transient_for=self, modal=True, use_header_bar=True)
        dialog.set_name("nagara-art-picker")
        dialog.set_default_size(550, 330)
        dialog.add_button("Cancelar", Gtk.ResponseType.CANCEL)
        dialog.add_button("Escolher imagem…", 1)
        dialog.add_button("Buscar arte on-line", 2)
        scroller = Gtk.ScrolledWindow()
        scroller.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        grid = Gtk.FlowBox(selection_mode=Gtk.SelectionMode.NONE, homogeneous=True,
                           min_children_per_line=2, max_children_per_line=3, row_spacing=8, column_spacing=8)
        grid.set_border_width(12)
        scroller.add(grid)
        dialog.get_content_area().pack_start(scroller, True, True, 0)
        for index, (title, image) in enumerate(options):
            thumb = image.copy()
            thumb.thumbnail((158, 90))
            well = Gtk.Image.new_from_pixbuf(pixbuf(thumb))
            well.set_size_request(145, 90)
            column = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
            column.add(well)
            label = Gtk.Label(label=title, ellipsize=Pango.EllipsizeMode.END)
            column.add(label)
            choice = styled(Gtk.Button(), "art-choice")
            choice.set_tooltip_text(title)
            choice.add(column)
            choice.connect("clicked", lambda _button, ix=index: dialog.response(10 + ix))
            grid.add(choice)
        dialog.show_all()
        selected = dialog.run()
        dialog.destroy()

        if selected == 1:
            self.choose_file(spec)
        elif selected == 2:
            GLib.idle_add(self.online_search, spec, options)
        elif selected >= 10:
            self.install_art(spec, lambda: options[selected - 10][1])

    def online_search(self, spec, options, provider=None, query=None, note=""):
        dialog = Gtk.Dialog(title="Buscar arte de jogo", transient_for=self, modal=True, use_header_bar=True)
        dialog.set_name("nagara-art-picker")
        dialog.set_default_size(425, -1)
        dialog.add_button("Voltar", Gtk.ResponseType.CANCEL)
        dialog.add_button("Buscar", Gtk.ResponseType.OK)
        dialog.set_default_response(Gtk.ResponseType.OK)
        content = dialog.get_content_area()
        content.set_border_width(14)
        content.set_spacing(8)
        source = Gtk.ComboBoxText()
        source.append("steam", "Steam")
        source.append("console", "Jogos de console")
        source.set_active_id(provider or "steam")
        source.get_accessible().set_name("Catálogo de arte")
        content.add(source)
        entry = Gtk.SearchEntry(text=query or spec.name, placeholder_text="Nome do jogo")
        entry.set_activates_default(True)
        content.add(entry)
        tip = Gtk.Label(label=note or "Também aceita o link de um jogo da PlayStation Store em Jogos de console.",
                        xalign=0, wrap=True, max_width_chars=48)
        content.add(tip)
        dialog.show_all()
        entry.grab_focus()
        response = dialog.run()
        title = entry.get_text().strip()
        provider = source.get_active_id()
        dialog.destroy()
        if response != Gtk.ResponseType.OK or not title:
            GLib.idle_add(self.choose_art, spec, options)
            return

        self.show_status("Buscando arte…")
        if provider == "steam":
            self.work(lambda: service.steam_search(title),
                      lambda matches: self.pick_steam(spec, options, title, matches))
        else:
            self.work(lambda: service.console_art(title),
                      lambda results: self.online_results(spec, options, provider, title, results))

    def pick_steam(self, spec, options, title, matches):
        if not matches:
            self.online_search(spec, options, "steam", title, "Nenhum jogo encontrado na Steam.")
            return
        dialog = Gtk.Dialog(title="Resultados na Steam", transient_for=self, modal=True, use_header_bar=True)
        dialog.set_name("nagara-art-picker")
        dialog.set_default_size(435, -1)
        dialog.add_button("Voltar", Gtk.ResponseType.CANCEL)
        dialog.add_button("Buscar arte", Gtk.ResponseType.OK)
        content = dialog.get_content_area()
        content.set_border_width(15)
        picker = Gtk.ComboBoxText()
        picker.get_accessible().set_name("Jogo da Steam")
        for appid, name in matches:
            picker.append(appid, name)
        picker.set_active(0)
        content.add(picker)
        dialog.show_all()
        response = dialog.run()
        appid = picker.get_active_id()
        dialog.destroy()
        if response == Gtk.ResponseType.OK and appid:
            self.work(lambda: service.steam_art(appid),
                      lambda results: self.online_results(spec, options, "steam", title, results))
        else:
            self.online_search(spec, options, "steam", title)

    def online_results(self, spec, options, provider, query, results):
        if results:
            self.choose_art(spec, results + options)
        else:
            self.online_search(spec, options, provider, query, "Não encontrei arte para essa busca.")

    def choose_photo(self):
        self.choose_file(self.spec, ascii_enabled=False)

    def choose_file(self, spec, ascii_enabled=None):
        chooser = Gtk.FileChooserNative.new("Escolher imagem", self, Gtk.FileChooserAction.OPEN, "Usar imagem", "Cancelar")
        images = Gtk.FileFilter()
        images.set_name("Imagens")
        for suffix in sorted(service.RASTER):
            images.add_pattern("*" + suffix)
            images.add_pattern("*" + suffix.upper())
        chooser.add_filter(images)
        if chooser.run() == Gtk.ResponseType.ACCEPT:
            path = chooser.get_filename()
            if path:
                self.install_art(spec, lambda: service.open_image(Path(path)), ascii_enabled=ascii_enabled)
        chooser.destroy()

    def toggle_ascii(self):
        image = self.source
        self.install_art(self.spec, lambda: image, ascii_enabled=not self.ascii_enabled)

    def install_art(self, spec, source, *, ascii_enabled=None):
        self.show_status("Preparando imagem…")
        fixed = self.fixed
        ascii_enabled = self.ascii_enabled if ascii_enabled is None else ascii_enabled

        def load():
            image = source()
            if fixed:
                service.save_card(self.card_id, spec, image, ascii_enabled=ascii_enabled)
            return image

        self.work(load, lambda image: self.show_art(spec, image, ascii_enabled))

    def show_art(self, spec, image, ascii_enabled=None):
        self.spec = spec
        self.source = image
        if ascii_enabled is not None:
            self.ascii_enabled = ascii_enabled
        self.placeholder.hide()
        self.art.set_source(image, self.ascii_enabled)
        self.update_pin()

    def fix(self):
        if not self.source:
            return
        spec, image, ascii_enabled = self.spec, self.source, self.ascii_enabled
        self.work(lambda: service.save_card(self.card_id, spec, image, service.snapshot(self.card_id),
                                            ascii_enabled=ascii_enabled), self.set_fixed)

    def unfix(self):
        self.work(lambda: service.save_card(self.card_id), self.set_fixed)

    def set_fixed(self, fixed):
        self.fixed = fixed
        self.update_pin()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--restore", action="store_true")
    group.add_argument("--card")
    options = parser.parse_args()
    if options.restore:
        for card_id in service.saved_cards():
            service.application_id(card_id)
            subprocess.Popen((sys.executable, __file__, "--card", card_id), start_new_session=True)
        return 0
    card_id = options.card or secrets.token_hex(12)
    identity = service.application_id(card_id)
    record = service.saved_cards().get(card_id) if options.card else None
    if options.card and not record:
        return 0
    GLib.set_prgname(identity)
    application = Gtk.Application(application_id=identity)

    def activate(app):
        current = next(iter(app.get_windows()), None)
        if current:
            if not record:
                current.present()
        else:
            window = Card(app, card_id, record)
            if not record:
                window.present()

    application.connect("activate", activate)
    return application.run(None)


if __name__ == "__main__":
    raise SystemExit(main())
