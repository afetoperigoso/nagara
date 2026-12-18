mod environment;
mod media;
mod timing;
mod wallpaper;

use crate::{Paths, Result, theme};
use gtk::{gdk, gio, glib, prelude::*};
use gtk_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::{
    cell::{Cell, RefCell},
    ffi::OsStr,
    rc::Rc,
};

const PANEL_WIDTH: i32 = 286;
const SIDEBAR_ZONE: i32 = PANEL_WIDTH + 10;
const MARGIN: i32 = 9;
const DAYS: [&str; 7] = ["Seg", "Ter", "Qua", "Qui", "Sex", "Sáb", "Dom"];

pub fn run(paths: &Paths) -> Result<i32> {
    gtk::init()?;
    let screen = gdk::Screen::default().ok_or("Tela GTK indisponível")?;
    let app = gtk::Application::new(
        Some("local.nagara.Dashboard"),
        gio::ApplicationFlags::empty(),
    );
    let timing = timing::Timing::new(&app);
    let active = Rc::new(RefCell::new(None::<Rc<Dashboard>>));
    let monitor = gio::SimpleAction::new_stateful("panel-monitor", None, &"".to_variant());
    app.add_action(&monitor);

    let dismiss = gio::SimpleAction::new("dismiss", None);
    dismiss.connect_activate({
        let active = Rc::downgrade(&active);
        move |_, _| {
            if let Some(active) = active.upgrade() {
                let dashboard = active.borrow().clone();
                if let Some(dashboard) = dashboard {
                    dashboard.animate(false);
                }
            }
        }
    });
    app.add_action(&dismiss);

    let paths = Paths {
        root: paths.root.clone(),
        home: paths.home.clone(),
        config: paths.config.clone(),
        state: paths.state.clone(),
    };
    let css = style_provider(&paths)?;
    gtk::StyleContext::add_provider_for_screen(
        &screen,
        &css,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    let paths = Rc::new(paths);
    app.connect_activate({
        let active = active.clone();
        move |app| {
            let open = active.borrow().clone();
            if let Some(dashboard) = open {
                dashboard.animate(!dashboard.open.get());
            } else {
                let dashboard = Dashboard::new(
                    app,
                    paths.clone(),
                    monitor.clone(),
                    timing.clone(),
                    Rc::downgrade(&active),
                );
                active.replace(Some(dashboard.clone()));
                dashboard.start();
            }
        }
    });
    Ok(i32::from(app.run_with_args(&["nagara"])))
}

fn style_provider(paths: &Paths) -> Result<gtk::CssProvider> {
    theme::provider(paths, "style.css", "#nagara-panel .card", None)
}

pub(super) fn style<W: IsA<gtk::Widget>>(widget: W, css: &str) -> W {
    widget.style_context().add_class(css);
    widget
}

pub(super) fn row(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Horizontal, spacing)
}

pub(super) fn column(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, spacing)
}

pub(super) fn accessible<W: IsA<gtk::Widget>>(widget: &W, label: &str) {
    if let Some(object) = widget.accessible() {
        object.set_name(label);
    }
}

pub(super) fn icon(name: &str, title: &str, css: &str) -> (gtk::Button, gtk::Image) {
    let button = style(gtk::Button::new(), css);
    let image = gtk::Image::from_icon_name(Some(name), gtk::IconSize::Menu);
    button.add(&image);
    accessible(&button, title);
    (button, image)
}

pub(super) fn subprocess(
    args: &[impl AsRef<OsStr>],
    ready: impl FnOnce(Option<glib::Bytes>) + 'static,
) {
    let args: Vec<_> = args.iter().map(AsRef::as_ref).collect();
    let flags = gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE;
    match gio::Subprocess::newv(&args, flags) {
        Ok(process) => {
            let child = process.clone();
            process.communicate_async(None, gio::Cancellable::NONE, move |result| {
                ready(
                    result
                        .ok()
                        .filter(|_| child.is_successful())
                        .and_then(|(out, _)| out),
                );
            });
        }
        Err(_) => ready(None),
    }
}

struct Dashboard {
    window: gtk::ApplicationWindow,
    status: gio::SimpleAction,
    layered: bool,
    layout: gtk::Layout,
    clock: gtk::Label,
    date: gtk::Label,
    media: Rc<media::Media>,
    volume: Rc<media::Volume>,
    stats: environment::Stats,
    dismissers: RefCell<Vec<gtk::Window>>,
    progress: Cell<f64>,
    open: Cell<bool>,
    closing: Cell<bool>,
    animation: RefCell<Option<gtk::TickCallbackId>>,
    reserved_zone: Cell<i32>,
    refresh: RefCell<Option<glib::SourceId>>,
    active: std::rc::Weak<RefCell<Option<Rc<Dashboard>>>>,
    paths: Rc<Paths>,
    workspaces: Rc<environment::WorkspaceEffects>,
    providers: RefCell<Option<gtk::CssProvider>>,
    monitors: RefCell<Vec<gio::FileMonitor>>,
    wallpaper: Option<Rc<wallpaper::Strip>>,
}

impl Dashboard {
    fn new(
        app: &gtk::Application,
        paths: Rc<Paths>,
        status: gio::SimpleAction,
        timing: Rc<timing::Timing>,
        active: std::rc::Weak<RefCell<Option<Rc<Dashboard>>>>,
    ) -> Rc<Self> {
        let window = gtk::ApplicationWindow::builder()
            .application(app)
            .title("Painel Nagara")
            .decorated(false)
            .build();
        window.set_widget_name("nagara-panel");
        if let Some(visual) = WidgetExt::screen(&window).and_then(|screen| screen.rgba_visual()) {
            window.set_visual(Some(&visual));
        }
        let layered = gtk_layer_shell::is_supported();
        let workspace = environment::focused_output();
        let mut strip = None;
        if layered {
            window.init_layer_shell();
            window.set_namespace("launcher");
            window.set_layer(Layer::Overlay);
            window.set_keyboard_mode(KeyboardMode::OnDemand);
            for (edge, margin) in [(Edge::Left, MARGIN), (Edge::Top, 8), (Edge::Bottom, 8)] {
                window.set_anchor(edge, true);
                window.set_layer_shell_margin(edge, margin);
            }
            window.set_exclusive_zone(0);
            if let Some((x, y)) = workspace.as_ref().map(|value| value.position) {
                let display = window.display();
                if let Some(monitor) = (0..display.n_monitors())
                    .filter_map(|index| display.monitor(index))
                    .find(|monitor| {
                        let geometry = monitor.geometry();
                        (geometry.x(), geometry.y()) == (x, y)
                    })
                {
                    window.set_monitor(&monitor);
                    if let Some(output) = workspace.as_ref().filter(|output| output.wants_strip()) {
                        strip = wallpaper::Strip::new(
                            &monitor,
                            &output.name,
                            &paths.state.join("endeavouros/settings.json"),
                        );
                    }
                }
            }
        } else {
            window.set_default_size(PANEL_WIDTH, 820);
        }
        let layout = gtk::Layout::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        layout.set_size((PANEL_WIDTH * 2) as u32, 1);
        layout.set_size_request(PANEL_WIDTH, -1);
        window.add(&layout);

        let body = style(column(8), "panel-frame");
        layout.put(&body, 0, 0);
        let scroller = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        let cards = style(column(8), "cards");
        cards.set_valign(gtk::Align::Start);
        scroller.add(&cards);
        body.pack_start(&scroller, true, true, 0);

        let clock_button = style(style(gtk::Button::new(), "card"), "clock-card");
        accessible(&clock_button, "Fechar menu lateral");
        let header = row(0);
        let clock = style(gtk::Label::new(None), "clock");
        header.pack_start(&clock, false, false, 0);
        let date = style(gtk::Label::new(None), "date");
        date.set_justify(gtk::Justification::Center);
        header.pack_end(&date, false, false, 0);
        clock_button.add(&header);
        cards.add(&clock_button);
        cards.add(&timing::card(timing));
        cards.add(&environment::calendar());
        let apps = style(column(8), "card");
        cards.add(&apps);

        let media = media::Media::new();
        cards.add(&media.widget);
        let stats = environment::Stats::new();
        cards.add(&stats.widget);

        let footer = column(8);
        let volume = media::Volume::new();
        footer.add(&volume.widget);
        let controls = style(style(row(0), "card"), "controls");
        controls.set_homogeneous(true);
        footer.add(&controls);
        body.pack_end(&footer, false, true, 0);

        let dashboard = Rc::new(Self {
            window,
            status,
            layered,
            layout,
            clock,
            date,
            media,
            volume,
            stats,
            dismissers: RefCell::new(Vec::new()),
            progress: Cell::new(0.0),
            open: Cell::new(false),
            closing: Cell::new(false),
            animation: RefCell::new(None),
            reserved_zone: Cell::new(0),
            refresh: RefCell::new(None),
            active,
            paths,
            workspaces: environment::WorkspaceEffects::new(workspace),
            providers: RefCell::new(None),
            monitors: RefCell::new(Vec::new()),
            wallpaper: strip,
        });
        let weak = Rc::downgrade(&dashboard);
        clock_button.connect_clicked(move |_| {
            if let Some(dashboard) = weak.upgrade() {
                dashboard.animate(false);
            }
        });
        dashboard.app_buttons(&apps);
        for (symbol, title, command) in [
            (
                "network-wireless-symbolic",
                "Conexões de rede",
                "nm-connection-editor",
            ),
            (
                "audio-volume-high-symbolic",
                "Mixer de áudio",
                "pavucontrol",
            ),
            ("edit-paste-symbolic", "Área de transferência", "clipboard"),
            ("emblem-system-symbolic", "Configurações", "settings"),
        ] {
            let button = if matches!(command, "clipboard" | "settings") {
                dashboard.component_button(symbol, title, "quick-action", command)
            } else {
                let (button, _) = icon(symbol, title, "quick-action");
                let weak = Rc::downgrade(&dashboard);
                button.connect_clicked(move |_| {
                    if let Some(dashboard) = weak.upgrade() {
                        dashboard.launch(&[OsStr::new(command)]);
                    }
                });
                button
            };
            controls.add(&button);
        }

        let weak = Rc::downgrade(&dashboard);
        dashboard
            .layout
            .connect_size_allocate(move |layout, allocation| {
                if body.allocated_height() != allocation.height() {
                    body.set_size_request(PANEL_WIDTH, allocation.height());
                    body.size_allocate(&gdk::Rectangle::new(
                        0,
                        0,
                        PANEL_WIDTH,
                        allocation.height(),
                    ));
                }
                if let Some(dashboard) = weak.upgrade() {
                    if let Some(scroll) = layout.hadjustment() {
                        scroll.set_value(f64::from(PANEL_WIDTH) * (1.0 - dashboard.progress.get()));
                    }
                }
            });
        dashboard.bind();
        dashboard
    }

    fn bind(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.window.connect_key_press_event(move |_, event| {
            if event.keyval() == gdk::keys::constants::Escape {
                if let Some(dashboard) = weak.upgrade() {
                    dashboard.animate(false);
                }
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        let weak = Rc::downgrade(self);
        self.window
            .connect_delete_event(move |_, _| match weak.upgrade() {
                Some(dashboard) if !dashboard.closing.get() => {
                    dashboard.animate(false);
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            });
        let weak = Rc::downgrade(self);
        self.window.connect_map(move |window| {
            if let Some(dashboard) = weak.upgrade() {
                let display = window.display();
                let output = LayerShell::monitor(window).or_else(|| {
                    window
                        .window()
                        .and_then(|surface| display.monitor_at_window(&surface))
                });
                if let Some(output) = output {
                    let geo = output.geometry();
                    dashboard
                        .status
                        .set_state(&format!("{},{}", geo.x(), geo.y()).to_variant());
                }
            }
        });
        let weak = Rc::downgrade(self);
        self.window.connect_destroy(move |_| {
            if let Some(dashboard) = weak.upgrade() {
                dashboard.cleanup();
            }
        });
        for path in [
            self.paths.state.join("endeavouros/current/colors.toml"),
            self.paths.config.join("umbriel/nagara-colors.toml"),
            self.paths.config.join("umbriel/config.toml"),
        ] {
            if let Some(parent) = path.parent() {
                let Ok(monitor) = gio::File::for_path(parent)
                    .monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
                else {
                    continue;
                };
                let weak = Rc::downgrade(self);
                monitor.connect_changed(move |_, from, to, event| {
                    if !matches!(
                        event,
                        gio::FileMonitorEvent::ChangesDoneHint
                            | gio::FileMonitorEvent::Renamed
                            | gio::FileMonitorEvent::MovedIn
                            | gio::FileMonitorEvent::Created
                    ) {
                        return;
                    }
                    if from.path().as_ref() == Some(&path)
                        || to.and_then(|file| file.path()).as_ref() == Some(&path)
                    {
                        if let Some(dashboard) = weak.upgrade() {
                            dashboard.reload_style();
                        }
                    }
                });
                self.monitors.borrow_mut().push(monitor);
            }
        }
    }

    fn reload_style(&self) {
        if let (Some(screen), Ok(new)) =
            (WidgetExt::screen(&self.window), style_provider(&self.paths))
        {
            if let Some(last) = self.providers.replace(Some(new.clone())) {
                gtk::StyleContext::remove_provider_for_screen(&screen, &last);
            }
            gtk::StyleContext::add_provider_for_screen(
                &screen,
                &new,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
            );
        }
    }

    fn start(self: &Rc<Self>) {
        self.reload_style();
        if let Some(strip) = &self.wallpaper {
            strip.show();
        }
        self.window.show_all();
        self.update();
        let weak = Rc::downgrade(self);
        self.refresh
            .replace(Some(glib::timeout_add_seconds_local(2, move || {
                if let Some(dashboard) = weak.upgrade() {
                    dashboard.update();
                    glib::ControlFlow::Continue
                } else {
                    glib::ControlFlow::Break
                }
            })));
        self.animate(true);
    }

    fn update(&self) {
        if let Ok(now) = glib::DateTime::now_local() {
            self.clock
                .set_text(&format!("{:02}:{:02}", now.hour(), now.minute()));
            self.date.set_text(&format!(
                "{}\n{:02}",
                DAYS[(now.day_of_week() - 1) as usize],
                now.day_of_month()
            ));
        }
        self.media.update();
        self.stats.update();
        self.volume.update();
    }

    fn component_button(
        self: &Rc<Self>,
        symbol: &str,
        title: &str,
        css: &str,
        component: &'static str,
    ) -> gtk::Button {
        let (button, _) = icon(symbol, title, css);
        let weak = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(dashboard) = weak.upgrade() {
                dashboard.launch(&[
                    dashboard.paths.root.join("nagara").as_os_str(),
                    OsStr::new(component),
                ]);
            }
        });
        button
    }

    fn launch(self: &Rc<Self>, args: &[&OsStr]) {
        if let Err(error) = gio::Subprocess::newv(args, gio::SubprocessFlags::NONE) {
            eprintln!("Não foi possível abrir {:?}: {error}", args.first());
        } else {
            self.animate(false);
        }
    }

    fn app_buttons(self: &Rc<Self>, card: &gtk::Box) {
        let grid = gtk::Grid::builder()
            .column_homogeneous(true)
            .row_spacing(6)
            .column_spacing(6)
            .build();
        for (index, app) in [
            "zen-browser.desktop",
            "org.gnome.Nautilus.desktop",
            "kitty.desktop",
            "obsidian.desktop",
            "spotify-launcher.desktop",
            "steam.desktop",
            "discord.desktop",
            "com.github.wwmm.easyeffects.desktop",
        ]
        .iter()
        .filter_map(|id| gio::DesktopAppInfo::new(id))
        .enumerate()
        {
            let button = style(gtk::Button::new(), "app-icon");
            button.set_halign(gtk::Align::Center);
            accessible(&button, &app.display_name());
            let icon = app
                .icon()
                .unwrap_or_else(|| gio::ThemedIcon::new("application-x-executable").upcast());
            let image = gtk::Image::from_gicon(&icon, gtk::IconSize::Dialog);
            image.set_pixel_size(24);
            button.add(&image);
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(dashboard) = weak.upgrade() {
                    let context = dashboard.window.display().app_launch_context();
                    let context = context.as_ref().map(|context| context.upcast_ref());
                    match crate::catalog::launch_desktop(&app, context) {
                        Ok(()) => dashboard.animate(false),
                        Err(error) => {
                            let name = app.display_name();
                            eprintln!("Não foi possível abrir {name}: {error}");
                            subprocess(
                                &[
                                    "notify-send",
                                    "--app-name=Nagara",
                                    "--",
                                    "Não foi possível abrir o aplicativo",
                                    &name,
                                ],
                                |_| {},
                            );
                        }
                    }
                }
            });
            grid.attach(&button, (index % 4) as i32, (index / 4) as i32, 1, 1);
        }
        card.add(&grid);
        let notifications = self.component_button(
            "preferences-system-notifications-symbolic",
            "Notificações",
            "notifications",
            "notifications",
        );
        notifications.set_halign(gtk::Align::Center);
        card.add(&notifications);
    }

    fn show_dismiss(self: &Rc<Self>) {
        if !self.layered || !self.dismissers.borrow().is_empty() {
            return;
        }
        let display = self.window.display();
        for monitor in (0..display.n_monitors()).filter_map(|index| display.monitor(index)) {
            let surface = gtk::Window::new(gtk::WindowType::Toplevel);
            surface.set_decorated(false);
            surface.set_widget_name("nagara-panel-dismiss");
            surface.set_app_paintable(true);
            if let Some(visual) =
                WidgetExt::screen(&surface).and_then(|screen| screen.rgba_visual())
            {
                surface.set_visual(Some(&visual));
            }
            surface.init_layer_shell();
            surface.set_namespace("nagara-panel-dismiss");
            surface.set_monitor(&monitor);
            surface.set_layer(Layer::Top);
            surface.set_keyboard_mode(KeyboardMode::None);
            surface.set_exclusive_zone(-1);
            for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
                surface.set_anchor(edge, true);
            }
            surface.add_events(gdk::EventMask::BUTTON_PRESS_MASK);
            let weak = Rc::downgrade(self);
            surface.connect_button_press_event(move |_, _| {
                if let Some(dashboard) = weak.upgrade() {
                    dashboard.animate(false);
                }
                glib::Propagation::Stop
            });
            surface.show();
            self.dismissers.borrow_mut().push(surface);
        }
    }

    fn animate(self: &Rc<Self>, open: bool) {
        if self.open.replace(open) == open {
            return;
        }
        if open {
            self.show_dismiss();
            if self.layered {
                self.window.set_keyboard_mode(KeyboardMode::OnDemand);
            }
            self.workspaces.shift_stacking(SIDEBAR_ZONE + MARGIN);
        } else {
            self.clear_dismiss();
            let inset = self.reserved_zone.get();
            self.workspaces
                .restore_reachable(if inset > 0 { inset + MARGIN } else { 0 });
        }
        if let Some(animation) = self.animation.take() {
            animation.remove();
        }
        let from = self.progress.get();
        let goal = f64::from(u8::from(open));
        let enabled =
            gtk::Settings::default().is_none_or(|settings| settings.is_gtk_enable_animations());
        let duration = if enabled && from != goal {
            300_000.0 * (goal - from).abs().sqrt().max(0.45)
        } else {
            0.0
        };

        let weak = Rc::downgrade(self);
        let start = Cell::new(None);
        let settle = Cell::new(false);
        self.animation
            .replace(Some(self.window.add_tick_callback(move |_, clock| {
                let Some(dashboard) = weak.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                // Wait for the last reserved-zone update to reach the compositor
                // before aligning the workspace or destroying the surface.
                if settle.get() {
                    dashboard.animation.take();
                    if dashboard.layered {
                        dashboard
                            .workspaces
                            .center_column(dashboard.window.application().as_ref());
                    }
                    if !open {
                        dashboard.finish();
                    }
                    return glib::ControlFlow::Break;
                }
                let now = clock.frame_time();
                let began = start.get().unwrap_or(now);
                start.set(Some(began));
                let t = if duration == 0.0 {
                    1.0
                } else {
                    ((now - began) as f64 / duration).clamp(0.0, 1.0)
                };
                dashboard.frame(from + (goal - from) * (t * t * (3.0 - 2.0 * t)));
                settle.set(t == 1.0);
                glib::ControlFlow::Continue
            })));
    }

    fn frame(&self, amount: f64) {
        self.progress.set(amount);
        if let Some(scroll) = self.layout.hadjustment() {
            scroll.set_value((f64::from(PANEL_WIDTH) * (1.0 - amount)).round());
        }
        if self.layered {
            let inset = (f64::from(SIDEBAR_ZONE + MARGIN) * amount).round() as i32;
            // Release the workspace once on close. Umbriel can then animate
            // windows towards their final size without a configure per frame.
            let zone = if self.open.get() {
                (inset - MARGIN).max(0)
            } else {
                0
            };
            if self.reserved_zone.replace(zone) != zone {
                self.window.set_exclusive_zone(zone);
            }
            if let Some(strip) = &self.wallpaper {
                strip.width(if inset > MARGIN { inset } else { 0 });
            }
        }
    }

    fn finish(&self) {
        if self.layered {
            self.window.set_keyboard_mode(KeyboardMode::None);
        }
        self.closing.set(true);
        self.window.close();
    }

    fn clear_dismiss(&self) {
        for surface in self.dismissers.take() {
            surface.close();
        }
    }

    fn cleanup(&self) {
        self.workspaces.restore();
        self.status.set_state(&"".to_variant());
        self.clear_dismiss();
        if let Some(strip) = &self.wallpaper {
            strip.close();
        }
        if let Some(source) = self.animation.take() {
            source.remove();
        }
        if let Some(source) = self.refresh.take() {
            source.remove();
        }
        if let (Some(screen), Some(provider)) =
            (WidgetExt::screen(&self.window), self.providers.take())
        {
            gtk::StyleContext::remove_provider_for_screen(&screen, &provider);
        }
        for monitor in self.monitors.take() {
            monitor.cancel();
        }
        if let Some(active) = self.active.upgrade() {
            active.take();
        }
    }
}
