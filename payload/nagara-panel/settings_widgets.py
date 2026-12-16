"""Shared GTK controls for the settings pages."""

import unicodedata

from gi.repository import Gtk, Pango


def styled(widget, name):
    widget.get_style_context().add_class(name)
    return widget


def box(horizontal=False, spacing=0, **properties):
    return Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL if horizontal else Gtk.Orientation.VERTICAL,
                   spacing=spacing, **properties)


def label(text="", css=None):
    widget = Gtk.Label(label=text, xalign=0, ellipsize=Pango.EllipsizeMode.END)
    return styled(widget, css) if css else widget


def icon(name, size=18):
    widget = Gtk.Image.new_from_icon_name(name, Gtk.IconSize.MENU)
    widget.set_pixel_size(size)
    return widget


def button(title, action, css="action", symbol=None):
    widget = styled(Gtk.Button(), css)
    if symbol:
        contents = box(True, 7)
        contents.add(icon(symbol, 15))
        if title:
            contents.add(label(title))
        widget.add(contents)
    else:
        widget.set_label(title)
    widget.connect("clicked", lambda _button: action())
    return widget



def folded(text):
    return "".join(c for c in unicodedata.normalize("NFKD", text.casefold())
                   if not unicodedata.combining(c))
