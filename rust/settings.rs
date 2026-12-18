mod bluetooth;
mod files;
mod launcher;
mod pages;
mod shortcuts;

use crate::{Paths, Result, catalog, theme};
use gtk::{gdk, gio, glib, prelude::*};
use std::{cell::RefCell, rc::Rc};

const APP_ID: &str = "local.nagara.Settings";
const PAGES: &[(&str, &str, &str, &str)] = &[
    (
        "appearance",
        "Aparência",
        "applications-graphics-symbolic",
        "paletas tema papel de parede wallpaper cursor fonte tipografia",
    ),
    (
        "bar",
        "Barra superior",
        "view-more-symbolic",
        "waybar relógio bandeja workspace opacidade altura módulos",
    ),
    (
        "launcher",
        "Lançador",
        "view-app-grid-symbolic",
        "programas atalhos aplicativo pesquisa animação ícones",
    ),
    (
        "windows",
        "Janelas",
        "view-restore-symbolic",
        "borda sombra transparência cantos animações layout desfoque",
    ),
    (
        "displays",
        "Monitores",
        "video-display-symbolic",
        "telas disposição posição resolução saída escala",
    ),
    (
        "shortcuts",
        "Atalhos",
        "input-keyboard-symbolic",
        "teclado teclas super caps combinação repetição",
    ),
    (
        "notifications",
        "Notificações",
        "preferences-system-notifications-symbolic",
        "mako avisos não perturbe duração lembretes",
    ),
    (
        "audio",
        "Áudio",
        "audio-speakers-symbolic",
        "volume microfone saída entrada aplicativos som pipewire",
    ),
    (
        "media",
        "Mídia",
        "audio-x-generic-symbolic",
        "spotify reprodução música faixa playerctl",
    ),
    (
        "capture",
        "Captura",
        "camera-photo-symbolic",
        "shotori screenshot gravação captura de tela",
    ),
    (
        "network",
        "Conexões",
        "network-wireless-symbolic",
        "wifi ethernet rede vpn dns sem fio",
    ),
    (
        "bluetooth",
        "Bluetooth",
        "bluetooth-symbolic",
        "fone dispositivos parear codec bateria",
    ),
    (
        "system",
        "Sistema",
        "computer-symbolic",
        "desempenho cpu ram temperatura sessão versão",
    ),
];

pub(super) fn run(paths: &Paths, initial: Option<&str>) -> Result<i32> {
    glib::set_prgname(Some(APP_ID));
    gtk::init()?;
    let paths = Rc::new(Paths {
        root: paths.root.clone(),
        home: paths.home.clone(),
        config: paths.config.clone(),
        state: paths.state.clone(),
    });
    let initial = initial
        .filter(|key| PAGES.iter().any(|page| page.0 == *key))
        .unwrap_or("appearance")
        .to_owned();
    let app = gtk::Application::new(Some(APP_ID), gio::ApplicationFlags::HANDLES_COMMAND_LINE);
    app.connect_command_line(|app, invocation| {
        let initial = invocation
            .arguments()
            .get(1)
            .and_then(|arg| arg.to_str())
            .filter(|arg| PAGES.iter().any(|page| page.0 == *arg))
            .unwrap_or("appearance")
            .to_owned();
        app.activate_action("page", Some(&initial.to_variant()));
        0
    });
    let page_action = gio::SimpleAction::new("page", Some(glib::VariantTy::STRING));
    let current_ui = RefCell::new(std::rc::Weak::<Ui>::new());
    let weak_app = app.downgrade();
    page_action.connect_activate(move |_, parameter| {
        let Some(app) = weak_app.upgrade() else {
            return;
        };
        let page = parameter
            .and_then(|value| value.str())
            .unwrap_or("appearance");
        let existing = current_ui.borrow().upgrade();
        if let Some(ui) = existing {
            ui.open(page);
            ui.window.present();
        } else {
            let ui = Ui::new(&app, paths.clone());
            current_ui.replace(Rc::downgrade(&ui));
            ui.open(page);
            ui.window.show_all();
            ui.window.present();
        }
    });
    app.add_action(&page_action);
    Ok(i32::from(app.run_with_args(&[APP_ID, &initial])))
}

struct Ui {
    paths: Rc<Paths>,
    window: gtk::ApplicationWindow,
    header: gtk::Label,
    search: gtk::SearchEntry,
    scroller: gtk::ScrolledWindow,
    status: gtk::Label,
    nav: Vec<(String, gtk::Button)>,
    current: RefCell<String>,
    provider: RefCell<Option<gtk::CssProvider>>,
}

fn style<W: IsA<gtk::Widget>>(widget: W, class: &str) -> W {
    widget.style_context().add_class(class);
    widget
}

fn horizontal(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Horizontal, spacing)
}
fn vertical(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, spacing)
}

fn label(text: &str, class: &str) -> gtk::Label {
    let label = style(gtk::Label::new(Some(text)), class);
    label.set_xalign(0.0);
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    label
}

fn icon(name: &str) -> gtk::Image {
    gtk::Image::from_icon_name(Some(name), gtk::IconSize::Button)
}

fn button(text: &str, class: &str, symbol: Option<&str>) -> gtk::Button {
    let button = style(gtk::Button::new(), class);
    if let Some(symbol) = symbol {
        let elements = horizontal(8);
        elements.pack_start(&icon(symbol), false, false, 0);
        if !text.is_empty() {
            elements.pack_start(&label(text, "button-label"), true, true, 0);
        }
        button.add(&elements);
    } else if !text.is_empty() {
        button.set_label(text);
    }
    button
}

fn section(page: &gtk::Box, text: &str) -> gtk::Box {
    page.pack_start(&label(text, "section-title"), false, false, 0);
    let group = style(vertical(0), "settings-card");
    page.pack_start(&group, false, false, 0);
    group
}

fn row(
    group: &gtk::Box,
    symbol: &str,
    title: &str,
    description: &str,
    control: &impl IsA<gtk::Widget>,
) {
    if !group.children().is_empty() {
        group.pack_start(
            &gtk::Separator::new(gtk::Orientation::Horizontal),
            false,
            false,
            0,
        );
    }
    let entry = style(horizontal(10), "setting-row");
    let badge = style(icon(symbol), "row-icon");
    entry.pack_start(&badge, false, false, 0);
    let text = vertical(3);
    text.pack_start(&label(title, "setting-title"), false, false, 0);
    if !description.is_empty() {
        let details = label(description, "setting-detail");
        details.set_max_width_chars(48);
        text.pack_start(&details, false, false, 0);
    }
    entry.pack_start(&text, true, true, 0);
    control.set_valign(gtk::Align::Center);
    entry.pack_end(control, false, false, 0);
    group.pack_start(&entry, false, false, 0);
}

impl Ui {
    fn new(app: &gtk::Application, paths: Rc<Paths>) -> Rc<Self> {
        let window = gtk::ApplicationWindow::builder()
            .application(app)
            .title("Configurações")
            .default_width(1030)
            .default_height(740)
            .decorated(false)
            .build();
        window.set_widget_name("nagara-settings");
        window.set_size_request(650, 470);
        window.set_app_paintable(true);
        if let Some(visual) = WidgetExt::screen(&window).and_then(|screen| screen.rgba_visual()) {
            window.set_visual(Some(&visual));
        }
        let shell = style(horizontal(0), "settings-frame");
        window.add(&shell);
        let sidebar = style(vertical(12), "settings-sidebar");
        sidebar.set_size_request(194, -1);
        shell.pack_start(&sidebar, false, false, 0);
        let brand = style(horizontal(10), "settings-brand");
        brand.pack_start(
            &style(icon("emblem-system-symbolic"), "brand-icon"),
            false,
            false,
            0,
        );
        brand.pack_start(&label("Configurações", "brand-name"), true, true, 0);
        sidebar.pack_start(&brand, false, false, 0);

        let nav_scroll = scroll();
        let nav_box = vertical(5);
        nav_scroll.add(&nav_box);
        sidebar.pack_start(&nav_scroll, true, true, 0);
        let nav = PAGES
            .iter()
            .map(|(key, title, symbol, _)| {
                let item = button(title, "nav-button", Some(symbol));
                nav_box.pack_start(&item, false, false, 0);
                (key.to_string(), item)
            })
            .collect::<Vec<_>>();
        let content = vertical(0);
        shell.pack_start(&content, true, true, 0);
        let drag = gtk::EventBox::new();
        drag.set_visible_window(false);
        let top = style(horizontal(12), "settings-header");
        drag.add(&top);
        content.pack_start(&drag, false, false, 0);
        let header = label("Configurações", "headline");
        top.pack_start(&header, true, true, 0);
        let search = style(gtk::SearchEntry::new(), "settings-search");
        search.set_placeholder_text(Some("Buscar ajustes"));
        search.set_width_chars(17);
        top.pack_start(&search, false, false, 0);
        let close = button("", "close-button", Some("window-close-symbolic"));
        close.set_tooltip_text(Some("Fechar"));
        if let Some(accessible) = close.accessible() {
            accessible.set_name("Fechar");
        }
        top.pack_end(&close, false, false, 0);
        let scroller = scroll();
        content.pack_start(&scroller, true, true, 0);
        let status = label("", "settings-status");
        status.set_no_show_all(true);
        status.set_line_wrap(true);
        content.pack_end(&status, false, false, 0);
        let ui = Rc::new(Self {
            paths,
            window,
            header,
            search,
            scroller,
            status,
            nav,
            current: RefCell::new("appearance".into()),
            provider: RefCell::new(None),
        });
        ui.refresh_theme();
        for (key, item) in &ui.nav {
            let key = key.clone();
            let ui = Rc::downgrade(&ui);
            item.connect_clicked(move |_| {
                if let Some(ui) = ui.upgrade() {
                    ui.search.set_text("");
                    ui.open(&key);
                }
            });
        }
        let weak = Rc::downgrade(&ui);
        ui.search.connect_search_changed(move |entry| {
            if let Some(ui) = weak.upgrade() {
                ui.search_results(entry.text().as_str());
            }
        });
        let weak = Rc::downgrade(&ui);
        ui.search.connect_activate(move |entry| {
            if let Some(ui) = weak.upgrade() {
                let query = catalog::folded(entry.text().as_str());
                if !query.trim().is_empty()
                    && let Some((key, ..)) = PAGES.iter().find(|page| matches_search(page, &query))
                {
                    ui.search.set_text("");
                    ui.open(key);
                }
            }
        });
        let window = ui.window.downgrade();
        close.connect_clicked(move |_| {
            if let Some(window) = window.upgrade() {
                window.close();
            }
        });
        let window = ui.window.downgrade();
        drag.connect_button_press_event(move |_, event| {
            if event.button() == 1
                && let Some(window) = window.upgrade()
            {
                let (x, y) = event.root();
                window.begin_move_drag(1, x as i32, y as i32, event.time());
            }
            glib::Propagation::Proceed
        });
        let weak = Rc::downgrade(&ui);
        ui.window.connect_key_press_event(move |window, event| {
            if let Some(ui) = weak.upgrade() {
                if event.keyval() == gdk::keys::constants::Escape {
                    if ui.search.text().is_empty() {
                        window.close();
                    } else {
                        ui.search.set_text("");
                    }
                    return glib::Propagation::Stop;
                }
                if event.keyval() == gdk::keys::constants::f
                    && event.state().contains(gdk::ModifierType::CONTROL_MASK)
                {
                    ui.search.grab_focus();
                    return glib::Propagation::Stop;
                }
            }
            glib::Propagation::Proceed
        });

        let watches = [
            ui.paths.state.join("endeavouros/current"),
            ui.paths.config.join("umbriel"),
        ]
        .into_iter()
        .filter_map(|path| {
            gio::File::for_path(path)
                .monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
                .ok()
        })
        .collect::<Vec<_>>();
        for monitor in &watches {
            let weak = Rc::downgrade(&ui);
            monitor.connect_changed(move |_, file, other, _| {
                let matches = |file: &gio::File| {
                    file.basename().is_some_and(|name| {
                        matches!(
                            name.to_str(),
                            Some("colors.toml" | "config.toml" | "nagara-colors.toml")
                        )
                    })
                };
                if (matches(file) || other.is_some_and(matches))
                    && let Some(ui) = weak.upgrade()
                {
                    ui.refresh_theme();
                }
            });
        }
        let lifetime = RefCell::new(Some((Rc::clone(&ui), watches)));
        ui.window.connect_destroy(move |_| {
            if let Some((ui, watches)) = lifetime.take() {
                for watch in watches {
                    watch.cancel();
                }
                if let Some(provider) = ui.provider.take()
                    && let Some(screen) = WidgetExt::screen(&ui.window)
                {
                    gtk::StyleContext::remove_provider_for_screen(&screen, &provider);
                }
            }
        });
        ui
    }

    fn page(&self) -> gtk::Box {
        if let Some(child) = self.scroller.child() {
            self.scroller.remove(&child);
        }
        let page = style(vertical(13), "settings-page");
        self.scroller.add(&page);
        self.scroller.vadjustment().set_value(0.0);
        page
    }

    fn open(self: &Rc<Self>, key: &str) {
        let (_, title, _, _) = PAGES.iter().find(|page| page.0 == key).unwrap_or(&PAGES[0]);
        self.current.replace(key.to_owned());
        self.header.set_text(title);
        self.status.hide();
        for (name, item) in &self.nav {
            let context = item.style_context();
            if name == key {
                context.add_class("nav-active");
            } else {
                context.remove_class("nav-active");
            }
        }
        let page = self.page();
        pages::populate(self, key, &page);
        page.show_all();
    }

    fn search_results(self: &Rc<Self>, input: &str) {
        let query = catalog::folded(input);
        if query.trim().is_empty() {
            let page = self.current.borrow().clone();
            self.open(&page);
            return;
        }
        self.header.set_text("Buscar ajustes");
        let results = self.page();
        let mut found = false;
        for page in PAGES.iter().filter(|page| matches_search(page, &query)) {
            let result = button(page.1, "search-result", Some(page.2));
            let weak = Rc::downgrade(self);
            let key = page.0;
            result.connect_clicked(move |_| {
                if let Some(ui) = weak.upgrade() {
                    ui.search.set_text("");
                    ui.open(key);
                }
            });
            results.pack_start(&result, false, false, 0);
            found = true;
        }
        if !found {
            results.add(&label("Nenhum ajuste encontrado", "setting-detail"));
        }
        results.show_all();
    }

    fn refresh_theme(&self) {
        match theme::provider(
            &self.paths,
            "settings.css",
            "#nagara-settings .settings-frame, #nagara-settings .window-sample-frame, #nagara-settings .launcher-preview-surface",
            None,
        ) {
            Ok(provider) => {
                if let Some(screen) = WidgetExt::screen(&self.window) {
                    gtk::StyleContext::add_provider_for_screen(
                        &screen,
                        &provider,
                        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
                    );
                    if let Some(previous) = self.provider.replace(Some(provider)) {
                        gtk::StyleContext::remove_provider_for_screen(&screen, &previous);
                    }
                }
            }
            Err(error) => self.status(&error.to_string(), true),
        }
    }

    fn status(&self, text: &str, error: bool) {
        self.status.set_text(text);
        let style = self.status.style_context();
        if error {
            style.add_class("status-error");
        } else {
            style.remove_class("status-error");
        }
        self.status.show();
    }

    fn report(&self, result: Result<()>) -> bool {
        match result {
            Ok(()) => {
                self.status("Ajuste salvo", false);
                true
            }
            Err(error) => {
                self.status(&error.to_string(), true);
                false
            }
        }
    }

    fn command(&self, args: &[&str]) -> Result<String> {
        files::command(args)
    }

    fn launch(&self, args: &[&str]) {
        if let Err(error) = std::process::Command::new(args[0]).args(&args[1..]).spawn() {
            self.status(&error.to_string(), true);
        }
    }

    fn nagara(&self) -> std::path::PathBuf {
        self.paths.root.join("nagara")
    }

    fn open_page_button(self: &Rc<Self>, title: &str, key: &'static str) -> gtk::Button {
        let control = button(title, "action", None);
        let weak = Rc::downgrade(self);
        control.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                ui.open(key);
            }
        });
        control
    }
}

fn matches_search(page: &(&str, &str, &str, &str), query: &str) -> bool {
    let terms = catalog::folded(&format!("{} {}", page.1, page.3));
    query.split_whitespace().all(|word| terms.contains(word))
}

fn scroll() -> gtk::ScrolledWindow {
    let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll
}

fn toggle(
    ui: &Rc<Ui>,
    active: bool,
    save: impl Fn(&Ui, bool) -> Result<()> + 'static,
) -> gtk::Switch {
    let switch = gtk::Switch::new();
    switch.set_active(active);
    let weak = Rc::downgrade(ui);
    switch.connect_state_set(move |_, next| {
        if weak.upgrade().is_some_and(|ui| ui.report(save(&ui, next))) {
            glib::Propagation::Proceed
        } else {
            glib::Propagation::Stop
        }
    });
    switch
}

fn slider(
    ui: &Rc<Ui>,
    current: i32,
    min: i32,
    max: i32,
    unit: &str,
    save: impl Fn(&Ui, i32) -> Result<()> + 'static,
) -> gtk::Box {
    let control = horizontal(8);
    let value = gtk::Scale::with_range(gtk::Orientation::Horizontal, min.into(), max.into(), 1.0);
    value.set_draw_value(false);
    value.set_size_request(140, -1);
    value.set_value(current.clamp(min, max).into());
    let unit = unit.to_owned();
    let readout = label(&format!("{}{unit}", value.value().round()), "setting-value");
    readout.set_width_chars(7);
    let apply = button("Aplicar", "action", None);
    apply.set_sensitive(false);
    let committed = std::cell::Cell::new(value.value().round() as i32);
    let committed = Rc::new(committed);
    let previous = committed.clone();
    let update = readout.clone();
    let changed = apply.clone();
    value.connect_value_changed(move |value| {
        let next = value.value().round() as i32;
        update.set_text(&format!("{next}{unit}"));
        changed.set_sensitive(next != previous.get());
    });
    let weak = Rc::downgrade(ui);
    let scale = value.clone();
    apply.connect_clicked(move |apply| {
        let next = scale.value().round() as i32;
        if weak.upgrade().is_some_and(|ui| ui.report(save(&ui, next))) {
            committed.set(next);
            apply.set_sensitive(false);
        }
    });
    control.pack_start(&value, false, false, 0);
    control.pack_start(&readout, false, false, 0);
    control.pack_start(&apply, false, false, 0);
    control
}

fn choice(
    ui: &Rc<Ui>,
    entries: &[(&str, &str)],
    selected: &str,
    save: impl Fn(&Ui, &str) -> Result<()> + 'static,
) -> gtk::ComboBoxText {
    let combo = style(gtk::ComboBoxText::new(), "settings-combo");
    for (key, title) in entries {
        combo.append(Some(key), title);
    }
    combo.set_active_id(Some(selected));
    let current = RefCell::new(selected.to_owned());
    let restoring = std::cell::Cell::new(false);
    let weak = Rc::downgrade(ui);
    combo.connect_changed(move |combo| {
        if restoring.get() {
            return;
        }
        if let (Some(ui), Some(next)) = (weak.upgrade(), combo.active_id()) {
            if ui.report(save(&ui, next.as_str())) {
                current.replace(next.to_string());
            } else {
                restoring.set(true);
                combo.set_active_id(Some(&current.borrow()));
                restoring.set(false);
            }
        }
    });
    combo
}
