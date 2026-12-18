mod art;
mod picker;
mod store;

use gtk::{
    gdk::{self, prelude::*},
    gdk_pixbuf::{Colorspace, Pixbuf},
    gio, glib,
    prelude::*,
};
use image::RgbaImage;
use std::{
    cell::{Cell, RefCell},
    ffi::OsString,
    os::unix::process::CommandExt,
    rc::Rc,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
use store::{Application, Outcome, Record, Store, message};

use crate::{Paths, Result, theme};

const FRAME: &str = "#nagara-ascii-widget";
const CSS: &str = "../nagara-widgets/style.css";

pub fn run(paths: &Paths, arguments: &[OsString]) -> Result<i32> {
    let store = Store::new(&paths.config);
    if arguments == ["--restore"] {
        for card in store.saved()?.keys() {
            store::app_id(card)?;
            paths
                .command(paths.root.join("nagara"))
                .args(["widgets", "--card", card])
                .process_group(0)
                .spawn()?;
        }
        return Ok(0);
    }
    let (card, record) = match arguments {
        [] => (store::random_id()?, None),
        [option, card] if option == "--card" => {
            let card = card.to_str().ok_or("Identificador de widget inválido.")?;
            store::app_id(card)?;
            let Some(record) = store.saved()?.remove(card) else {
                return Ok(0);
            };
            (card.into(), Some(record))
        }
        _ => return Err("Uso: nagara widgets [--restore | --card IDENTIFICADOR]".into()),
    };
    let paths = Rc::new(Paths {
        root: paths.root.clone(),
        home: paths.home.clone(),
        config: paths.config.clone(),
        state: paths.state.clone(),
    });
    let identity = store::app_id(&card)?;
    glib::set_prgname(Some(identity.as_str()));
    let application = gtk::Application::new(Some(&identity), gio::ApplicationFlags::empty());
    application.connect_activate(move |app| {
        if let Some(window) = app.windows().first() {
            if record.is_none() {
                window.present();
            }
            return;
        }
        match Card::open(
            app,
            paths.clone(),
            store.clone(),
            card.clone(),
            record.clone(),
        ) {
            Ok(card) if record.is_none() => card.window.present(),
            Ok(_) => (),
            Err(error) => {
                eprintln!("Janelinha: {error}");
                app.quit();
            }
        }
    });
    Ok(i32::from(application.run_with_args(&["nagara"])))
}

struct Card {
    window: gtk::ApplicationWindow,
    art: gtk::DrawingArea,
    placeholder: gtk::Box,
    pin: gtk::Button,
    pin_revealer: gtk::Revealer,
    status: gtk::Label,
    store: Store,
    paths: Rc<Paths>,
    screen: gdk::Screen,
    provider: RefCell<gtk::CssProvider>,
    monitors: RefCell<Vec<gio::FileMonitor>>,
    card: String,
    application: RefCell<Option<Application>>,
    source: RefCell<Option<Arc<RgbaImage>>>,
    picture: RefCell<Option<Pixbuf>>,
    ascii_enabled: Cell<bool>,
    fixed: Cell<bool>,
    busy: Cell<bool>,
    closed: Cell<bool>,
    hovered: Cell<bool>,
    motion: Cell<f64>,
    animation: RefCell<Option<glib::SourceId>>,
    status_timer: RefCell<Option<glib::SourceId>>,
    press: Cell<Option<(i32, i32)>>,
    render_timer: RefCell<Option<glib::SourceId>>,
    rendering: Cell<bool>,
    revision: Cell<u64>,
}

impl Card {
    fn open(
        app: &gtk::Application,
        paths: Rc<Paths>,
        store: Store,
        card: String,
        record: Option<Record>,
    ) -> Result<Rc<Self>> {
        let window = gtk::ApplicationWindow::builder()
            .application(app)
            .title("Janelinha")
            .default_width(334)
            .default_height(214)
            .decorated(false)
            .build();
        window.set_widget_name("nagara-ascii-widget");
        window.set_size_request(186, 130);
        let screen = gtk::prelude::WidgetExt::screen(&window).ok_or("Tela indisponível.")?;
        window.set_visual(screen.rgba_visual().as_ref());
        let provider = theme::provider(&paths, CSS, FRAME, None)?;
        gtk::StyleContext::add_provider_for_screen(
            &screen,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );

        let overlay = gtk::Overlay::new();
        window.add(&overlay);
        let art = gtk::DrawingArea::new();
        art.set_height_request(92);
        art.add_events(
            gdk::EventMask::BUTTON_PRESS_MASK
                | gdk::EventMask::BUTTON_RELEASE_MASK
                | gdk::EventMask::POINTER_MOTION_MASK,
        );
        if let Some(text) = art.accessible() {
            text.set_name("Arte da Janelinha");
        }
        overlay.add(&art);

        let placeholder = gtk::Box::new(gtk::Orientation::Vertical, 6);
        placeholder.set_halign(gtk::Align::Center);
        placeholder.set_valign(gtk::Align::Center);
        placeholder.set_no_show_all(true);
        overlay.add_overlay(&placeholder);
        let status = gtk::Label::new(None);
        status.style_context().add_class("widget-status");
        status.set_ellipsize(gtk::pango::EllipsizeMode::End);
        status.set_halign(gtk::Align::Center);
        status.set_valign(gtk::Align::End);
        status.set_margin_bottom(10);
        status.set_max_width_chars(30);
        status.set_no_show_all(true);
        overlay.add_overlay(&status);
        overlay.set_overlay_pass_through(&status, true);

        let pin = gtk::Button::from_icon_name(Some("view-pin-symbolic"), gtk::IconSize::Menu);
        pin.style_context().add_class("widget-pin");
        let pin_revealer = gtk::Revealer::builder()
            .transition_type(gtk::RevealerTransitionType::Crossfade)
            .transition_duration(125)
            .halign(gtk::Align::End)
            .valign(gtk::Align::Start)
            .margin_end(11)
            .margin_top(10)
            .build();
        pin_revealer.add(&pin);
        overlay.add_overlay(&pin_revealer);

        let state = Rc::new(Self {
            window,
            art,
            placeholder,
            pin,
            pin_revealer,
            status,
            store,
            paths,
            screen,
            provider: RefCell::new(provider),
            monitors: RefCell::default(),
            card,
            application: RefCell::new(record.as_ref().and_then(|rec| rec.application.clone())),
            source: RefCell::default(),
            picture: RefCell::default(),
            ascii_enabled: Cell::new(record.as_ref().is_none_or(|rec| rec.ascii_enabled)),
            fixed: Cell::new(record.is_some()),
            busy: Cell::new(false),
            closed: Cell::new(false),
            hovered: Cell::new(false),
            motion: Cell::new(0.0),
            animation: RefCell::default(),
            status_timer: RefCell::default(),
            press: Cell::default(),
            render_timer: RefCell::default(),
            rendering: Cell::new(false),
            revision: Cell::new(0),
        });
        state.bind();
        state.watch_theme();
        state.window.show_all();
        state.update_pin();
        if let Some(art) = record
            .and_then(|record| record.art)
            .and_then(|name| state.store.art_path(&name))
        {
            state.work(
                "Carregando arte…",
                move || art::open(&art),
                |card, source| {
                    card.show_image(source);
                },
            );
        } else {
            state.placeholder.show();
        }
        Ok(state)
    }

    fn bind(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let button = gtk::Button::with_label("Escolher aplicativo");
        button.connect_clicked(move |_| {
            if let Some(card) = weak.upgrade() {
                card.choose_application();
            }
        });
        self.placeholder.add(&button);
        button.show();

        let weak = Rc::downgrade(self);
        let button = gtk::Button::with_label("Escolher foto");
        button.connect_clicked(move |_| {
            if let Some(card) = weak.upgrade() {
                card.choose_photo(false);
            }
        });
        self.placeholder.add(&button);
        button.show();

        let weak = Rc::downgrade(self);
        self.pin.connect_clicked(move |_| {
            if let Some(card) = weak.upgrade() {
                card.save_position();
            }
        });

        let weak = Rc::downgrade(self);
        self.art.connect_draw(move |_, context| {
            if let Some(card) = weak.upgrade() {
                card.draw(context);
            }
            glib::Propagation::Proceed
        });
        let weak = Rc::downgrade(self);
        self.art.connect_size_allocate(move |_, _| {
            if let Some(card) = weak.upgrade().filter(|c| c.ascii_enabled.get()) {
                card.render();
            }
        });
        let weak = Rc::downgrade(self);
        self.art
            .connect_notify_local(Some("scale-factor"), move |_, _| {
                if let Some(card) = weak.upgrade().filter(|c| c.ascii_enabled.get()) {
                    card.render();
                }
            });

        let pointer = gtk::EventControllerMotion::new(&self.window);
        pointer.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        pointer.connect_enter(move |_, _, _| {
            if let Some(card) = weak.upgrade() {
                card.hover(true);
            }
        });
        let weak = Rc::downgrade(self);
        pointer.connect_leave(move |_| {
            if let Some(card) = weak.upgrade() {
                card.hover(false);
            }
        });

        let weak = Rc::downgrade(self);
        self.art.connect_button_press_event(move |_, event| {
            let Some(card) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let (x, y) = event.root();
            match event.button() {
                1 => card.press.set(Some((x as i32, y as i32))),
                3 => {
                    card.press.set(None);
                    card.context(Some(event));
                }
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        let weak = Rc::downgrade(self);
        self.art.connect_motion_notify_event(move |view, event| {
            let Some(card) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let Some((before_x, before_y)) = card.press.get() else {
                return glib::Propagation::Proceed;
            };
            let (x, y) = event.root();
            if event.state().contains(gdk::ModifierType::BUTTON1_MASK)
                && view.drag_check_threshold(before_x, before_y, x as i32, y as i32)
            {
                card.press.set(None);
                card.window
                    .begin_move_drag(1, x as i32, y as i32, event.time());
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        let weak = Rc::downgrade(self);
        self.art.connect_button_release_event(move |view, event| {
            let Some(card) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if event.button() != 1 {
                return glib::Propagation::Proceed;
            }
            if let Some((before_x, before_y)) = card.press.take() {
                let (x, y) = event.root();
                if !view.drag_check_threshold(before_x, before_y, x as i32, y as i32)
                    && !card.busy.get()
                {
                    card.launch(event.time());
                }
            }
            glib::Propagation::Stop
        });
        let weak = Rc::downgrade(self);
        self.window.connect_key_press_event(move |_, event| {
            if event.keyval() == gdk::keys::constants::Menu
                || (event.keyval() == gdk::keys::constants::F10
                    && event.state().contains(gdk::ModifierType::SHIFT_MASK))
            {
                if let Some(card) = weak.upgrade() {
                    card.context(None);
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        let owner = RefCell::new(Some(self.clone()));
        self.window.connect_destroy(move |_| {
            if let Some(card) = owner.take() {
                card.closed.set(true);
                cancel(&card.animation);
                cancel(&card.render_timer);
                cancel(&card.status_timer);
                for monitor in card.monitors.borrow().iter() {
                    monitor.cancel();
                }
                gtk::StyleContext::remove_provider_for_screen(
                    &card.screen,
                    &*card.provider.borrow(),
                );
            }
            let _ = &pointer;
        });
    }

    fn watch_theme(self: &Rc<Self>) {
        let config = self.paths.config.join("umbriel/config.toml");
        let config = config.canonicalize().unwrap_or(config);
        for path in [
            self.paths.state.join("endeavouros/current/colors.toml"),
            config,
            self.paths.config.join("umbriel/nagara-colors.toml"),
        ] {
            let Some(parent) = path.parent() else {
                continue;
            };
            let Ok(monitor) = gio::File::for_path(parent)
                .monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
            else {
                continue;
            };
            let weak = Rc::downgrade(self);
            monitor.connect_changed(move |_, file, other, event| {
                if !matches!(
                    event,
                    gio::FileMonitorEvent::ChangesDoneHint
                        | gio::FileMonitorEvent::Renamed
                        | gio::FileMonitorEvent::Created
                        | gio::FileMonitorEvent::MovedIn
                ) {
                    return;
                }
                if file.path().as_ref() != Some(&path)
                    && other.and_then(gio::File::path).as_ref() != Some(&path)
                {
                    return;
                }
                if let Some(card) = weak.upgrade() {
                    if let Ok(provider) = theme::provider(&card.paths, CSS, FRAME, None) {
                        let old = card.provider.replace(provider.clone());
                        gtk::StyleContext::remove_provider_for_screen(&card.screen, &old);
                        gtk::StyleContext::add_provider_for_screen(
                            &card.screen,
                            &provider,
                            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
                        );
                        card.art.queue_draw();
                    }
                }
            });
            self.monitors.borrow_mut().push(monitor);
        }
    }

    fn hover(self: &Rc<Self>, hovered: bool) {
        if self.hovered.replace(hovered) == hovered {
            return;
        }
        self.update_pin();
        cancel(&self.animation);
        let target = f64::from(u8::from(hovered));
        let initial = self.motion.get();
        let animations =
            gtk::Settings::default().is_some_and(|settings| settings.is_gtk_enable_animations());
        if !animations || self.picture.borrow().is_none() {
            self.motion.set(target);
            self.art.queue_draw();
            return;
        }
        let weak = Rc::downgrade(self);
        let start = Instant::now();
        let handle = glib::timeout_add_local(Duration::from_millis(16), move || {
            let Some(card) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let progress = (start.elapsed().as_secs_f64() / 0.160).min(1.0);
            let ease = progress.powi(2) * (3.0 - 2.0 * progress);
            card.motion.set(initial + (target - initial) * ease);
            card.art.queue_draw();
            if progress >= 1.0 {
                card.animation.take();
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
        self.animation.replace(Some(handle));
    }

    fn draw(&self, context: &gtk::cairo::Context) {
        let picture = self.picture.borrow();
        let Some(picture) = picture.as_ref() else {
            return;
        };
        let (width, height) = (
            f64::from(self.art.allocated_width()),
            f64::from(self.art.allocated_height()),
        );
        let (pw, ph) = (f64::from(picture.width()), f64::from(picture.height()));
        let inset = 7.0 - self.motion.get();
        let (inner_width, inner_height) = (width - inset * 2.0, height - inset * 2.0);
        let scale = (inner_width / pw).min(inner_height / ph);
        if scale <= 0.0 || context.save().is_err() {
            return;
        }
        context.rectangle(inset, inset, inner_width, inner_height);
        context.clip();
        context.translate(width / 2.0, height / 2.0);
        context.scale(scale, scale);
        context.set_source_pixbuf(picture, -pw / 2.0, -ph / 2.0);
        let _ = context.paint();
        let _ = context.restore();
    }

    fn render(self: &Rc<Self>) {
        if self.source.borrow().is_none() {
            return;
        }
        self.revision.set(self.revision.get().wrapping_add(1));
        cancel(&self.render_timer);
        let weak = Rc::downgrade(self);
        self.render_timer.replace(Some(glib::timeout_add_local_once(
            Duration::from_millis(45),
            move || {
                if let Some(card) = weak.upgrade() {
                    card.render_timer.take();
                    card.render_current();
                }
            },
        )));
    }

    fn render_current(self: &Rc<Self>) {
        if self.rendering.get() {
            return;
        }
        let Some(source) = self.source.borrow().clone() else {
            return;
        };
        if !self.ascii_enabled.get() {
            self.picture.replace(Some(pixbuf((*source).clone())));
            self.art.queue_draw();
            return;
        }
        let revision = self.revision.get();
        let (width, height) = (
            (self.art.allocated_width() - 12).max(1) as u32,
            (self.art.allocated_height() - 12).max(1) as u32,
        );
        let scale = self.art.scale_factor() as u32;
        self.rendering.set(true);
        let weak = Rc::downgrade(self);
        background(
            move || art::ascii(&source, width, height, scale),
            move |result| {
                let Some(card) = weak.upgrade().filter(|c| !c.closed.get()) else {
                    return;
                };
                card.rendering.set(false);
                if card.revision.get() != revision {
                    if card.render_timer.borrow().is_none() {
                        card.render_current();
                    }
                } else if let Ok(image) = result {
                    card.picture.replace(Some(pixbuf(image)));
                    card.art.queue_draw();
                }
            },
        );
    }

    fn update_pin(&self) {
        let source = self.source.borrow().is_some();
        self.pin_revealer
            .set_reveal_child(self.hovered.get() && source);
        self.pin.set_sensitive(source && !self.busy.get());
        let hint = if self.fixed.get() {
            "Fixada para o login. Clique para salvar a posição atual."
        } else {
            "Clique para fixar nessa posição para o próximo login."
        };
        self.pin.set_tooltip_text(Some(hint));
        if let Some(accessible) = self.pin.accessible() {
            accessible.set_name(hint);
        }
        if self.fixed.get() {
            self.pin.style_context().add_class("widget-fixed");
        } else {
            self.pin.style_context().remove_class("widget-fixed");
        }
    }

    fn notice(self: &Rc<Self>, text: &str, temporary: bool) {
        cancel(&self.status_timer);
        self.status.set_text(&text.replace(char::from(0), ""));
        self.status.set_tooltip_text(Some(&self.status.text()));
        self.status.show();
        if temporary {
            let weak = Rc::downgrade(self);
            self.status_timer
                .replace(Some(glib::timeout_add_seconds_local_once(5, move || {
                    if let Some(card) = weak.upgrade() {
                        card.status_timer.take();
                        card.status.hide();
                    }
                })));
        }
    }

    fn work<T: Send + 'static>(
        self: &Rc<Self>,
        text: &str,
        operation: impl FnOnce() -> Outcome<T> + Send + 'static,
        done: impl FnOnce(&Rc<Self>, T) + 'static,
    ) {
        if self.busy.replace(true) {
            return;
        }
        self.notice(text, false);
        self.update_pin();
        self.placeholder.set_sensitive(false);
        let weak = Rc::downgrade(self);
        background(operation, move |result| {
            let Some(card) = weak.upgrade().filter(|c| !c.closed.get()) else {
                return;
            };
            card.busy.set(false);
            card.update_pin();
            card.placeholder.set_sensitive(true);
            card.status.hide();
            match result {
                Ok(result) => done(&card, result),
                Err(error) => {
                    if card.source.borrow().is_none() {
                        card.placeholder.show();
                    }
                    card.notice(&error, true);
                }
            }
        });
    }

    fn show_image(self: &Rc<Self>, image: RgbaImage) {
        self.source.replace(Some(Arc::new(image)));
        self.placeholder.hide();
        self.update_pin();
        self.render();
    }

    fn install_image(
        self: &Rc<Self>,
        application: Option<Application>,
        ascii: bool,
        image: impl FnOnce() -> Outcome<RgbaImage> + Send + 'static,
    ) {
        let store = self.store.clone();
        let id = self.card.clone();
        let fixed = self.fixed.get();
        let spec = application.clone();
        self.work(
            "Preparando imagem…",
            move || {
                let image = image()?;
                if fixed {
                    store.save(&id, spec, Some(&art::encode(&image)?), None, ascii)?;
                }
                Ok(image)
            },
            move |card, image| {
                card.ascii_enabled.set(ascii);
                card.application.replace(application);
                card.show_image(image);
            },
        );
    }

    fn choose_photo(self: &Rc<Self>, ascii: bool) {
        if let Some(file) = picker::photo(&self.window) {
            let app = self.application.borrow().clone();
            self.install_image(app, ascii, move || art::open(&file));
        }
    }

    fn choose_application(self: &Rc<Self>) {
        let home = self.paths.home.clone();
        self.work(
            "Buscando aplicativos…",
            move || Ok(art::steam_games(&home)),
            |card, games| {
                if let Some(app) = picker::pick_application(&card.window, games) {
                    card.load_art(app);
                }
            },
        );
    }

    fn load_art(self: &Rc<Self>, app: Application) {
        let home = self.paths.home.clone();
        let candidate = app.clone();
        self.work(
            "Buscando arte…",
            move || Ok(art::local_art(&home, &candidate)),
            move |card, mut choices| {
                if !choices
                    .iter()
                    .any(|(label, _)| label == "Ícone do aplicativo")
                {
                    if let Ok(icon) = picker::themed_image(&app) {
                        choices.push(("Ícone do aplicativo".into(), icon));
                    }
                }
                card.pick_art(app, choices);
            },
        );
    }

    fn pick_art(self: &Rc<Self>, app: Application, mut choices: Vec<art::Choice>) {
        match picker::pick_art(&self.window, &app, &choices) {
            picker::ArtAction::File => {
                if let Some(file) = picker::photo(&self.window) {
                    self.install_image(Some(app), self.ascii_enabled.get(), move || {
                        art::open(&file)
                    });
                }
            }
            picker::ArtAction::Search => {
                let title = app.name.clone();
                self.search_art(app, choices, "steam", &title, "");
            }
            picker::ArtAction::Chosen(index) => {
                let (_, image) = choices.swap_remove(index);
                self.install_image(Some(app), self.ascii_enabled.get(), move || Ok(image));
            }
            picker::ArtAction::Cancel => (),
        }
    }

    fn search_art(
        self: &Rc<Self>,
        app: Application,
        choices: Vec<art::Choice>,
        provider: &str,
        title: &str,
        note: &str,
    ) {
        let Some((provider, title)) = picker::online_query(&self.window, provider, title, note)
        else {
            let weak = Rc::downgrade(self);
            glib::idle_add_local_once(move || {
                if let Some(card) = weak.upgrade().filter(|card| !card.closed.get()) {
                    card.pick_art(app, choices);
                }
            });
            return;
        };
        let term = title.clone();
        if provider == "steam" {
            self.work(
                "Buscando na Steam…",
                move || Ok(art::steam_search(&term)),
                move |card, result| match result {
                    Ok(choices_on_steam) if !choices_on_steam.is_empty() => {
                        if let Some(id) = picker::steam(&card.window, &choices_on_steam) {
                            card.work(
                                "Buscando arte…",
                                move || Ok(art::steam_art(&id)),
                                move |card, found| {
                                    card.finish_search(app, choices, &provider, &title, Ok(found));
                                },
                            );
                        } else {
                            card.search_art(app, choices, &provider, &title, "");
                        }
                    }
                    Ok(_) => card.search_art(
                        app,
                        choices,
                        &provider,
                        &title,
                        "Nenhum jogo encontrado na Steam.",
                    ),
                    Err(error) => card.search_art(app, choices, &provider, &title, &error),
                },
            );
        } else {
            self.work(
                "Buscando arte…",
                move || Ok(art::console_art(&term)),
                move |card, found| {
                    card.finish_search(app, choices, &provider, &title, found);
                },
            );
        }
    }

    fn finish_search(
        self: &Rc<Self>,
        app: Application,
        choices: Vec<art::Choice>,
        provider: &str,
        title: &str,
        images: Outcome<Vec<art::Choice>>,
    ) {
        match images {
            Ok(mut images) if !images.is_empty() => {
                images.extend(choices);
                self.pick_art(app, images);
            }
            Ok(_) => self.search_art(
                app,
                choices,
                provider,
                title,
                "Não encontrei arte para essa busca.",
            ),
            Err(error) => self.search_art(app, choices, provider, title, &error),
        }
    }

    fn toggle_ascii(self: &Rc<Self>) {
        let Some(source) = self.source.borrow().clone() else {
            return;
        };
        let app = self.application.borrow().clone();
        self.install_image(
            app,
            !self.ascii_enabled.get(),
            move || Ok((*source).clone()),
        );
    }

    fn save_position(self: &Rc<Self>) {
        let Some(source) = self.source.borrow().clone() else {
            return;
        };
        let store = self.store.clone();
        let id = self.card.clone();
        let app = self.application.borrow().clone();
        let ascii = self.ascii_enabled.get();
        self.work(
            "Salvando posição…",
            move || {
                store.save(
                    &id,
                    app,
                    Some(&art::encode(&source)?),
                    Some(store::snapshot(&id)?),
                    ascii,
                )
            },
            |card, fixed| {
                card.fixed.set(fixed);
                card.update_pin();
            },
        );
    }

    fn unpin(self: &Rc<Self>) {
        let store = self.store.clone();
        let id = self.card.clone();
        self.work(
            "Desafixando widget…",
            move || store.save(&id, None, None, None, true),
            |card, fixed| {
                card.fixed.set(fixed);
                card.update_pin();
            },
        );
    }

    fn context(self: &Rc<Self>, event: Option<&gdk::Event>) {
        let menu = gtk::Menu::new();
        menu.style_context().add_class("widget-menu");
        let has_application = self.application.borrow().is_some();
        let has_image = self.source.borrow().is_some();
        type Action = fn(&Rc<Card>);
        let items: [(&str, Action, bool); 7] = [
            (
                if has_application {
                    "Reconfigurar aplicativo…"
                } else {
                    "Escolher aplicativo…"
                },
                Self::choose_application,
                true,
            ),
            (
                "Trocar arte…",
                |card| {
                    let app = card.application.borrow().clone();
                    if let Some(app) = app {
                        card.load_art(app);
                    }
                },
                has_application,
            ),
            ("Escolher foto…", |card| card.choose_photo(false), true),
            (
                if self.ascii_enabled.get() {
                    "Mostrar foto original"
                } else {
                    "Converter para ASCII"
                },
                Self::toggle_ascii,
                has_image,
            ),
            (
                if self.fixed.get() {
                    "Fixada · salvar nova posição"
                } else {
                    "Fixar para o login"
                },
                Self::save_position,
                has_image,
            ),
            ("Desafixar", Self::unpin, self.fixed.get()),
            ("Fechar widget", |card| card.window.close(), true),
        ];
        for (index, (caption, action, enabled)) in items.into_iter().enumerate() {
            if index == 6 {
                menu.append(&gtk::SeparatorMenuItem::new());
            }
            let button = gtk::MenuItem::with_label(caption);
            button.set_sensitive(enabled && !self.busy.get());
            let weak = Rc::downgrade(self);
            button.connect_activate(move |_| {
                if let Some(card) = weak.upgrade() {
                    action(&card);
                }
            });
            menu.append(&button);
        }
        let owner = RefCell::new(Some(menu.clone()));
        menu.connect_selection_done(move |_| {
            owner.take();
        });
        menu.show_all();
        if let Some(event) = event {
            menu.popup_at_pointer(Some(event));
        } else {
            menu.popup_at_widget(
                &self.art,
                gdk::Gravity::NorthWest,
                gdk::Gravity::SouthWest,
                None,
            );
        }
    }

    fn launch(self: &Rc<Self>, timestamp: u32) {
        let Some(spec) = self.application.borrow().clone() else {
            return;
        };
        let context = gtk::prelude::WidgetExt::display(&self.window).app_launch_context();
        if let Some(context) = &context {
            context.set_timestamp(timestamp);
        }
        let context = context
            .as_ref()
            .map(|ctx| ctx.upcast_ref::<gio::AppLaunchContext>());
        let desktop: Option<gio::AppInfo> = if spec.desktop_id.is_empty() {
            let mut matches = gio::AppInfo::all().into_iter().filter(|app| {
                app.is::<gio::DesktopAppInfo>()
                    && app.should_show()
                    && app.display_name() == spec.name
                    && picker::icon(app) == spec.icon
            });
            matches.next().filter(|_| matches.next().is_none())
        } else {
            gio::DesktopAppInfo::new(&spec.desktop_id).map(|entry| entry.upcast())
        };
        let result = if let Some(desktop) = desktop {
            desktop.launch(&[], context)
        } else if spec.desktop_id.is_empty() && art::valid_steam(&spec.steam) {
            gio::AppInfo::launch_default_for_uri(
                &format!("steam://rungameid/{}", spec.steam),
                context,
            )
        } else {
            self.notice(
                "Atalho indisponível. Reconfigure com o botão direito.",
                true,
            );
            return;
        };
        if let Err(error) = result {
            self.notice(&error.to_string(), true);
        }
    }
}

fn pixbuf(image: RgbaImage) -> Pixbuf {
    let (width, height) = image.dimensions();
    let bytes = glib::Bytes::from_owned(image.into_raw());
    Pixbuf::from_bytes(
        &bytes,
        Colorspace::Rgb,
        true,
        8,
        width as i32,
        height as i32,
        width as i32 * 4,
    )
}

fn cancel(handle: &RefCell<Option<glib::SourceId>>) {
    if let Some(handle) = handle.take() {
        handle.remove();
    }
}

fn background<T: Send + 'static>(
    run: impl FnOnce() -> Outcome<T> + Send + 'static,
    done: impl FnOnce(Outcome<T>) + 'static,
) {
    let (send, receive) = mpsc::sync_channel(1);
    let result = std::thread::Builder::new()
        .name("nagara-art".into())
        .spawn(move || {
            let _ = send.send(run());
        });
    if let Err(error) = result {
        done(Err(message(error)));
        return;
    }
    let mut done = Some(done);
    glib::timeout_add_local(Duration::from_millis(25), move || {
        let result = match receive.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return glib::ControlFlow::Continue,
            Err(mpsc::TryRecvError::Disconnected) => Err("Falha ao processar a arte.".into()),
        };
        if let Some(done) = done.take() {
            done(result);
        }
        glib::ControlFlow::Break
    });
}
