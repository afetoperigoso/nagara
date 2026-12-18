use super::{MARGIN, SIDEBAR_ZONE, subprocess};
use gtk::{cairo, gdk, gdk::prelude::GdkContextExt, gdk_pixbuf::Pixbuf, gio, glib, prelude::*};
use gtk_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
};

pub struct Strip {
    window: gtk::Window,
    monitor: gdk::Monitor,
    output: String,
    path: PathBuf,
    image: RefCell<Option<Pixbuf>>,
    width: Cell<i32>,
    generation: Cell<u64>,
    watch: RefCell<Option<gio::FileMonitor>>,
    request: RefCell<gio::Cancellable>,
}

impl Strip {
    pub fn new(monitor: &gdk::Monitor, output: &str, config: &Path) -> Option<Rc<Self>> {
        let window = gtk::Window::new(gtk::WindowType::Toplevel);
        window.set_decorated(false);
        window.set_app_paintable(true);
        window.set_visual(Some(&WidgetExt::screen(&window)?.rgba_visual()?));
        window.init_layer_shell();
        window.set_namespace("nagara-panel-wallpaper");
        window.set_layer(Layer::Top);
        window.set_monitor(monitor);
        window.set_keyboard_mode(KeyboardMode::None);
        window.set_exclusive_zone(-1);
        window.set_size_request(SIDEBAR_ZONE + MARGIN, 1);
        for edge in [Edge::Left, Edge::Top, Edge::Bottom] {
            window.set_anchor(edge, true);
        }
        window.connect_realize(|window| {
            if let Some(surface) = window.window() {
                surface.set_pass_through(true);
            }
        });
        let strip = Rc::new(Self {
            window,
            monitor: monitor.clone(),
            output: output.into(),
            path: config.to_owned(),
            image: RefCell::default(),
            width: Cell::new(0),
            generation: Cell::new(0),
            watch: RefCell::default(),
            request: RefCell::new(gio::Cancellable::new()),
        });
        let weak = Rc::downgrade(&strip);
        strip.window.connect_draw(move |window, cr| {
            let _ = cr.save();
            cr.set_operator(cairo::Operator::Clear);
            let _ = cr.paint();
            cr.set_operator(cairo::Operator::Over);
            if let Some(strip) = weak.upgrade() {
                if let Some(image) = strip.image.borrow().as_ref() {
                    cr.rectangle(
                        0.0,
                        0.0,
                        f64::from(strip.width.get()),
                        f64::from(window.allocated_height()),
                    );
                    cr.clip();
                    let geometry = strip.monitor.geometry();
                    let width = f64::from(geometry.width());
                    let height = f64::from(geometry.height());
                    let zoom =
                        (width / f64::from(image.width())).max(height / f64::from(image.height()));
                    let x = (width / zoom - f64::from(image.width())) / 2.0;
                    let y = (height / zoom - f64::from(image.height())) / 2.0;
                    cr.scale(zoom, zoom);
                    cr.set_source_pixbuf(image, x, y);
                    let _ = cr.paint();
                }
            }
            let _ = cr.restore();
            glib::Propagation::Stop
        });

        if let Some(parent) = config.parent() {
            if let Ok(file) = gio::File::for_path(parent)
                .monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
            {
                let weak = Rc::downgrade(&strip);
                let path = config.to_owned();
                file.connect_changed(move |_, from, to, event| {
                    if matches!(
                        event,
                        gio::FileMonitorEvent::ChangesDoneHint
                            | gio::FileMonitorEvent::Created
                            | gio::FileMonitorEvent::Renamed
                            | gio::FileMonitorEvent::MovedIn
                    ) && (from.path().as_ref() == Some(&path)
                        || to.and_then(|file| file.path()).as_ref() == Some(&path))
                    {
                        if let Some(strip) = weak.upgrade() {
                            strip.refresh();
                        }
                    }
                });
                strip.watch.replace(Some(file));
            }
        }
        Some(strip)
    }

    pub fn show(self: &Rc<Self>) {
        self.window.show();
        self.refresh();
    }

    pub fn width(&self, width: i32) {
        if width != self.width.replace(width) {
            self.window.queue_draw();
        }
    }

    pub fn close(&self) {
        self.generation.set(self.generation.get() + 1);
        if let Some(watch) = self.watch.take() {
            watch.cancel();
        }
        self.request.borrow().cancel();
        self.window.close();
    }

    fn refresh(self: &Rc<Self>) {
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        let weak = Rc::downgrade(self);
        subprocess(&["timeout", "0.4s", "awww", "query"], move |out| {
            let Some(strip) = weak.upgrade() else {
                return;
            };
            if strip.generation.get() != generation {
                return;
            }
            let query = out
                .as_deref()
                .map(String::from_utf8_lossy)
                .unwrap_or_default();
            let name = format!(": {}: ", strip.output);
            let wallpaper = query
                .lines()
                .find(|line| line.starts_with(&name))
                .and_then(|line| line.split_once("currently displaying: image: "))
                .map(|(_, path)| PathBuf::from(path));
            let wallpaper = wallpaper.or_else(|| {
                let config: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(&strip.path).ok()?).ok()?;
                config["wallpaper"].as_str().map(PathBuf::from)
            });
            if let Some(wallpaper) = wallpaper {
                strip.read(&wallpaper, generation);
            }
        });
    }

    fn read(self: &Rc<Self>, path: &Path, generation: u64) {
        let geometry = self.monitor.geometry();
        let size =
            (geometry.width().max(geometry.height()) * self.monitor.scale_factor()).clamp(1, 4096);
        let request = gio::Cancellable::new();
        self.request.replace(request.clone()).cancel();
        let weak = Rc::downgrade(self);
        let delegated = request.clone();
        gio::File::for_path(path).read_async(
            glib::Priority::DEFAULT,
            Some(&request),
            move |result| {
                if let Ok(stream) = result {
                    Pixbuf::from_stream_at_scale_async(
                        &stream,
                        size,
                        size,
                        true,
                        Some(&delegated),
                        move |result| {
                            if let (Some(strip), Ok(image)) = (weak.upgrade(), result) {
                                if strip.generation.get() == generation {
                                    strip.image.replace(Some(image));
                                    strip.window.queue_draw();
                                }
                            }
                        },
                    );
                }
            },
        );
    }
}
