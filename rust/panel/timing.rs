use super::{accessible, column, icon, row, style};
use gtk::{gio, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    ffi::OsStr,
    rc::Rc,
    time::{Duration, Instant},
};

#[derive(Copy, Clone, Eq, PartialEq)]
enum Mode {
    Stopwatch,
    Timer,
}

pub struct Timing {
    app: glib::WeakRef<gtk::Application>,
    hold: RefCell<Option<gio::ApplicationHoldGuard>>,
    elapsed: Cell<Duration>,
    started: Cell<Option<Instant>>,
    duration: Cell<u32>,
    remaining: Cell<Option<Duration>>,
    deadline: Cell<Option<Instant>>,
    wakeup: RefCell<Option<glib::SourceId>>,
    finished: Cell<bool>,
}

impl Timing {
    pub fn new(app: &gtk::Application) -> Rc<Self> {
        Rc::new(Self {
            app: app.downgrade(),
            hold: RefCell::new(None),
            elapsed: Cell::new(Duration::ZERO),
            started: Cell::new(None),
            duration: Cell::new(300),
            remaining: Cell::new(None),
            deadline: Cell::new(None),
            wakeup: RefCell::new(None),
            finished: Cell::new(false),
        })
    }

    fn sync(&self) {
        let active = self.started.get().is_some()
            || !self.elapsed.get().is_zero()
            || self.remaining.get().is_some();
        if active && self.hold.borrow().is_none() {
            self.hold.replace(self.app.upgrade().map(|app| app.hold()));
        } else if !active {
            self.hold.take();
        }
    }

    fn elapsed(&self) -> Duration {
        self.elapsed.get()
            + self
                .started
                .get()
                .map_or(Duration::ZERO, |start| start.elapsed())
    }

    fn remaining(&self) -> Option<Duration> {
        self.deadline
            .get()
            .map(|end| end.saturating_duration_since(Instant::now()))
            .or(self.remaining.get())
    }

    fn toggle(self: &Rc<Self>, mode: Mode, requested: u32) {
        match mode {
            Mode::Stopwatch if self.started.get().is_some() => {
                self.elapsed.set(self.elapsed());
                self.started.set(None);
            }
            Mode::Stopwatch => self.started.set(Some(Instant::now())),
            Mode::Timer if self.deadline.get().is_some() => {
                self.remaining.set(self.remaining());
                self.deadline.set(None);
                if let Some(source) = self.wakeup.take() {
                    source.remove();
                }
            }
            Mode::Timer => {
                let remaining = match self.remaining.get() {
                    Some(remaining) => remaining,
                    None if requested == 0 => return,
                    None => {
                        self.duration.set(requested);
                        Duration::from_secs(u64::from(requested))
                    }
                };
                self.finished.set(false);
                self.remaining.set(Some(remaining));
                self.deadline.set(Some(Instant::now() + remaining));
                let weak = Rc::downgrade(self);
                self.wakeup.replace(Some(glib::timeout_add_local_once(
                    remaining.max(Duration::from_millis(1)),
                    move || {
                        if let Some(timing) = weak.upgrade() {
                            timing.finish();
                        }
                    },
                )));
            }
        }
        self.sync();
    }

    fn reset(&self, mode: Mode) {
        match mode {
            Mode::Stopwatch => {
                self.elapsed.set(Duration::ZERO);
                self.started.set(None);
            }
            Mode::Timer => {
                if let Some(source) = self.wakeup.take() {
                    source.remove();
                }
                self.deadline.set(None);
                self.remaining.set(None);
                self.finished.set(false);
            }
        }
        self.sync();
    }

    fn finish(&self) {
        self.wakeup.take();
        self.deadline.set(None);
        self.remaining.set(None);
        self.finished.set(true);
        if let Err(error) = gio::Subprocess::newv(
            &[
                "notify-send",
                "--app-name=Nagara",
                "Tempo esgotado",
                "O temporizador do menu lateral terminou.",
            ]
            .map(OsStr::new),
            gio::SubprocessFlags::NONE,
        ) {
            eprintln!("Temporizador: {error}");
        }
        self.sync();
    }
}

fn time_label(seconds: u64) -> String {
    format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        (seconds / 60) % 60,
        seconds % 60
    )
}

struct Controls {
    display: gtk::Label,
    toggle: gtk::Button,
    symbol: gtk::Image,
    clear: gtk::Button,
}

impl Controls {
    fn new(parent: &gtk::Box) -> Self {
        let display = style(gtk::Label::new(None), "timing-value");
        parent.add(&display);
        let controls = row(6);
        controls.set_homogeneous(true);
        let (toggle, symbol) = icon("media-playback-start-symbolic", "Iniciar", "timing-control");
        let (clear, _) = icon("view-refresh-symbolic", "Zerar", "timing-control");
        controls.add(&toggle);
        controls.add(&clear);
        parent.add(&controls);
        Self {
            display,
            toggle,
            symbol,
            clear,
        }
    }

    fn update(&self, running: bool, paused: bool, text: &str) {
        self.display.set_text(text);
        let (symbol, title) = if running {
            ("media-playback-pause-symbolic", "Pausar")
        } else if paused {
            ("media-playback-start-symbolic", "Retomar")
        } else {
            ("media-playback-start-symbolic", "Iniciar")
        };
        self.symbol
            .set_from_icon_name(Some(symbol), gtk::IconSize::Menu);
        accessible(&self.toggle, title);
    }
}

fn input(parent: &gtk::Box, name: &str, unit: &str, max: f64, value: u32) -> gtk::SpinButton {
    let field = column(3);
    field.add(&gtk::Label::new(Some(unit)));
    let spin = gtk::SpinButton::with_range(0.0, max, 1.0);
    spin.set_numeric(true);
    spin.set_value(f64::from(value));
    accessible(&spin, name);
    field.add(&spin);
    parent.add(&field);
    spin
}

struct Card {
    mode: Cell<Option<Mode>>,
    tick: RefCell<Option<glib::SourceId>>,
    timing: Rc<Timing>,
    stopwatch: Controls,
    timer: Controls,
    minutes: gtk::SpinButton,
    seconds: gtk::SpinButton,
    stopwatch_mode: gtk::Button,
    timer_mode: gtk::Button,
    revealer: gtk::Revealer,
    stack: gtk::Stack,
}

impl Card {
    fn duration(&self) -> u32 {
        (self.minutes.value_as_int() * 60 + self.seconds.value_as_int()) as u32
    }

    fn select(self: &Rc<Self>, requested: Mode) {
        let selected = (self.mode.get() != Some(requested)).then_some(requested);
        self.mode.set(selected);
        for (mode, button, name) in [
            (Mode::Stopwatch, &self.stopwatch_mode, "stopwatch"),
            (Mode::Timer, &self.timer_mode, "timer"),
        ] {
            if selected == Some(mode) {
                self.stack.set_visible_child_name(name);
                button.style_context().add_class("timing-active");
            } else {
                button.style_context().remove_class("timing-active");
            }
        }
        self.revealer.set_reveal_child(selected.is_some());
        self.stop_tick();
        self.refresh();
        if selected.is_some() {
            let weak = Rc::downgrade(self);
            self.tick.replace(Some(glib::timeout_add_local(
                Duration::from_millis(200),
                move || {
                    if let Some(card) = weak.upgrade() {
                        card.refresh();
                        glib::ControlFlow::Continue
                    } else {
                        glib::ControlFlow::Break
                    }
                },
            )));
        }
    }

    fn refresh(&self) {
        let stopwatch = self.timing.elapsed().as_secs();
        self.stopwatch.update(
            self.timing.started.get().is_some(),
            stopwatch > 0,
            &time_label(stopwatch),
        );
        let remaining = self.timing.remaining();
        let editable = remaining.is_none();
        self.minutes.set_sensitive(editable);
        self.seconds.set_sensitive(editable);
        self.timer
            .toggle
            .set_sensitive(!editable || self.duration() > 0);
        let text = if self.timing.finished.get() {
            "Tempo esgotado".into()
        } else {
            time_label(remaining.map_or(u64::from(self.duration()), |left| {
                left.as_secs_f64().ceil() as u64
            }))
        };
        self.timer
            .update(self.timing.deadline.get().is_some(), !editable, &text);
    }

    fn stop_tick(&self) {
        if let Some(source) = self.tick.take() {
            source.remove();
        }
    }
}

pub fn card(timing: Rc<Timing>) -> gtk::Box {
    let root = style(style(column(0), "card"), "timing-card");
    let options = row(0);
    options.set_margin_top(3);
    options.set_margin_bottom(3);
    options.set_margin_start(3);
    options.set_margin_end(3);
    options.set_homogeneous(true);
    let (stopwatch_mode, _) = icon("document-open-recent-symbolic", "Cronômetro", "timing-mode");
    let (timer_mode, _) = icon("alarm-symbolic", "Temporizador", "timing-mode");
    for button in [&stopwatch_mode, &timer_mode] {
        button.set_focus_on_click(false);
        options.add(button);
    }
    root.add(&options);

    let revealer = gtk::Revealer::new();
    revealer.set_transition_type(gtk::RevealerTransitionType::SlideDown);
    revealer.set_transition_duration(150);
    root.add(&revealer);
    let stack = gtk::Stack::new();
    stack.set_vhomogeneous(false);
    stack.set_margin_top(4);
    stack.set_margin_bottom(9);
    stack.set_margin_start(9);
    stack.set_margin_end(9);
    revealer.add(&stack);
    let stopwatch_widget = column(6);
    let stopwatch = Controls::new(&stopwatch_widget);
    stack.add_named(&stopwatch_widget, "stopwatch");
    let timer_widget = column(6);
    let fields = row(8);
    fields.set_homogeneous(true);
    let duration = timing.duration.get();
    let minutes = input(&fields, "Minutos", "min", 999.0, duration / 60);
    let seconds = input(&fields, "Segundos", "s", 59.0, duration % 60);
    let timer = Controls::new(&timer_widget);
    timer_widget.pack_start(&fields, false, false, 0);
    timer_widget.reorder_child(&fields, 1);
    stack.add_named(&timer_widget, "timer");

    let ui = Rc::new(Card {
        mode: Cell::new(None),
        tick: RefCell::new(None),
        timing,
        stopwatch,
        timer,
        minutes,
        seconds,
        stopwatch_mode,
        timer_mode,
        revealer,
        stack,
    });
    for (mode, mode_button, controls) in [
        (Mode::Stopwatch, &ui.stopwatch_mode, &ui.stopwatch),
        (Mode::Timer, &ui.timer_mode, &ui.timer),
    ] {
        let weak = Rc::downgrade(&ui);
        mode_button.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                ui.select(mode);
            }
        });
        let weak = Rc::downgrade(&ui);
        controls.toggle.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                ui.timing.toggle(mode, ui.duration());
                ui.refresh();
            }
        });
        let weak = Rc::downgrade(&ui);
        controls.clear.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                ui.timing.reset(mode);
                ui.refresh();
            }
        });
    }
    for input in [&ui.minutes, &ui.seconds] {
        let weak = Rc::downgrade(&ui);
        input.connect_value_changed(move |_| {
            if let Some(ui) = weak.upgrade() {
                ui.refresh();
            }
        });
    }
    ui.refresh();
    let lifetime = RefCell::new(Some(ui));
    root.connect_destroy(move |_| {
        if let Some(ui) = lifetime.take() {
            ui.stop_tick();
        }
    });
    root
}

#[cfg(test)]
mod tests {
    use super::time_label;
    #[test]
    fn formats_a_stopwatch_beyond_a_day() {
        assert_eq!(time_label(90_061), "25:01:01");
    }
}
