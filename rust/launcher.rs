use crate::{
    Paths, Result,
    catalog::{self, Entry, Options},
    theme,
};
use gtk::{gdk, gio, glib, prelude::*};
use gtk_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

const TILE: i32 = 58;
const SPACING: i32 = 6;
const SELECTED: &str = "launcher-selected";

struct Tile {
    entry: Rc<Entry>,
    button: gtk::Button,
}

struct Launcher {
    window: gtk::ApplicationWindow,
    entry: gtk::SearchEntry,
    search: gtk::SearchBar,
    scroller: gtk::ScrolledWindow,
    row: gtk::Box,
    empty: gtk::Label,
    options: Options,
    config: PathBuf,
    tiles: RefCell<Vec<Tile>>,
    selected: Cell<Option<usize>>,
    scroll_target: Cell<f64>,
    scroll_timer: Rc<RefCell<Option<glib::SourceId>>>,
    refresh_timer: RefCell<Option<glib::SourceId>>,
}

pub fn run(paths: &Paths) -> Result<i32> {
    let config = paths.panel().join("launcher.json");
    let options = Options::new(&catalog::read(&config));
    gtk::init()?;
    let provider = theme::provider(
        paths,
        "launcher.css",
        "#nagara-launcher .launcher-dock, #nagara-launcher entry",
        (!options.theme_opacity).then_some(options.opacity),
    )?;
    let app = gtk::Application::new(
        Some("local.nagara.Launcher"),
        gio::ApplicationFlags::empty(),
    );
    crate::register_dismiss(&app);
    app.connect_activate(move |app| {
        if let Some(window) = app.windows().first() {
            window.close();
        } else {
            gtk::StyleContext::add_provider_for_screen(
                &gdk::Screen::default().expect("GTK inicializado"),
                &provider,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
            Launcher::show(app, config.clone(), Options::new(&catalog::read(&config)));
        }
    });
    Ok(i32::from(app.run_with_args(&["nagara"])))
}

impl Launcher {
    fn show(app: &gtk::Application, config: PathBuf, options: Options) {
        let window = gtk::ApplicationWindow::builder()
            .application(app)
            .title("Aplicativos")
            .decorated(false)
            .build();
        window.set_widget_name("nagara-launcher");
        if let Some(visual) = WidgetExt::screen(&window).and_then(|screen| screen.rgba_visual()) {
            window.set_visual(Some(&visual));
        }
        let layered = gtk_layer_shell::is_supported();
        if layered {
            window.init_layer_shell();
            window.set_namespace("launcher");
            window.set_layer(Layer::Overlay);
            window.set_anchor(Edge::Bottom, true);
            window.set_layer_shell_margin(Edge::Bottom, 14);
            window.set_exclusive_zone(-1);
            window.set_keyboard_mode(KeyboardMode::Exclusive);
        }
        let width = options.visible_apps * (TILE + SPACING) - SPACING;
        let entrance = gtk::Revealer::new();
        entrance.set_transition_type(gtk::RevealerTransitionType::SlideUp);
        entrance.set_transition_duration(options.duration);
        entrance.set_size_request(width, 2);
        window.add(&entrance);

        let column = gtk::Box::new(gtk::Orientation::Vertical, 7);
        entrance.add(&column);
        let entry = gtk::SearchEntry::new();
        entry.set_placeholder_text(Some("Buscar aplicativos"));
        entry.set_size_request(width, -1);
        let search = gtk::SearchBar::new();
        search.connect_entry(&entry);
        search.add(&entry);
        column.pack_start(&search, false, false, 0);

        let dock = gtk::Box::new(gtk::Orientation::Vertical, 0);
        dock.style_context().add_class("launcher-dock");
        column.pack_start(&dock, false, false, 0);
        let scroller = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        scroller.set_policy(gtk::PolicyType::External, gtk::PolicyType::Never);
        scroller.set_overlay_scrolling(false);
        scroller.set_size_request(width, TILE);
        dock.add(&scroller);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, SPACING);
        scroller.add(&row);
        let empty = gtk::Label::new(Some("Nenhum aplicativo encontrado"));
        empty.set_no_show_all(true);
        empty.style_context().add_class("launcher-empty");
        empty.set_size_request(width, TILE);
        dock.add(&empty);

        let launcher = Rc::new(Self {
            window,
            entry,
            search,
            scroller,
            row,
            empty,
            options,
            config,
            tiles: RefCell::default(),
            selected: Cell::default(),
            scroll_target: Cell::default(),
            scroll_timer: Rc::default(),
            refresh_timer: RefCell::default(),
        });
        launcher.bind(layered);
        launcher.refresh();
        launcher.window.show_all();
        launcher.filter();
        entrance.set_reveal_child(true);
        if launcher.options.search_on_open {
            launcher.search.set_search_mode(true);
            launcher.entry.grab_focus();
        }
    }

    fn bind(self: &Rc<Self>, layered: bool) {
        self.entry
            .connect_changed(glib::clone!(@weak self as launcher => move |_| launcher.filter()));
        self.entry.connect_activate(
            glib::clone!(@weak self as launcher => move |_| launcher.launch_selection()),
        );
        self.window.connect_key_press_event(
            glib::clone!(@weak self as launcher => @default-return glib::Propagation::Proceed,
            move |_, event| launcher.key(event)),
        );
        self.scroller.connect_scroll_event(glib::clone!(@weak self as launcher => @default-return glib::Propagation::Proceed,
            move |_, event| {
                use gdk::ScrollDirection::*;
                let delta = match event.direction() {
                    Smooth => {
                        let (dx, dy) = event.delta();
                        if dx.abs() > dy.abs() { dx } else { dy }
                    }
                    Up | Left => -2.0,
                    Down | Right => 2.0,
                    _ => return glib::Propagation::Proceed,
                };
                let position = launcher.scroll_position();
                launcher.scroll(position + delta * f64::from(TILE + SPACING) * launcher.options.scroll_speed, true);
                glib::Propagation::Stop
            }));
        let surfaces = if layered {
            self.outside_surfaces()
        } else {
            self.window.connect_focus_out_event(|window, _| {
                window.close();
                glib::Propagation::Proceed
            });
            Vec::new()
        };
        let app_monitor = gio::AppInfoMonitor::get();
        let handler = app_monitor.connect_changed(
            glib::clone!(@weak self as launcher => move |_| launcher.queue_refresh()),
        );
        let file_monitor = self.config.parent().and_then(|dir| {
            gio::File::for_path(dir)
                .monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
                .ok()
        });
        if let Some(monitor) = &file_monitor {
            monitor.connect_changed(
                glib::clone!(@weak self as launcher => move |_, file, other, _| {
                    if file.path().as_ref() == Some(&launcher.config) ||
                        other.and_then(|file| file.path()).as_ref() == Some(&launcher.config) {
                        launcher.queue_refresh();
                    }
                }),
            );
        }
        let lifetime = RefCell::new(Some((
            Rc::clone(self),
            surfaces,
            app_monitor,
            handler,
            file_monitor,
        )));
        self.window.connect_destroy(move |_| {
            if let Some((launcher, surfaces, monitor, handler, file)) = lifetime.borrow_mut().take()
            {
                monitor.disconnect(handler);
                if let Some(file) = file {
                    file.cancel();
                }
                stop(&launcher.refresh_timer);
                stop(&launcher.scroll_timer);
                for surface in surfaces {
                    surface.close();
                }
            }
        });
    }

    fn outside_surfaces(&self) -> Vec<gtk::Window> {
        let display = self.window.display();
        (0..display.n_monitors()).filter_map(|index| display.monitor(index)).map(|monitor| {
            let surface = gtk::Window::new(gtk::WindowType::Toplevel);
            surface.set_decorated(false);
            surface.set_widget_name("nagara-launcher-dismiss");
            if let Some(visual) = WidgetExt::screen(&surface).and_then(|screen| screen.rgba_visual()) {
                surface.set_visual(Some(&visual));
            }
            surface.init_layer_shell();
            surface.set_namespace("nagara-launcher-dismiss");
            surface.set_monitor(&monitor);
            surface.set_layer(Layer::Overlay);
            surface.set_keyboard_mode(KeyboardMode::None);
            surface.set_exclusive_zone(-1);
            for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] { surface.set_anchor(edge, true); }
            surface.add_events(gdk::EventMask::BUTTON_PRESS_MASK);
            surface.connect_button_press_event(glib::clone!(@weak self.window as window => @default-return glib::Propagation::Proceed,
                move |_, _| { window.close(); glib::Propagation::Stop }));
            surface.show();
            surface
        }).collect()
    }

    fn queue_refresh(self: &Rc<Self>) {
        if self.refresh_timer.borrow().is_some() {
            return;
        }
        let weak = Rc::downgrade(self);
        self.refresh_timer
            .replace(Some(glib::timeout_add_local_once(
                Duration::from_millis(150),
                move || {
                    if let Some(launcher) = weak.upgrade() {
                        launcher.refresh_timer.take();
                        launcher.refresh();
                    }
                },
            )));
    }

    fn refresh(self: &Rc<Self>) {
        self.select(None);
        for tile in self.tiles.take() {
            self.row.remove(&tile.button);
        }
        let tiles = catalog::entries(&catalog::read(&self.config)).into_iter().enumerate().map(|(index, entry)| {
            let entry = Rc::new(entry);
            let button = gtk::Button::new();
            button.style_context().add_class("launcher-app");
            button.set_no_show_all(true);
            button.set_size_request(TILE, TILE);
            if let Some(accessible) = button.accessible() { accessible.set_name(&entry.name); }
            let image = gtk::Image::from_gicon(&entry.icon, gtk::IconSize::Dialog);
            image.set_pixel_size(self.options.icon_size);
            button.add(&image);
            image.show();
            button.connect_clicked(glib::clone!(@weak self as launcher, @strong entry => move |_| launcher.launch(&entry)));
            button.connect_focus_in_event(glib::clone!(@weak self as launcher => @default-return glib::Propagation::Proceed,
                move |_, _| {
                    launcher.select(Some(index));
                    launcher.reveal(index, false);
                    glib::Propagation::Proceed
                }));
            self.row.pack_start(&button, false, false, 0);
            Tile { entry, button }
        }).collect();
        self.tiles.replace(tiles);
        self.filter();
    }

    fn filter(&self) {
        self.select(None);
        let query = catalog::folded(self.entry.text().as_str());
        let words: Vec<_> = query.split_whitespace().collect();
        let mut found = false;
        for tile in self.tiles.borrow().iter() {
            let visible = words.iter().all(|word| tile.entry.terms.contains(word));
            tile.button.set_visible(visible);
            found |= visible;
        }
        self.scroller.set_visible(found);
        self.empty.set_visible(!found);
        self.scroll(0.0, false);
    }

    fn select(&self, index: Option<usize>) {
        let tiles = self.tiles.borrow();
        if let Some(tile) = self.selected.replace(index).and_then(|old| tiles.get(old)) {
            tile.button.style_context().remove_class(SELECTED);
        }
        if let Some(tile) = index.and_then(|index| tiles.get(index)) {
            tile.button.style_context().add_class(SELECTED);
        }
    }

    fn move_selection(&self, step: i32) {
        let tiles = self.tiles.borrow();
        let visible: Vec<_> = tiles
            .iter()
            .enumerate()
            .filter(|(_, tile)| tile.button.is_visible())
            .collect();
        if visible.is_empty() {
            return;
        }
        let index = if let Some(selected) = self
            .selected
            .get()
            .and_then(|index| visible.iter().position(|(i, _)| *i == index))
        {
            (selected as i32 + step).clamp(0, visible.len() as i32 - 1) as usize
        } else {
            let left = self.scroller.hadjustment().value();
            visible
                .iter()
                .position(|(_, tile)| f64::from(tile.button.allocation().x() + TILE) > left)
                .unwrap_or(0)
        };
        let (index, _) = visible[index];
        drop(tiles);
        self.select(Some(index));
        self.reveal(index, true);
    }

    fn key(&self, event: &gdk::EventKey) -> glib::Propagation {
        use gdk::keys::constants::{
            Down as DOWN, Escape, KP_Down as KP_DOWN, KP_Enter as KP_ENTER, KP_Left as KP_LEFT,
            KP_Right as KP_RIGHT, KP_Up as KP_UP, Left as LEFT, Page_Down as PAGE_DOWN,
            Page_Up as PAGE_UP, Return as RETURN, Right as RIGHT, Up as UP,
        };
        use glib::Propagation::{Proceed, Stop};
        let key = event.keyval();
        if key == Escape {
            if self.search.is_search_mode() {
                self.entry.set_text("");
                self.search.set_search_mode(false);
            } else {
                self.window.close();
            }
            return Stop;
        }
        let modifiers = gdk::ModifierType::CONTROL_MASK
            | gdk::ModifierType::MOD1_MASK
            | gdk::ModifierType::SUPER_MASK
            | gdk::ModifierType::SHIFT_MASK;
        if !event.state().intersects(modifiers) {
            let step = match key {
                LEFT | UP | KP_LEFT | KP_UP => -1,
                RIGHT | DOWN | KP_RIGHT | KP_DOWN => 1,
                PAGE_UP => -self.options.visible_apps,
                PAGE_DOWN => self.options.visible_apps,
                RETURN | KP_ENTER => {
                    self.launch_selection();
                    return Stop;
                }
                _ => 0,
            };
            if step != 0 {
                self.move_selection(step);
                return Stop;
            }
        }
        if !self.search.is_search_mode() && self.search.handle_event(event) {
            Stop
        } else {
            Proceed
        }
    }

    fn launch_selection(&self) {
        let tiles = self.tiles.borrow();
        let tile = self
            .selected
            .get()
            .and_then(|index| tiles.get(index))
            .filter(|tile| tile.button.is_visible())
            .or_else(|| tiles.iter().find(|tile| tile.button.is_visible()));
        let entry = tile.map(|tile| Rc::clone(&tile.entry));
        drop(tiles);
        if let Some(entry) = entry {
            self.launch(&entry);
        }
    }

    fn launch(&self, entry: &Entry) {
        let context = self.window.display().app_launch_context();
        match entry.launch(context.as_ref().map(Cast::upcast_ref)) {
            Ok(()) => self.window.close(),
            Err(error) => {
                let dialog = gtk::MessageDialog::new(
                    Some(&self.window),
                    gtk::DialogFlags::MODAL,
                    gtk::MessageType::Error,
                    gtk::ButtonsType::Close,
                    &format!("Não foi possível abrir {}", entry.name),
                );
                dialog.set_secondary_text(Some(&error.to_string()));
                dialog.connect_response(|dialog, _| dialog.close());
                dialog.show();
            }
        }
    }

    fn reveal(&self, index: usize, animate: bool) {
        let tiles = self.tiles.borrow();
        let x = f64::from(tiles[index].button.allocation().x());
        let left = self.scroll_position();
        let width = self.scroller.hadjustment().page_size();
        if x < left {
            self.scroll(x, animate);
        } else if x + f64::from(TILE) > left + width {
            self.scroll(x + f64::from(TILE) - width, animate);
        }
    }

    fn scroll_position(&self) -> f64 {
        if self.scroll_timer.borrow().is_some() {
            self.scroll_target.get()
        } else {
            self.scroller.hadjustment().value()
        }
    }

    fn scroll(&self, position: f64, animate: bool) {
        stop(&self.scroll_timer);
        let adjustment = self.scroller.hadjustment();
        let start = adjustment.value();
        let target = position.clamp(0.0, (adjustment.upper() - adjustment.page_size()).max(0.0));
        self.scroll_target.set(target);
        if !animate
            || start == target
            || !gtk::Settings::default().is_some_and(|settings| settings.is_gtk_enable_animations())
        {
            adjustment.set_value(target);
            return;
        }
        let start_time = Instant::now();
        let window = self.window.downgrade();
        let timer = self.scroll_timer.clone();
        // Keep one cancellable source per animation, reset on the final frame.
        self.scroll_timer.replace(Some(glib::timeout_add_local(
            Duration::from_millis(16),
            move || {
                if window.upgrade().is_none() {
                    return glib::ControlFlow::Break;
                }
                let progress = (start_time.elapsed().as_secs_f64() / 0.180).min(1.0);
                adjustment.set_value(start + (target - start) * (1.0 - (1.0 - progress).powi(3)));
                if progress == 1.0 {
                    timer.take();
                    glib::ControlFlow::Break
                } else {
                    glib::ControlFlow::Continue
                }
            },
        )));
    }
}

fn stop(timer: &RefCell<Option<glib::SourceId>>) {
    if let Some(source) = timer.take() {
        source.remove();
    }
}
