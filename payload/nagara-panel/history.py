#!/usr/bin/python
"""Clipboard and notification history windows for Nagara."""

from html import unescape
from pathlib import Path
import re
import subprocess
import sys

import gi
gi.require_version("Gdk", "3.0")
gi.require_version("GdkPixbuf", "2.0")
gi.require_version("Gtk", "3.0")
gi.require_version("GtkLayerShell", "0.1")
from gi.repository import Gdk, GdkPixbuf, Gio, GLib, Gtk, GtkLayerShell, Pango

from theme import load_style
from runtime import register_dismiss


PAGE_SIZE = 75
THUMBNAIL_WIDTH = 72
THUMBNAIL_HEIGHT = 48
STYLESHEET = Path(__file__).with_name("history.css")
MODE = sys.argv[1]


def label(text, css_class, lines=1):
    widget = Gtk.Label(label=text, xalign=0, ellipsize=Pango.EllipsizeMode.END)
    widget.set_line_wrap(lines > 1)
    widget.set_line_wrap_mode(Pango.WrapMode.WORD_CHAR)
    widget.set_lines(lines)
    widget.get_style_context().add_class(css_class)
    return widget


def clip_entries():
    listing = subprocess.check_output(("cliphist", "list"), text=True, errors="replace", timeout=3)
    for item in listing.splitlines():
        key, _, preview = item.partition("\t")
        if not key.isdecimal():
            continue
        binary = preview.startswith("[[ binary data")
        image_format = ""
        if preview.startswith("RIFF") and "WEBP" in preview[4:12]:
            image_format = "WebP"
        elif preview[4:12] in ("ftypavif", "ftypavis"):
            image_format = "AVIF"
        name = "Item copiado"
        icon = "edit-paste-symbolic"
        if binary or image_format:
            image = image_format or re.search(r"\b(png|jpe?g|webp|gif|bmp|tiff?|avif|ico|svg)\b", preview, re.I)
            name = "Imagem copiada" if image else "Arquivo copiado"
            icon = "image-x-generic-symbolic" if image else "text-x-generic-symbolic"
            details = image_format or preview.removeprefix("[[ binary data").removesuffix("]]").strip()
            yield key, icon, name, details
        else:
            yield key, icon, preview or name, ""


def plain(text):
    return unescape(re.sub(r"</?(?:b|i|u|a|img)\b[^>]*>", "", text, flags=re.I)).strip()


def notifications():
    bus = Gio.bus_get_sync(Gio.BusType.SESSION)
    seen = set()
    for method in ("ListNotifications", "ListHistory"):
        result = bus.call_sync("org.freedesktop.Notifications", "/fr/emersion/Mako",
                               "fr.emersion.Mako", method, None, GLib.VariantType("(aa{sv})"),
                               Gio.DBusCallFlags.NONE, 1500, None)
        for message in result.unpack()[0]:
            if message["id"] in seen:
                continue
            seen.add(message["id"])
            app = message.get("app-name") or "Notificação"
            title = plain(message.get("summary", "")) or app
            body = plain(message.get("body", ""))
            yield app, "preferences-system-notifications-symbolic", title, body


class History(Gtk.ApplicationWindow):
    def __init__(self, app):
        self.clipboard = MODE == "clipboard"
        title = "Área de transferência" if self.clipboard else "Notificações"
        super().__init__(application=app, title=title)
        self.set_name("nagara-history")
        self.get_style_context().add_class(MODE)
        self.set_decorated(False)
        self.set_resizable(False)
        if GtkLayerShell.is_supported():
            GtkLayerShell.init_for_window(self)
            GtkLayerShell.set_namespace(self, "launcher")
            GtkLayerShell.set_layer(self, GtkLayerShell.Layer.OVERLAY)
            GtkLayerShell.set_keyboard_mode(self, GtkLayerShell.KeyboardMode.EXCLUSIVE)
            if not self.clipboard:
                for edge, margin in ((GtkLayerShell.Edge.TOP, 40), (GtkLayerShell.Edge.RIGHT, 10)):
                    GtkLayerShell.set_anchor(self, edge, True)
                    GtkLayerShell.set_margin(self, edge, margin)
        else:
            self.set_position(Gtk.WindowPosition.CENTER)

        provider = Gtk.CssProvider()
        Gtk.StyleContext.add_provider_for_screen(self.get_screen(), provider,
                                                Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)
        load_style(provider, STYLESHEET)
        frame = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=0 if self.clipboard else 11)
        frame.set_size_request(520 if self.clipboard else 398, -1)
        frame.get_style_context().add_class("history-frame")
        self.add(frame)
        if self.clipboard:
            self.search_bar = Gtk.SearchBar()
            self.search = Gtk.SearchEntry(placeholder_text="Buscar no histórico", hexpand=True)
            self.search_bar.add(self.search)
            self.search_bar.connect_entry(self.search)
            self.search.connect("changed", self.search_changed)
            self.search.connect("activate", self.activate_first)
            frame.add(self.search_bar)
        else:
            header = Gtk.Box(spacing=10)
            header.pack_start(label(title, "history-heading"), True, True, 0)
            close = Gtk.Button.new_from_icon_name("window-close-symbolic", Gtk.IconSize.MENU)
            close.get_accessible().set_name("Fechar notificações")
            close.connect("clicked", lambda _button: self.close())
            header.pack_end(close, False, False, 0)
            frame.add(header)

        self.listing = Gtk.ListBox()
        self.listing.set_selection_mode(Gtk.SelectionMode.SINGLE if self.clipboard else Gtk.SelectionMode.NONE)
        if self.clipboard:
            self.listing.connect("row-activated", self.copy)
        scroll = Gtk.ScrolledWindow()
        scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        scroll.set_min_content_height(340)
        scroll.add(self.listing)
        scroll.connect("edge-reached", self.reached)
        if self.clipboard:
            self.thumbnail_cache = {}
            self.thumbnail_process = None
            self.thumbnail_cancel = Gio.Cancellable()
            self.scroll_position = scroll.get_vadjustment()
            self.scroll_position.connect("value-changed", self.load_visible_thumbnails)
            self.listing.connect("size-allocate", self.load_visible_thumbnails)
            self.listing.connect("map", self.load_visible_thumbnails)
            self.connect("destroy", self.cancel_thumbnails)
        frame.add(scroll)
        self.empty = Gtk.Label()
        self.empty.get_style_context().add_class("history-empty")
        self.listing.set_placeholder(self.empty)
        self.empty.show()
        self.error = False
        try:
            self.entries = list(clip_entries() if self.clipboard else notifications())
        except (OSError, subprocess.SubprocessError, GLib.Error):
            self.entries = []
            self.error = True
        self.filter()
        if self.clipboard:
            self.search_bar.connect("notify::search-mode-enabled", self.search_mode_changed)
            self.search_mode_changed(self.search_bar)
        self.connect("key-press-event", self.keypress)

    def search_changed(self, entry):
        self.filter()
        if not entry.get_text() and self.search_bar.get_search_mode():
            self.search_bar.set_search_mode(False)

    def search_mode_changed(self, bar, *_):
        if not bar.get_search_mode():
            self.set_focus(self.listing.get_row_at_index(0))

    def filter(self, *_):
        for row in self.listing.get_children():
            self.listing.remove(row)
        query = self.search.get_text().strip().casefold() if self.clipboard else ""
        self.matches = [item for item in self.entries if query in " ".join(item[2:]).casefold()]
        self.visible_count = 0
        if self.error:
            text = "Histórico indisponível"
        elif query:
            text = "Nenhum item encontrado"
        else:
            text = "Nenhum item copiado" if self.clipboard else "Nenhuma notificação"
        self.empty.set_text(text)
        self.append_page()

    def reached(self, _scroll, edge):
        if edge == Gtk.PositionType.BOTTOM:
            self.append_page()

    def append_page(self):
        page = self.matches[self.visible_count:self.visible_count + PAGE_SIZE]
        self.visible_count += len(page)
        for key, icon, title, body in page:
            row = Gtk.ListBoxRow(selectable=self.clipboard, activatable=self.clipboard)
            row.history_id = key
            card = Gtk.Box(spacing=11)
            card.get_style_context().add_class("history-item")
            image = Gtk.Image.new_from_icon_name(icon, Gtk.IconSize.MENU)
            image.get_style_context().add_class("history-icon")
            image.set_valign(Gtk.Align.START if not self.clipboard else Gtk.Align.CENTER)
            row.thumbnail = None
            if self.clipboard and icon == "image-x-generic-symbolic":
                row.thumbnail = image
                image.get_style_context().add_class("history-thumbnail")
                image.set_size_request(THUMBNAIL_WIDTH, THUMBNAIL_HEIGHT)
                if pixbuf := self.thumbnail_cache.get(key):
                    image.set_from_pixbuf(pixbuf)
            card.pack_start(image, False, False, 0)
            details = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4)
            if not self.clipboard:
                details.add(label(key, "history-app"))
            details.add(label(title, "history-title", 2 if self.clipboard else 1))
            if body:
                details.add(label(body, "history-body", 3))
            card.pack_start(details, True, True, 0)
            row.add(card)
            self.listing.add(row)
            row.show_all()

    def load_visible_thumbnails(self, *_):
        if self.thumbnail_process or self.thumbnail_cancel.is_cancelled() or not self.listing.get_mapped():
            return
        top = int(self.scroll_position.get_value())
        bottom = top + self.scroll_position.get_page_size()
        row = self.listing.get_row_at_y(top)
        while row and row.get_allocation().y < bottom:
            if row.thumbnail is not None and row.history_id not in self.thumbnail_cache:
                try:
                    process = Gio.Subprocess.new(("cliphist", "decode", row.history_id),
                                                 Gio.SubprocessFlags.STDOUT_PIPE |
                                                 Gio.SubprocessFlags.STDERR_SILENCE)
                except GLib.Error:
                    self.thumbnail_cache[row.history_id] = None
                else:
                    self.thumbnail_process = process
                    GdkPixbuf.Pixbuf.new_from_stream_at_scale_async(
                        process.get_stdout_pipe(), THUMBNAIL_WIDTH, THUMBNAIL_HEIGHT, True,
                        self.thumbnail_cancel, self.thumbnail_ready, row.history_id)
                    return
            row = self.listing.get_row_at_index(row.get_index() + 1)

    def thumbnail_ready(self, stream, result, key):
        self.thumbnail_process = None
        try:
            pixbuf = GdkPixbuf.Pixbuf.new_from_stream_finish(result)
        except GLib.Error:
            pixbuf = None
        finally:
            stream.close(None)
        if self.thumbnail_cancel.is_cancelled():
            return
        self.thumbnail_cache[key] = pixbuf
        if pixbuf is not None:
            for row in self.listing.get_children():
                if row.history_id == key and row.thumbnail is not None:
                    row.thumbnail.set_from_pixbuf(pixbuf)
                    break
        self.load_visible_thumbnails()

    def cancel_thumbnails(self, _window):
        self.thumbnail_cancel.cancel()
        if self.thumbnail_process:
            self.thumbnail_process.force_exit()

    def copy(self, _listing, row):
        try:
            data = subprocess.check_output(("cliphist", "decode"),
                                           input=row.history_id.encode(), timeout=3)
            subprocess.run(("wl-copy",), input=data, check=True, timeout=3)
        except (OSError, subprocess.SubprocessError):
            self.search.set_placeholder_text("Não foi possível copiar este item")
            return
        self.close()

    def activate_first(self, _entry):
        row = self.listing.get_selected_row() or self.listing.get_row_at_index(0)
        if row is not None:
            self.copy(self.listing, row)

    def keypress(self, _window, event):
        if event.keyval == Gdk.KEY_Escape:
            if self.clipboard and self.search_bar.get_search_mode():
                self.search_bar.set_search_mode(False)
            else:
                self.close()
            return True
        if self.clipboard and self.search.has_focus() and event.keyval == Gdk.KEY_Down:
            if first := self.listing.get_row_at_index(0):
                self.listing.select_row(first)
                first.grab_focus()
                return True
        return self.clipboard and self.search_bar.handle_event(event)


def toggle(app):
    if windows := app.get_windows():
        windows[0].close()
    else:
        History(app).show_all()


app_id = "local.nagara.Clipboard" if MODE == "clipboard" else "local.nagara.Notifications"
application = Gtk.Application(application_id=app_id)
register_dismiss(application, lambda window: window.close())
application.connect("activate", toggle)
raise SystemExit(application.run([sys.argv[0]]))
