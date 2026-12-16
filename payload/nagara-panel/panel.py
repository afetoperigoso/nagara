#!/usr/bin/python
"""Painel lateral da sessão Nagara."""

import calendar
from datetime import datetime
import json
import logging
import os
from pathlib import Path
import socket
import subprocess
from threading import Thread
from urllib.parse import urlsplit

import cairo
import gi
from PIL import Image

gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
gi.require_version("GtkLayerShell", "0.1")
gi.require_foreign("cairo")
from gi.repository import Gdk, GdkPixbuf, Gio, GLib, Gtk, GtkLayerShell, Pango

from theme import PALETTE, WINDOW_COLORS, WINDOW_CONFIG, load_style
from timing import Timing, TimingCard
from runtime import command, register_dismiss
from launcher_catalog import desktop_entry, launch_desktop


DIRECTORY = Path(__file__).resolve().parent
HOME = Path.home()
MONTHS = ("Janeiro", "Fevereiro", "Março", "Abril", "Maio", "Junho",
          "Julho", "Agosto", "Setembro", "Outubro", "Novembro", "Dezembro")
DAYS = ("Seg", "Ter", "Qua", "Qui", "Sex", "Sáb", "Dom")
PANEL_WIDTH = 286
CARD_GAP = 8
TOP_MARGIN = 8
BOTTOM_MARGIN = 8
LEFT_MARGIN = 9
SIDEBAR_ZONE = PANEL_WIDTH + 10
SLIDE_DURATION = 300
LAYOUT_CHECK_INTERVAL = 16
ART_SIZE = 42
OUTPUT = "@DEFAULT_AUDIO_SINK@"
SPOTIFY = ("playerctl", "--player=spotify")
APPLICATIONS = (
    "zen-browser.desktop", "org.gnome.Nautilus.desktop", "kitty.desktop", "obsidian.desktop",
    "spotify-launcher.desktop", "steam.desktop", "discord.desktop",
    "com.github.wwmm.easyeffects.desktop",
)


def style(widget, name):
    widget.get_style_context().add_class(name)
    return widget


def box(horizontal=False, spacing=0, css_class=None):
    orientation = Gtk.Orientation.HORIZONTAL if horizontal else Gtk.Orientation.VERTICAL
    widget = Gtk.Box(orientation=orientation, spacing=spacing)
    return style(widget, css_class) if css_class else widget


def icon_button(icon, title, action, css_class):
    button = style(Gtk.Button(), css_class)
    button.add(Gtk.Image.new_from_icon_name(icon, Gtk.IconSize.MENU))
    button.get_accessible().set_name(title)
    button.connect("clicked", lambda _button: action())
    return button


def run_async(args, callback, *, binary=False):
    failed = None if binary else ""

    def finished(process, result):
        try:
            finish = process.communicate_finish if binary else process.communicate_utf8_finish
            _, output, _ = finish(result)
        except GLib.Error:
            callback(failed)
        else:
            callback(output if process.get_successful() else failed)

    try:
        process = Gio.Subprocess.new(args, Gio.SubprocessFlags.STDOUT_PIPE |
                                     Gio.SubprocessFlags.STDERR_SILENCE)
    except GLib.Error:
        callback(failed)
        return
    communicate = process.communicate_async if binary else process.communicate_utf8_async
    communicate(None, None, finished)


def query_umbriel(command, **fields):
    with socket.socket(socket.AF_UNIX) as connection:
        connection.settimeout(0.12)
        connection.connect(os.environ["UMBRIEL_SOCKET"])
        connection.sendall((json.dumps({"cmd": command, **fields}) + "\n").encode())
        with connection.makefile("rb") as reply:
            response = json.loads(reply.readline())
    if "err" in response:
        raise ValueError(response["err"])
    return response["ok"]


def run_background(operation, finished):
    def work():
        try:
            result = operation()
        except (OSError, ValueError, StopIteration, subprocess.SubprocessError) as error:
            GLib.idle_add(finished, None, error)
        else:
            GLib.idle_add(finished, result, None)

    Thread(target=work, daemon=True).start()


def read_wallpaper_strip(output_name, width, height, scale):
    query = subprocess.check_output(["awww", "query"], text=True, timeout=0.35)
    output = next(line for line in query.splitlines() if line.startswith(f": {output_name}: "))
    _, separator, path = output.partition("currently displaying: image: ")
    if not separator:
        raise ValueError("O monitor ainda não tem papel de parede")
    width, height = width * scale, height * scale
    strip_width = min(width, (SIDEBAR_ZONE + LEFT_MARGIN) * scale)
    with Image.open(path) as wallpaper:
        ratio = max(width / wallpaper.width, height / wallpaper.height)
        left = max(0.0, (wallpaper.width - width / ratio) / 2)
        top = max(0.0, (wallpaper.height - height / ratio) / 2)
        strip = wallpaper.convert("RGB").resize(
            (strip_width, height), Image.Resampling.LANCZOS,
            box=(left, top, min(wallpaper.width, left + strip_width / ratio),
                 min(wallpaper.height, top + height / ratio)))
    return strip_width, height, strip.tobytes()


class WallpaperStrip(Gtk.Window):
    """Show the wallpaper where an offscreen scrolling column would otherwise bleed through."""

    def __init__(self, monitor, output_name, picture):
        super().__init__(decorated=False)
        self.monitor = monitor
        self.output_name = output_name
        self.pixbuf = None
        self.visible_width = 0
        self.refresh_id = 0
        self.set_app_paintable(True)
        self.set_visual(self.get_screen().get_rgba_visual())
        GtkLayerShell.init_for_window(self)
        GtkLayerShell.set_namespace(self, "nagara-panel-wallpaper")
        GtkLayerShell.set_monitor(self, monitor)
        GtkLayerShell.set_layer(self, GtkLayerShell.Layer.TOP)
        GtkLayerShell.set_exclusive_zone(self, -1)
        for edge in (GtkLayerShell.Edge.LEFT, GtkLayerShell.Edge.TOP, GtkLayerShell.Edge.BOTTOM):
            GtkLayerShell.set_anchor(self, edge, True)
        self.set_size_request(SIDEBAR_ZONE + LEFT_MARGIN, 1)
        self.connect("realize", lambda widget: widget.get_window().set_pass_through(True))
        self.connect("draw", self.draw_wallpaper)
        settings = PALETTE.parent.parent / "settings.json"
        self.wallpaper_watch = Gio.File.new_for_path(str(settings)).monitor_file(Gio.FileMonitorFlags.NONE, None)
        self.wallpaper_watch.connect("changed", self.wallpaper_changed)
        self.connect("destroy", self.cleanup)
        self.set_picture(picture)

    def refresh(self):
        geometry = self.monitor.get_geometry()
        scale = self.monitor.get_scale_factor()
        self.refresh_id += 1
        refresh_id = self.refresh_id

        def finished(picture, _error):
            if refresh_id == self.refresh_id and picture is not None:
                self.set_picture(picture)

        run_background(lambda: read_wallpaper_strip(self.output_name, geometry.width,
                                                    geometry.height, scale), finished)

    def set_picture(self, picture):
        width, height, pixels = picture
        self.pixbuf = GdkPixbuf.Pixbuf.new_from_bytes(GLib.Bytes.new(pixels),
                                                     GdkPixbuf.Colorspace.RGB, False, 8,
                                                     width, height, width * 3)
        self.queue_draw()

    def cleanup(self, _window):
        self.refresh_id += 1
        self.wallpaper_watch.cancel()

    def wallpaper_changed(self, _monitor, _file, _other, event):
        if event == Gio.FileMonitorEvent.CHANGES_DONE_HINT:
            self.refresh()

    def set_visible_width(self, width):
        previous = self.visible_width
        if width != previous:
            self.visible_width = width
            self.queue_draw_area(min(width, previous), 0, abs(width - previous),
                                 self.get_allocated_height())

    def draw_wallpaper(self, _widget, cr):
        cr.set_operator(cairo.OPERATOR_CLEAR)
        cr.paint()
        cr.set_operator(cairo.OPERATOR_OVER)
        cr.rectangle(0, 0, self.visible_width, self.get_allocated_height())
        cr.clip()
        scale = self.monitor.get_scale_factor()
        cr.scale(1 / scale, 1 / scale)
        Gdk.cairo_set_source_pixbuf(cr, self.pixbuf, 0, 0)
        cr.paint()
        return True


class DesktopCalendar(Gtk.Box):
    def __init__(self):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        style(self, "calendar-card")
        today = datetime.now().date()
        self.year, self.month = today.year, today.month
        header = box(horizontal=True)
        self.heading = style(Gtk.Label(), "month")
        header.pack_start(icon_button("go-previous-symbolic", "Mês anterior",
                                      lambda: self.step(-1), "month-arrow"), False, False, 0)
        header.pack_start(self.heading, True, True, 0)
        header.pack_start(icon_button("go-next-symbolic", "Próximo mês",
                                      lambda: self.step(1), "month-arrow"), False, False, 0)
        self.add(header)
        self.days = Gtk.Grid(column_homogeneous=True, column_spacing=3, row_spacing=3)
        self.add(self.days)
        self.draw(today)

    def step(self, direction):
        year, month = divmod(self.year * 12 + self.month - 1 + direction, 12)
        self.year, self.month = year, month + 1
        self.draw(datetime.now().date())

    def draw(self, today):
        self.heading.set_text(f"{MONTHS[self.month - 1]} {self.year}")
        for child in self.days.get_children():
            self.days.remove(child)
        for column, name in enumerate(DAYS):
            self.days.attach(style(Gtk.Label(label=name), "weekday"), column, 0, 1, 1)
        for index, day in enumerate(calendar.Calendar().itermonthdates(self.year, self.month)):
            row, column = divmod(index, 7)
            label = style(Gtk.Label(label=str(day.day)), "day")
            label.set_halign(Gtk.Align.CENTER)
            if day == today:
                style(label, "today")
                label.get_accessible().set_name(f"{day.day}, hoje")
            elif day.month != self.month:
                style(label, "other-month")
            self.days.attach(label, column, row + 1, 1, 1)
        self.days.show_all()


class SystemCard(Gtk.Box):
    def __init__(self):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, spacing=10)
        style(self, "stats-card")
        usage = Gtk.Box(homogeneous=True, spacing=12)
        self.add(usage)
        self.rows = {}
        for name in ("CPU", "RAM"):
            row = box(spacing=5)
            header = box(horizontal=True)
            label = Gtk.Label(label=name)
            value = style(Gtk.Label(label="—"), "metric-value")
            header.pack_start(label, False, False, 0)
            header.pack_end(value, False, False, 0)
            row.add(header)
            progress = Gtk.ProgressBar()
            progress.get_accessible().set_name(name)
            row.add(progress)
            usage.add(row)
            self.rows[name] = (value, progress)
        self.previous = self.cpu_times()
        self.temperatures = {}
        temperature_row = style(Gtk.Box(homogeneous=True, spacing=12), "temperatures")
        for sensor in Path("/sys/class/hwmon").glob("hwmon*"):
            try:
                name = {"k10temp": "CPU", "amdgpu": "GPU"}.get((sensor / "name").read_text().strip())
            except OSError:
                continue
            reading = sensor / "temp1_input"
            if name and reading.is_file():
                label = Gtk.Label(xalign=0)
                temperature_row.add(label)
                self.temperatures[name] = (reading, label)
        if self.temperatures:
            self.add(temperature_row)

    @staticmethod
    def cpu_times():
        with Path("/proc/stat").open() as handle:
            fields = list(map(int, handle.readline().split()[1:9]))
        return sum(fields), fields[3] + fields[4]

    def update(self):
        total, idle = self.cpu_times()
        old_total, old_idle = self.previous
        self.previous = total, idle
        if total > old_total:
            self.set_usage("CPU", 1 - (idle - old_idle) / (total - old_total))
        info = {}
        with Path("/proc/meminfo").open() as handle:
            for line in handle:
                name, value = line.split(":", 1)
                if name in ("MemTotal", "MemAvailable"):
                    info[name] = int(value.split()[0])
                if len(info) == 2:
                    break
        if info.get("MemTotal") and "MemAvailable" in info:
            self.set_usage("RAM", 1 - info["MemAvailable"] / info["MemTotal"])
        for name, (reading, label) in self.temperatures.items():
            try:
                temperature = int(reading.read_text()) / 1000
            except (OSError, ValueError):
                label.set_text(f"{name}  —")
            else:
                label.set_text(f"{name}  {temperature:.0f} °C")

    def set_usage(self, name, fraction):
        value, progress = self.rows[name]
        fraction = max(0, min(1, fraction))
        value.set_text(f"{fraction:.0%}")
        progress.set_fraction(fraction)


class SpotifyCard(Gtk.Box):
    def __init__(self, art_size=ART_SIZE):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        style(self, "media-card")
        self.set_no_show_all(True)
        summary = box(horizontal=True, spacing=10)
        self.art_url = None
        self.art_size = art_size
        self.artwork = style(Gtk.Image.new_from_icon_name("audio-x-generic-symbolic",
                                                        Gtk.IconSize.MENU), "media-note")
        self.artwork.set_size_request(art_size, art_size)
        summary.pack_start(self.artwork, False, False, 0)
        details = box(spacing=2)
        self.title = style(Gtk.Label(xalign=0, ellipsize=Pango.EllipsizeMode.END), "media-title")
        self.artist = style(Gtk.Label(xalign=0, ellipsize=Pango.EllipsizeMode.END), "media-artist")
        details.add(self.title)
        details.add(self.artist)
        summary.pack_start(details, True, True, 0)
        self.add(summary)
        actions = Gtk.Box(halign=Gtk.Align.CENTER, spacing=12)
        for icon, label, action in (
            ("media-skip-backward-symbolic", "Faixa anterior", "previous"),
            ("media-playback-start-symbolic", "Reproduzir ou pausar", "play-pause"),
            ("media-skip-forward-symbolic", "Próxima faixa", "next"),
        ):
            button = icon_button(icon, label, lambda action=action: self.control(action), "media-action")
            if action == "play-pause":
                self.play_icon = button.get_child()
            actions.add(button)
        self.add(actions)
        summary.show_all()
        actions.show_all()

    def control(self, action):
        run_async((*SPOTIFY, action), lambda _out: self.update())

    def update(self):
        fields = "{{status}}\n{{mpris:artUrl}}\n{{title}}\n{{artist}}"
        run_async((*SPOTIFY, "--format", fields, "metadata"), self.refresh)

    def refresh(self, output):
        status, _, track = output.partition("\n")
        art_url, _, track = track.partition("\n")
        title, _, artist = track.partition("\n")
        visible = bool(title.strip())
        if visible:
            self.title.set_text(title.strip())
            self.artist.set_text(" ".join(artist.split()))
            icon = "media-playback-pause-symbolic" if status == "Playing" else "media-playback-start-symbolic"
            self.play_icon.set_from_icon_name(icon, Gtk.IconSize.MENU)
        self.set_visible(visible)
        if art_url != self.art_url:
            self.load_artwork(art_url)

    def load_artwork(self, url):
        self.art_url = url
        self.artwork.set_from_icon_name("audio-x-generic-symbolic", Gtk.IconSize.MENU)
        try:
            address = urlsplit(url)
        except ValueError:
            return
        if address.scheme != "https" or address.hostname != "i.scdn.co":
            return
        run_async(("curl", "--silent", "--fail", "--proto", "=https", "--max-time", "6",
                   "--max-filesize", "2500000", "--", url),
                  lambda data: self.show_artwork(url, data), binary=True)

    def show_artwork(self, url, data):
        if url != self.art_url or not data:
            return
        stream = Gio.MemoryInputStream.new_from_bytes(data)
        try:
            cover = GdkPixbuf.Pixbuf.new_from_stream_at_scale(stream, self.art_size, self.art_size, True)
        except GLib.Error:
            return
        self.artwork.set_from_pixbuf(cover)


class VolumeCard(Gtk.Box):
    def __init__(self):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, spacing=4)
        style(self, "volume-card")
        header = box(horizontal=True)
        header.pack_start(Gtk.Label(label="Volume"), False, False, 0)
        self.value = style(Gtk.Label(label="—"), "metric-value")
        header.pack_end(self.value, False, False, 0)
        self.add(header)
        row = box(horizontal=True, spacing=8)
        self.mute = icon_button("audio-volume-high-symbolic", "Silenciar ou reativar",
                                self.toggle_mute, "volume-action")
        row.pack_start(self.mute, False, False, 0)
        self.scale = Gtk.Scale.new_with_range(Gtk.Orientation.HORIZONTAL, 0, 100, 1)
        self.scale.set_draw_value(False)
        self.scale.get_accessible().set_name("Volume")
        self.slider_handler = self.scale.connect("value-changed", self.adjust)
        row.pack_start(self.scale, True, True, 0)
        self.add(row)
        self.pending = 0
        self.applying = False
        self.set_sensitive(False)

    def update(self):
        if not self.pending and not self.applying:
            run_async(("wpctl", "get-volume", OUTPUT), self.refresh)

    def refresh(self, output):
        image = self.mute.get_child()
        if image is None or self.pending or self.applying:
            return
        try:
            volume = round(float(output.split()[1]) * 100)
        except (IndexError, ValueError):
            self.set_sensitive(False)
            self.value.set_text("—")
            return
        self.set_sensitive(True)
        muted = "[MUTED]" in output
        self.value.set_text("Mudo" if muted else f"{volume}%")
        icon = "audio-volume-muted-symbolic" if muted else "audio-volume-high-symbolic"
        image.set_from_icon_name(icon, Gtk.IconSize.MENU)
        with self.scale.handler_block(self.slider_handler):
            self.scale.set_value(volume)

    def adjust(self, _scale):
        if self.pending:
            GLib.source_remove(self.pending)
        self.value.set_text(f"{self.scale.get_value():.0f}%")
        self.pending = GLib.timeout_add(100, self.commit)

    def commit(self):
        self.pending = 0
        self.applying = True
        run_async(("wpctl", "set-volume", "-l", "1", OUTPUT, f"{self.scale.get_value():.0f}%"),
                  self.applied)
        return GLib.SOURCE_REMOVE

    def applied(self, _output):
        self.applying = False
        self.update()

    def toggle_mute(self):
        run_async(("wpctl", "set-mute", OUTPUT, "toggle"), lambda _out: self.update())


class Dashboard(Gtk.ApplicationWindow):
    def __init__(self, app):
        super().__init__(application=app, title="Painel Nagara")
        self.set_decorated(False)
        self.set_name("nagara-panel")
        self.panel_monitor = app.lookup_action("panel-monitor")
        self.layered = GtkLayerShell.is_supported()
        self.wallpaper_strip = None
        self.dismiss_surfaces = []
        if self.layered:
            GtkLayerShell.init_for_window(self)
            # The session's launcher layer already has live blur and no reserved space.
            GtkLayerShell.set_namespace(self, "launcher")
            GtkLayerShell.set_layer(self, GtkLayerShell.Layer.OVERLAY)
            GtkLayerShell.set_keyboard_mode(self, GtkLayerShell.KeyboardMode.ON_DEMAND)
            for edge, margin in ((GtkLayerShell.Edge.TOP, TOP_MARGIN),
                                 (GtkLayerShell.Edge.BOTTOM, BOTTOM_MARGIN),
                                 (GtkLayerShell.Edge.LEFT, LEFT_MARGIN)):
                GtkLayerShell.set_anchor(self, edge, True)
                GtkLayerShell.set_margin(self, edge, margin)
            GtkLayerShell.set_exclusive_zone(self, 0)
        else:
            self.set_default_size(PANEL_WIDTH, 820)

        self.provider = Gtk.CssProvider()
        Gtk.StyleContext.add_provider_for_screen(self.get_screen(), self.provider,
                                                Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)
        load_style(self.provider, DIRECTORY / "style.css")
        self.style_monitors = []
        for path in (PALETTE, WINDOW_COLORS, WINDOW_CONFIG.resolve()):
            monitor = Gio.File.new_for_path(str(path.parent)).monitor_directory(
                Gio.FileMonitorFlags.WATCH_MOVES, None)
            monitor.connect("changed", self.palette_changed, path.name)
            self.style_monitors.append(monitor)

        self.slide = Gtk.Layout()
        self.slide.set_size(PANEL_WIDTH * 2, 1)
        self.slide.set_size_request(PANEL_WIDTH, -1)
        self.add(self.slide)
        content = box(spacing=CARD_GAP, css_class="panel-frame")
        self.slide.put(content, 0, 0)
        self.slide.connect("size-allocate", self.size_slide, content)
        self.progress = 0.0
        self.slide_tick = 0
        self.reserved_zone = 0
        self.requested_open = False
        self.close_idle = 0
        self.layout_timer = 0
        self.layout_revision = 0
        self.column_anchor = None
        self.following_column = False
        self.shifted_windows = {}
        self.cards = box(spacing=CARD_GAP, css_class="cards")
        self.cards.set_valign(Gtk.Align.START)
        self.cards.add(self.clock_card())
        self.cards.add(TimingCard(app.timing))
        self.cards.add(style(DesktopCalendar(), "card"))
        self.cards.add(self.app_card())
        self.media = style(SpotifyCard(), "card")
        self.cards.add(self.media)
        self.metrics = style(SystemCard(), "card")
        self.cards.add(self.metrics)
        self.volume = style(VolumeCard(), "card")
        self.scroll = Gtk.ScrolledWindow()
        self.scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        self.scroll.add(self.cards)
        content.pack_start(self.scroll, True, True, 0)
        self.footer = box(spacing=CARD_GAP)
        self.footer.add(self.volume)
        self.footer.add(self.controls_card())
        content.pack_end(self.footer, False, True, 0)

        self.update()
        self.timer = GLib.timeout_add_seconds(2, self.update)
        self.connect("map", self.publish_monitor)
        self.connect("key-press-event", self.keypress)
        self.connect("destroy", self.cleanup)

    def show_dismiss_surfaces(self):
        display = self.get_display()
        for index in range(display.get_n_monitors()):
            surface = Gtk.Window(decorated=False)
            surface.set_name("nagara-panel-dismiss")
            surface.set_app_paintable(True)
            surface.set_visual(surface.get_screen().get_rgba_visual())
            GtkLayerShell.init_for_window(surface)
            GtkLayerShell.set_namespace(surface, "nagara-panel-dismiss")
            GtkLayerShell.set_monitor(surface, display.get_monitor(index))
            GtkLayerShell.set_layer(surface, GtkLayerShell.Layer.TOP)
            GtkLayerShell.set_keyboard_mode(surface, GtkLayerShell.KeyboardMode.NONE)
            GtkLayerShell.set_exclusive_zone(surface, -1)
            for edge in (GtkLayerShell.Edge.TOP, GtkLayerShell.Edge.BOTTOM,
                         GtkLayerShell.Edge.LEFT, GtkLayerShell.Edge.RIGHT):
                GtkLayerShell.set_anchor(surface, edge, True)
            surface.add_events(Gdk.EventMask.BUTTON_PRESS_MASK)
            surface.connect("button-press-event", self.dismiss_from_outside)
            self.dismiss_surfaces.append(surface)
            surface.show()

    def dismiss_from_outside(self, _surface, _event):
        self.set_open(False)
        return True

    def clear_dismiss_surfaces(self):
        for surface in self.dismiss_surfaces:
            surface.destroy()
        self.dismiss_surfaces.clear()

    def publish_monitor(self, _window):
        if self.layered:
            monitor = (GtkLayerShell.get_monitor(self)
                       or self.get_display().get_monitor_at_window(self.get_window()))
            if monitor is not None:
                geometry = monitor.get_geometry()
                state = GLib.Variant("s", f"{geometry.x},{geometry.y}")
                self.panel_monitor.set_state(state)

    def size_slide(self, _slide, allocation, content):
        if content.get_allocated_height() != allocation.height:
            content.set_size_request(PANEL_WIDTH, allocation.height)
            child = Gdk.Rectangle()
            child.x = child.y = 0
            child.width = PANEL_WIDTH
            child.height = allocation.height
            content.size_allocate(child)
        self.slide.get_hadjustment().set_value(round(PANEL_WIDTH * (1 - self.progress)))

    def prepare_open(self):
        if not self.layered or not os.environ.get("UMBRIEL_SOCKET"):
            self.show_all()
            self.play_slide(True)
            return

        monitors = {}
        display = self.get_display()
        for index in range(display.get_n_monitors()):
            monitor = display.get_monitor(index)
            geometry = monitor.get_geometry()
            monitors[geometry.x, geometry.y] = (monitor, geometry.width, geometry.height,
                                                monitor.get_scale_factor())

        def prepare():
            workspace = next((entry for entry in query_umbriel("workspaces") if entry["focused"]), None)
            if not workspace:
                return None
            output = next(entry for entry in query_umbriel("outputs") if entry["name"] == workspace["output"])
            position = (output["position"]["x"], output["position"]["y"])
            if position not in monitors:
                return None
            if workspace["layout"] != "scrolling" or workspace["window_count"] < 2:
                return position, output["name"], None, None
            _, width, height, scale = monitors[position]
            anchor = self.find_column_anchor(workspace, output["usable_area"])
            try:
                picture = read_wallpaper_strip(output["name"], width, height, scale)
            except (OSError, ValueError, StopIteration, subprocess.SubprocessError) as error:
                logging.warning("Não foi possível ler o papel de parede: %s", error)
                picture = None
            return position, output["name"], picture, anchor

        revision = self.layout_revision

        def finish(prepared, error):
            if revision != self.layout_revision:
                return
            if error:
                logging.warning("Não foi possível desenhar o fundo da faixa lateral: %s", error)
            if prepared:
                position, output_name, picture, self.column_anchor = prepared
                monitor = monitors[position][0]
                GtkLayerShell.set_monitor(self, monitor)
                if picture:
                    try:
                        self.wallpaper_strip = WallpaperStrip(monitor, output_name, picture)
                    except GLib.Error as error:
                        logging.warning("Não foi possível observar o papel de parede: %s", error)
                    else:
                        self.wallpaper_strip.show()
            self.show_all()
            self.play_slide(True)

        run_background(prepare, finish)

    def palette_changed(self, _monitor, file, other, event, name):
        names = {entry.get_basename() for entry in (file, other) if entry}
        if name in names and event in (Gio.FileMonitorEvent.CHANGES_DONE_HINT,
                                       Gio.FileMonitorEvent.RENAMED, Gio.FileMonitorEvent.MOVED_IN):
            load_style(self.provider, DIRECTORY / "style.css")

    def clock_card(self):
        card = style(Gtk.Button(), "card")
        style(card, "clock-card")
        card.get_accessible().set_name("Fechar menu lateral")
        card.connect("clicked", lambda _button: self.set_open(False))
        contents = box(horizontal=True)
        self.clock = style(Gtk.Label(), "clock")
        self.date = style(Gtk.Label(justify=Gtk.Justification.CENTER), "date")
        contents.pack_start(self.clock, False, False, 0)
        contents.pack_end(self.date, False, False, 0)
        card.add(contents)
        return card

    def app_card(self):
        card = style(box(spacing=8), "card")
        style(card, "apps-card")
        grid = Gtk.Grid(column_homogeneous=True, row_spacing=6, column_spacing=6)
        apps = filter(None, (desktop_entry(name) for name in APPLICATIONS))
        for index, app in enumerate(apps):
            icon = app.get_icon() or Gio.ThemedIcon.new("application-x-executable")
            button = style(Gtk.Button(), "app-icon")
            button.set_halign(Gtk.Align.CENTER)
            button.get_accessible().set_name(app.get_display_name())
            image = Gtk.Image.new_from_gicon(icon, Gtk.IconSize.DIALOG)
            image.set_pixel_size(24)
            button.add(image)
            button.connect("clicked", self.launch_app, app)
            grid.attach(button, index % 4, index // 4, 1, 1)
        card.pack_start(grid, False, True, 0)
        card.pack_start(self.history_button(), False, True, 0)
        return card

    def history_button(self):
        button = style(Gtk.Button(), "notifications")
        row = box(horizontal=True, spacing=7)
        row.set_halign(Gtk.Align.CENTER)
        row.add(Gtk.Image.new_from_icon_name("preferences-system-notifications-symbolic",
                                            Gtk.IconSize.MENU))
        row.add(Gtk.Label(label="Notificações"))
        button.add(row)
        button.connect("clicked", lambda _button: self.run(*command("notifications")))
        return button

    def controls_card(self):
        row = style(Gtk.Box(homogeneous=True), "card")
        style(row, "controls")
        for icon, label, argv in (
            ("network-wireless-symbolic", "Conexões de rede", ("nm-connection-editor",)),
            ("audio-volume-high-symbolic", "Mixer de áudio", ("pavucontrol",)),
            ("edit-paste-symbolic", "Área de transferência", command("clipboard")),
            ("emblem-system-symbolic", "Configurações", command("settings")),
        ):
            row.add(icon_button(icon, label, lambda cmd=argv: self.run(*cmd), "quick-action"))
        return row

    def run(self, *command):
        subprocess.Popen(command, start_new_session=True)
        self.set_open(False)

    def launch_app(self, _button, app):
        try:
            launch_desktop(app, self.get_display().get_app_launch_context())
        except (ValueError, GLib.Error) as error:
            logging.warning("Não foi possível abrir %s: %s", app.get_display_name(), error)
            Gio.Subprocess.new(["notify-send", "Não foi possível abrir o aplicativo",
                                app.get_display_name()], Gio.SubprocessFlags.NONE)
        else:
            self.set_open(False)

    def update(self):
        now = datetime.now()
        self.clock.set_text(now.strftime("%H:%M"))
        self.date.set_text(f"{DAYS[now.weekday()]}\n{now.day:02d}")
        self.metrics.update()
        self.media.update()
        self.volume.update()
        return GLib.SOURCE_CONTINUE

    def set_open(self, opened):
        if opened == self.requested_open:
            return
        self.requested_open = opened
        if not opened:
            self.clear_dismiss_surfaces()
        self.layout_revision += 1
        if self.close_idle:
            GLib.source_remove(self.close_idle)
            self.close_idle = 0
        if self.layout_timer:
            GLib.source_remove(self.layout_timer)
            self.layout_timer = 0
        if self.get_visible() and not opened and self.progress == 1 and self.layered and os.environ.get("UMBRIEL_SOCKET"):
            self.prepare_close()
        elif self.get_visible():
            self.play_slide(opened)
        elif opened:
            self.prepare_open()
        else:
            self.destroy()

    def prepare_close(self):
        revision = self.layout_revision

        def prepare():
            layer, area, workspace = self.read_workspace()
            anchor = None
            if workspace and workspace["layout"] == "scrolling" and workspace["window_count"] >= 2:
                anchor = self.find_column_anchor(workspace, area)
            windows = query_umbriel("windows") if self.shifted_windows else []
            return anchor, windows, area["x"] if layer else 0

        def finish(prepared, _error):
            if revision != self.layout_revision:
                return
            if prepared:
                self.column_anchor, windows, left = prepared
                if left:
                    self.restore_stacking(windows, left)
            self.play_slide(False)

        run_background(prepare, finish)

    def play_slide(self, opened):
        if opened and self.layered:
            if not self.dismiss_surfaces:
                self.show_dismiss_surfaces()
            GtkLayerShell.set_keyboard_mode(self, GtkLayerShell.KeyboardMode.ON_DEMAND)
            if os.environ.get("UMBRIEL_SOCKET"):
                self.layout_timer = GLib.timeout_add(LAYOUT_CHECK_INTERVAL, self.align_workspace, True, 15)

        if self.slide_tick:
            self.remove_tick_callback(self.slide_tick)
            self.slide_tick = 0
        target = float(opened)
        start = self.progress
        if target == start or not self.get_settings().get_property("gtk-enable-animations"):
            self.update_slide(target)
            self.slide_finished()
            return

        start_time = None
        duration = SLIDE_DURATION * 1000 * max(0.45, abs(target - start) ** 0.5)

        def animate(_widget, clock):
            nonlocal start_time
            now = clock.get_frame_time()
            if start_time is None:
                start_time = now
            time_fraction = min(1, (now - start_time) / duration)
            motion = time_fraction * time_fraction * (3 - 2 * time_fraction)
            self.update_slide(start + (target - start) * motion)
            if time_fraction < 1:
                return GLib.SOURCE_CONTINUE
            self.slide_tick = 0
            self.slide_finished()
            return GLib.SOURCE_REMOVE

        self.slide_tick = self.add_tick_callback(animate)

    def update_slide(self, fraction):
        self.progress = fraction
        self.slide.get_hadjustment().set_value(round(PANEL_WIDTH * (1 - fraction)))
        if not self.layered:
            return
        # Layer shell counts the left margin whenever the exclusive zone is positive.
        inset = round((SIDEBAR_ZONE + LEFT_MARGIN) * fraction)
        zone = max(0, inset - LEFT_MARGIN)
        if zone != self.reserved_zone:
            self.reserved_zone = zone
            GtkLayerShell.set_exclusive_zone(self, zone)
            self.follow_column()
        if self.wallpaper_strip:
            self.wallpaper_strip.set_visible_width(inset if zone else 0)

    @staticmethod
    def find_column_anchor(workspace, area):
        window = next((entry for entry in query_umbriel("windows")
                       if entry["id"] == workspace["focused_window"]), None)
        if not window or window["floating"] or window["fullscreen"]:
            return None
        gap = 0 if window["maximized_to_edges"] else query_umbriel("config-get", args=["layout.gap"])["value"]
        fits_width = abs(window["w"] - (area["width"] - 2 * gap)) <= Dashboard.column_width_tolerance(
            window, area["width"])
        aligned = abs(window["x"] - (area["x"] + gap)) <= 8
        if fits_width and (aligned or window["app_id"] == "local.nagara.Settings"):
            return workspace["id"], window["id"]
        return None

    @staticmethod
    def column_width_tolerance(window, width):
        # Settings opens at 98% of the viewport and can start with a side gutter.
        return max(8, round(width * .035)) if window["app_id"] == "local.nagara.Settings" else 8

    def follow_column(self):
        if not self.column_anchor or self.following_column:
            return
        workspace_id, window_id = self.column_anchor
        revision = self.layout_revision
        requested_zone = self.reserved_zone
        self.following_column = True

        def follow():
            workspace = next((entry for entry in query_umbriel("workspaces") if entry["focused"]), None)
            if (revision == self.layout_revision and workspace and workspace["id"] == workspace_id
                    and workspace["layout"] == "scrolling" and workspace["focused_window"] == window_id):
                query_umbriel("action", action="column-center")

        def finish(_result, _error):
            self.following_column = False
            if self.get_visible() and requested_zone != self.reserved_zone:
                self.follow_column()

        run_background(follow, finish)

    def slide_finished(self):
        if self.requested_open and self.column_anchor:
            if self.layout_timer:
                GLib.source_remove(self.layout_timer)
            self.layout_timer = GLib.timeout_add(LAYOUT_CHECK_INTERVAL, self.align_workspace, True, 15)
        elif not self.requested_open and not self.close_idle:
            self.close_idle = GLib.idle_add(self.finish_closing)

    @staticmethod
    def read_workspace():
        layer = next((entry for entry in query_umbriel("layers")
                      if entry["pid"] == os.getpid() and entry["namespace"] == "launcher"), None)
        if not layer or not layer["mapped"]:
            return None, None, None
        output = next(entry for entry in query_umbriel("outputs") if entry["name"] == layer["output"])
        workspace = next((entry for entry in query_umbriel("workspaces")
                          if entry["output"] == layer["output"] and entry["focused"]), None)
        return layer, output["usable_area"], workspace

    def align_workspace(self, opened, attempts):
        self.layout_timer = 0
        revision = self.layout_revision
        restore = bool(self.shifted_windows)

        def read_layout():
            zone = SIDEBAR_ZONE if opened else 0
            layer, area, workspace = self.read_workspace()
            if not layer:
                return None

            if opened and workspace and workspace["layout"] == "stacking":
                # The compositor can animate free windows towards the final inset in one move.
                left = layer["x"] + SIDEBAR_ZONE
                area = {**area, "x": left, "width": area["x"] + area["width"] - left}
            elif (layer["exclusive_zone"] != zone
                  or area["x"] != layer["x"] + (zone if opened else -LEFT_MARGIN)):
                return None
            multiple = workspace and workspace["window_count"] >= 2
            windows = query_umbriel("windows") if multiple or restore else []
            gap = (query_umbriel("config-get", args=["layout.gap"])["value"]
                   if multiple and workspace["layout"] == "scrolling" else 0)
            return area, windows, workspace, gap

        def finish(snapshot, error):
            if revision == self.layout_revision:
                self.apply_alignment(opened, attempts, snapshot, error)

        run_background(read_layout, finish)
        return GLib.SOURCE_REMOVE

    def apply_alignment(self, opened, attempts, snapshot, error):
        try:
            if error:
                raise error
            if snapshot is None:
                return self.retry_layout(opened, attempts)
            area, windows, workspace, gap = snapshot
            if not opened and self.shifted_windows:
                self.restore_stacking(windows)
            if not workspace or workspace["window_count"] < 2:
                return GLib.SOURCE_REMOVE
            if workspace["layout"] == "stacking" and opened:
                self.shift_stacking(windows, workspace, area)
                return GLib.SOURCE_REMOVE
            if workspace["layout"] != "scrolling":
                return GLib.SOURCE_REMOVE
            window = next((entry for entry in windows if entry["id"] == workspace["focused_window"]), None)
            if not window or window["floating"] or window["fullscreen"]:
                return GLib.SOURCE_REMOVE
            if window["maximized_to_edges"]:
                gap = 0
            expected_x = area["x"] + (area["width"] - window["w"]) / 2
            expected_width = area["width"] - 2 * gap
            previous_width = expected_width + (1 if opened else -1) * (SIDEBAR_ZONE + LEFT_MARGIN)
            tolerance = self.column_width_tolerance(window, area["width"])
            if abs(previous_width - window["w"]) <= tolerance:
                return self.retry_layout(opened, attempts)
            if abs(expected_width - window["w"]) <= tolerance and abs(expected_x - window["x"]) > 8:
                query_umbriel("action", action="column-center")
        except (OSError, ValueError, StopIteration, subprocess.SubprocessError) as error:
            logging.warning("Não foi possível alinhar o workspace do Umbriel: %s", error)
            return self.retry_layout(opened, attempts)
        finally:
            if not opened and not self.layout_timer:
                self.destroy()
        return GLib.SOURCE_REMOVE

    def retry_layout(self, opened, attempts):
        if attempts > 1:
            self.layout_timer = GLib.timeout_add(LAYOUT_CHECK_INTERVAL, self.align_workspace,
                                                 opened, attempts - 1)
        return GLib.SOURCE_REMOVE

    @staticmethod
    def move_float(window, dx):
        try:
            query_umbriel("action", action="window-move-by", window=window["id"], dx=dx, dy=0)
        except (OSError, ValueError) as error:
            logging.warning("Não foi possível deslocar a janela do Umbriel: %s", error)

    def shift_stacking(self, windows, workspace, area):
        if self.shifted_windows:
            return
        floats = [window for window in windows
                  if window["workspace"] == workspace["id"] and window["floating"] and window["visible"]
                  and not any(window.get(state) for state in ("pinned", "fullscreen", "maximized",
                                                              "minimized", "scratchpad", "parent", "region"))]
        if not floats:
            return
        left, right = area["x"], area["x"] + area["width"]
        required = left - min(window["x"] for window in floats)
        # Keep a reachable part of each window, as the compositor does for floating windows.
        available = min(right - window["x"] - max(10, min(75, window["w"] // 4)) for window in floats)
        delta = min(required, available)
        if delta > 0:
            for window in floats:
                self.shifted_windows[window["id"]] = (window, delta)
                self.move_float(window, delta)

    def restore_stacking(self, windows, reserved_left=None):
        for window in windows:
            saved = self.shifted_windows.get(window["id"])
            if saved is None:
                continue
            original, delta = saved
            visible_width = max(10, min(75, original["w"] // 4))
            if reserved_left is not None and original["x"] + original["w"] - visible_width < reserved_left:
                continue
            self.shifted_windows.pop(window["id"])
            if (window["x"] == original["x"] + delta
                    and all(window[key] == original[key] for key in
                            ("y", "w", "h", "workspace", "floating", "fullscreen", "maximized", "region"))):
                self.move_float(window, -delta)
        if reserved_left is None:
            self.shifted_windows.clear()

    def finish_closing(self):
        self.close_idle = 0
        if self.layered:
            GtkLayerShell.set_exclusive_zone(self, 0)
            GtkLayerShell.set_keyboard_mode(self, GtkLayerShell.KeyboardMode.NONE)
            if os.environ.get("UMBRIEL_SOCKET"):
                self.layout_timer = GLib.timeout_add(LAYOUT_CHECK_INTERVAL, self.align_workspace, False, 15)
                return GLib.SOURCE_REMOVE
        self.destroy()
        return GLib.SOURCE_REMOVE

    def keypress(self, _window, event):
        if event.keyval == Gdk.KEY_Escape:
            self.set_open(False)
            return True
        return False

    def cleanup(self, _window):
        self.panel_monitor.set_state(GLib.Variant("s", ""))
        Gtk.StyleContext.remove_provider_for_screen(self.get_screen(), self.provider)
        self.clear_dismiss_surfaces()
        self.layout_revision += 1
        if self.wallpaper_strip:
            self.wallpaper_strip.destroy()
        if self.slide_tick:
            self.remove_tick_callback(self.slide_tick)
        if self.close_idle:
            GLib.source_remove(self.close_idle)
        if self.layout_timer:
            GLib.source_remove(self.layout_timer)
        GLib.source_remove(self.timer)
        for monitor in self.style_monitors:
            monitor.cancel()


def toggle(app):
    if windows := app.get_windows():
        window = windows[0]
        window.set_open(not window.requested_open)
    else:
        window = Dashboard(app)
        window.set_open(True)


if __name__ == "__main__":
    application = Gtk.Application(application_id="local.nagara.Dashboard")
    application.add_action(Gio.SimpleAction.new_stateful("panel-monitor", None, GLib.Variant("s", "")))
    application.timing = Timing(application)
    register_dismiss(application, lambda window: window.set_open(False))
    application.connect("activate", toggle)
    raise SystemExit(application.run(None))
