"""Stopwatch and countdown for the Nagara dashboard."""

import logging
from math import ceil
from time import monotonic

from gi.repository import Gio, GLib, Gtk


def time_label(seconds):
    hours, seconds = divmod(seconds, 3600)
    minutes, seconds = divmod(seconds, 60)
    return f"{hours:02d}:{minutes:02d}:{seconds:02d}"


class Timing:
    def __init__(self, app):
        self.app = app
        self.held = False
        self.stopwatch_elapsed = 0
        self.stopwatch_start = None
        self.timer_duration = 300
        self.timer_remaining = None
        self.timer_deadline = None
        self.timer_source = 0
        self.timer_finished = False

    def sync_lifetime(self):
        active = (self.stopwatch_start is not None or self.stopwatch_elapsed > 0
                  or self.timer_remaining is not None)
        if active != self.held:
            self.held = active
            if active:
                self.app.hold()
            else:
                self.app.release()

    def elapsed(self):
        if self.stopwatch_start is None:
            return self.stopwatch_elapsed
        return self.stopwatch_elapsed + monotonic() - self.stopwatch_start

    def toggle_stopwatch(self):
        if self.stopwatch_start is None:
            self.stopwatch_start = monotonic()
        else:
            self.stopwatch_elapsed = self.elapsed()
            self.stopwatch_start = None
        self.sync_lifetime()

    def reset_stopwatch(self):
        self.stopwatch_elapsed = 0
        self.stopwatch_start = None
        self.sync_lifetime()

    def remaining(self):
        if self.timer_deadline is not None:
            return max(0, self.timer_deadline - monotonic())
        return self.timer_remaining

    def toggle_timer(self, duration):
        if self.timer_deadline is not None:
            self.timer_remaining = self.remaining()
            self.timer_deadline = None
            GLib.source_remove(self.timer_source)
            self.timer_source = 0
        else:
            if self.timer_remaining is None:
                if duration <= 0:
                    return
                self.timer_duration = duration
                self.timer_remaining = duration
            self.timer_finished = False
            self.timer_deadline = monotonic() + self.timer_remaining
            self.timer_source = GLib.timeout_add(ceil(self.timer_remaining * 1000), self.finish_timer)
        self.sync_lifetime()

    def finish_timer(self):
        self.timer_source = 0
        self.timer_deadline = None
        self.timer_remaining = None
        self.timer_finished = True
        try:
            Gio.Subprocess.new(
                ["/usr/bin/notify-send", "--app-name=Nagara", "Tempo esgotado",
                 "O temporizador do menu lateral terminou."], Gio.SubprocessFlags.NONE)
        except GLib.Error as error:
            logging.warning("Não foi possível enviar o aviso do temporizador: %s", error)
        finally:
            self.sync_lifetime()
        return GLib.SOURCE_REMOVE

    def reset_timer(self):
        if self.timer_source:
            GLib.source_remove(self.timer_source)
            self.timer_source = 0
        self.timer_deadline = None
        self.timer_remaining = None
        self.timer_finished = False
        self.sync_lifetime()


class TimingCard(Gtk.Expander):
    def __init__(self, timing):
        super().__init__(label="Cronômetro e temporizador")
        self.timing = timing
        self.tick = 0
        self.get_style_context().add_class("card")
        content = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=7, margin_top=7)
        self.add(content)
        stack = Gtk.Stack()
        switcher = Gtk.StackSwitcher(stack=stack, halign=Gtk.Align.CENTER)
        content.pack_start(switcher, False, False, 0)
        content.pack_start(stack, False, False, 0)

        stopwatch = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
        self.stopwatch_value = self.add_display(stopwatch)
        self.stopwatch_toggle = self.add_controls(
            stopwatch, timing.toggle_stopwatch, timing.reset_stopwatch)
        stack.add_titled(stopwatch, "stopwatch", "Cronômetro")

        timer = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
        self.timer_value = self.add_display(timer)
        inputs = Gtk.Box(spacing=8, homogeneous=True)
        timer.add(inputs)
        minutes, seconds = divmod(timing.timer_duration, 60)
        self.minutes = self.add_input(inputs, "Minutos", 999, minutes)
        self.seconds = self.add_input(inputs, "Segundos", 59, seconds)
        self.timer_toggle = self.add_controls(
            timer, lambda: timing.toggle_timer(self.duration()), timing.reset_timer)
        stack.add_titled(timer, "timer", "Temporizador")
        self.connect("notify::expanded", self.sync_tick)
        self.connect("map", self.sync_tick)
        self.connect("unmap", self.stop_tick)
        self.connect("destroy", self.stop_tick)
        self.refresh()

    @staticmethod
    def add_display(parent):
        display = Gtk.Label()
        display.get_style_context().add_class("timing-value")
        parent.pack_start(display, False, False, 0)
        return display

    def add_controls(self, parent, toggle, reset):
        controls = Gtk.Box(spacing=6, homogeneous=True)
        parent.pack_start(controls, False, False, 0)
        start = Gtk.Button(label="Iniciar")
        clear = Gtk.Button(label="Zerar")
        for button, action in ((start, toggle), (clear, reset)):
            button.get_style_context().add_class("timing-control")
            button.connect("clicked", self.activate_control, action)
            controls.pack_start(button, True, True, 0)
        return start

    def activate_control(self, _button, action):
        action()
        self.refresh()

    def add_input(self, parent, name, maximum, value):
        field = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=3)
        caption = Gtk.Label(label=name)
        spin = Gtk.SpinButton.new_with_range(0, maximum, 1)
        spin.set_numeric(True)
        spin.set_value(value)
        spin.get_accessible().set_name(name)
        spin.connect("value-changed", lambda _spin: self.refresh())
        field.pack_start(caption, False, False, 0)
        field.pack_start(spin, False, False, 0)
        parent.pack_start(field, True, True, 0)
        return spin

    def duration(self):
        return self.minutes.get_value_as_int() * 60 + self.seconds.get_value_as_int()

    def sync_tick(self, *_args):
        if self.get_mapped() and self.get_expanded():
            self.refresh()
            if not self.tick:
                self.tick = GLib.timeout_add(200, self.refresh)
        else:
            self.stop_tick()

    def stop_tick(self, *_args):
        if self.tick:
            GLib.source_remove(self.tick)
            self.tick = 0

    def refresh(self):
        timing = self.timing
        self.stopwatch_value.set_text(time_label(int(timing.elapsed())))
        self.stopwatch_toggle.set_label("Pausar" if timing.stopwatch_start is not None
                                        else "Retomar" if timing.stopwatch_elapsed else "Iniciar")
        remaining = timing.remaining()
        editable = remaining is None
        for field in (self.minutes, self.seconds):
            field.set_sensitive(editable)
        self.timer_toggle.set_sensitive(not editable or self.duration() > 0)
        self.timer_toggle.set_label("Pausar" if timing.timer_deadline is not None
                                    else "Retomar" if not editable else "Iniciar")
        if timing.timer_finished:
            self.timer_value.set_text("Tempo esgotado")
        else:
            self.timer_value.set_text(time_label(self.duration() if editable else ceil(remaining)))
        return GLib.SOURCE_CONTINUE
