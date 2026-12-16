"""Proportional monitor arrangement drawn in logical pixels."""

from math import pi

from gi.repository import Gdk, Gtk, Pango, PangoCairo

from preferences import output_positions


class MonitorLayout(Gtk.DrawingArea):
    def __init__(self, changed):
        super().__init__(height_request=246)
        self.get_accessible().set_name("Disposição dos monitores")
        self.outputs = {}
        self.positions = {}
        self.selected = None
        self.drag = None
        self.changed = changed
        self.add_events(Gdk.EventMask.BUTTON_PRESS_MASK | Gdk.EventMask.BUTTON_RELEASE_MASK
                        | Gdk.EventMask.POINTER_MOTION_MASK)
        self.connect("draw", self.draw_map)
        self.connect("button-press-event", self.press)
        self.connect("motion-notify-event", self.motion)
        self.connect("button-release-event", self.release)

    def load(self, outputs, selected=None):
        self.outputs = outputs
        self.positions = output_positions(outputs)
        self.selected = selected if selected in outputs else next(iter(outputs), None)
        self.drag = None
        self.queue_draw()

    def transform(self):
        width, height = self.get_allocated_width(), self.get_allocated_height()
        if not self.positions:
            return 1, 0, 0
        left = min(x for x, _ in self.positions.values())
        top = min(y for _, y in self.positions.values())
        right = max(x + self.outputs[name]["logical_size"]["width"]
                    for name, (x, _) in self.positions.items())
        bottom = max(y + self.outputs[name]["logical_size"]["height"]
                     for name, (_, y) in self.positions.items())
        scale = min(max(1, width - 64) / (right - left), max(1, height - 46) / (bottom - top))
        return scale, (width - (right + left) * scale) / 2, (height - (bottom + top) * scale) / 2

    def rect(self, name, transform):
        scale, x_offset, y_offset = transform
        x, y = self.positions[name]
        size = self.outputs[name]["logical_size"]
        return x * scale + x_offset, y * scale + y_offset, size["width"] * scale, size["height"] * scale

    def color(self, cr, key, alpha=1):
        found, color = self.get_style_context().lookup_color("panel_" + key)
        if not found:
            color = self.get_style_context().get_color(Gtk.StateFlags.NORMAL)
        cr.set_source_rgba(color.red, color.green, color.blue, alpha)

    def center_text(self, cr, text, x, y, w, font, color):
        layout = self.create_pango_layout(text)
        layout.set_font_description(Pango.FontDescription.from_string(font))
        layout.set_width(max(1, int(w - 18)) * Pango.SCALE)
        layout.set_alignment(Pango.Alignment.CENTER)
        layout.set_ellipsize(Pango.EllipsizeMode.END)
        self.color(cr, color)
        cr.move_to(x + 9, y)
        PangoCairo.show_layout(cr, layout)

    def draw_map(self, _widget, cr):
        width, height = self.get_allocated_width(), self.get_allocated_height()
        for y in range(12, height, 14):
            for x in range(12, width, 14):
                cr.new_sub_path()
                cr.arc(x, y, .75, 0, 2 * pi)
        self.color(cr, "fg", .14)
        cr.fill()
        if not self.outputs:
            self.center_text(cr, "Nenhum monitor ativo", 0, height / 2, width, "Sans 11", "fg")
            return False
        transform = self.drag[-1] if self.drag else self.transform()
        for name in sorted(self.outputs, key=lambda item: item == self.selected):
            x, y, w, h = self.rect(name, transform)
            radius = min(9, w / 2, h / 2)
            cr.new_sub_path()
            for cx, cy, a in ((x+w-radius, y+radius, -pi/2), (x+w-radius, y+h-radius, 0),
                              (x+radius, y+h-radius, pi/2), (x+radius, y+radius, pi)):
                cr.arc(cx, cy, radius, a, a + pi/2)
            cr.close_path()
            self.color(cr, "bg")
            cr.fill_preserve()
            active = name == self.selected
            self.color(cr, "accent" if active else "fg", .21 if active else .075)
            cr.fill_preserve()
            self.color(cr, "accent" if active else "fg", .83 if active else .30)
            cr.set_line_width(1.4 if active else 1)
            cr.stroke()
            model = self.outputs[name].get("model") or name
            size = self.outputs[name]["logical_size"]
            if h >= 45:
                self.center_text(cr, model, x, y + h/2 - 18, w, "Sans Bold 12", "fg")
                self.center_text(cr, f"{size['width']} × {size['height']}",
                                 x, y + h/2 + 4, w, "Monospace 9", "accent" if active else "fg")
        return False

    def press(self, _widget, event):
        if event.button != 1:
            return False
        transform = self.transform()
        for name in sorted(self.outputs, key=lambda item: item != self.selected):
            x, y, w, h = self.rect(name, transform)
            if x <= event.x <= x+w and y <= event.y <= y+h:
                self.selected = name
                self.drag = (event.x, event.y, *self.positions[name], transform)
                self.queue_draw()
                self.changed()
                return True
        return False

    def snap(self, x, y, scale):
        width, height = (self.outputs[self.selected]["logical_size"][key] for key in ("width", "height"))
        threshold = min(120, 14 / scale)
        choices = []
        for name, (ox, oy) in self.positions.items():
            if name == self.selected:
                continue
            size = self.outputs[name]["logical_size"]
            ow, oh = size["width"], size["height"]
            for edge in (ox - width, ox + ow):
                if abs(x - edge) <= threshold and y + height > oy and y < oy + oh:
                    alignment = min((oy, oy + oh - height), key=lambda value: abs(value - y))
                    choices.append((abs(x - edge), edge, alignment if abs(alignment-y) <= threshold else y))
            for edge in (oy - height, oy + oh):
                if abs(y - edge) <= threshold and x + width > ox and x < ox + ow:
                    alignment = min((ox, ox + ow - width), key=lambda value: abs(value - x))
                    choices.append((abs(y - edge), alignment if abs(alignment-x) <= threshold else x, edge))
        if choices:
            _, x, y = min(choices)
        return x, y

    def motion(self, _widget, event):
        if not self.drag:
            return False
        x, y, left, top, transform = self.drag
        scale = transform[0]
        if abs(event.x - x) + abs(event.y - y) < 2:
            return True
        new_position = self.snap(round(left + (event.x-x) / scale),
                                 round(top + (event.y-y) / scale), scale)
        self.positions[self.selected] = tuple(max(-32768, min(32767, value)) for value in new_position)
        self.changed()
        self.queue_draw()
        return True

    def release(self, _widget, event):
        if event.button != 1 or not self.drag:
            return False
        self.drag = None
        self.queue_draw()
        return True
