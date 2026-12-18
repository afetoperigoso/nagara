use super::{Ui, button, choice, horizontal, label, row, section, style, toggle, vertical};
use gtk::{gio, glib, glib::variant::ObjectPath, prelude::*};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap},
    rc::{Rc, Weak},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

const BLUEZ: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
const BATTERY: &str = "org.bluez.Battery1";
const MANAGER: &str = "org.bluez.AgentManager1";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const OBJECTS: &str = "org.freedesktop.DBus.ObjectManager";
type Properties = HashMap<String, glib::Variant>;
type Objects = HashMap<ObjectPath, HashMap<String, Properties>>;
type Response = Result<glib::Variant, glib::Error>;

const AGENT_XML: &str = r#"<node><interface name="org.bluez.Agent1">
 <method name="Release"/>
 <method name="Cancel"/>
 <method name="RequestPinCode"><arg type="o" direction="in"/><arg type="s" direction="out"/></method>
 <method name="DisplayPinCode"><arg type="o" direction="in"/><arg type="s" direction="in"/></method>
 <method name="RequestPasskey"><arg type="o" direction="in"/><arg type="u" direction="out"/></method>
 <method name="DisplayPasskey"><arg type="o" direction="in"/><arg type="u" direction="in"/><arg type="q" direction="in"/></method>
 <method name="RequestConfirmation"><arg type="o" direction="in"/><arg type="u" direction="in"/></method>
 <method name="RequestAuthorization"><arg type="o" direction="in"/></method>
 <method name="AuthorizeService"><arg type="o" direction="in"/><arg type="s" direction="in"/></method>
</interface></node>"#;

thread_local! {
    static AGENTS: RefCell<HashMap<String, Weak<Bluetooth>>> = RefCell::default();
}
static AGENT_SEQUENCE: AtomicU64 = AtomicU64::new(1);

struct Agent {
    path: ObjectPath,
    id: gio::RegistrationId,
    owner: String,
}

struct Prompt {
    dialog: gtk::MessageDialog,
    invocation: Option<gio::DBusMethodInvocation>,
}

#[derive(Clone)]
struct Device {
    id: ObjectPath,
    name: String,
    address: String,
    icon: String,
    connected: bool,
    paired: bool,
    trusted: bool,
    nearby: bool,
    battery: Option<u8>,
}

struct Bluetooth {
    ui: Weak<Ui>,
    page: gtk::Box,
    status: gtk::Label,
    power: gtk::Switch,
    discoverable: gtk::Switch,
    adapter_choices: gtk::ComboBoxText,
    scan: gtk::Button,
    saved: gtk::Box,
    nearby: gtk::Box,
    reveal: gtk::Revealer,
    refresh_pending: RefCell<Option<glib::SourceId>>,
    scan_timer: RefCell<Option<glib::SourceId>>,
    bus: RefCell<Option<gio::DBusConnection>>,
    subscriptions: RefCell<Vec<gio::SignalSubscriptionId>>,
    objects: RefCell<Objects>,
    selected: RefCell<Option<ObjectPath>>,
    selected_id: RefCell<Option<ObjectPath>>,
    starting: Cell<bool>,
    syncing: Cell<bool>,
    alive: Cell<bool>,
    scan_adapter: RefCell<Option<ObjectPath>>,
    has_searched: Cell<bool>,
    pairing: RefCell<Option<ObjectPath>>,
    pairing_id: Cell<u64>,
    agent: RefCell<Option<Agent>>,
    prompt: RefCell<Option<Prompt>>,
}

pub(super) fn populate(ui: &Rc<Ui>, target: &gtk::Box) {
    let page = vertical(13);
    target.add(&page);
    let adapter = section(&page, "Bluetooth");
    let controls = horizontal(8);
    let status = label("Lendo adaptador…", "setting-detail");
    let power = gtk::Switch::new();
    power.set_sensitive(false);
    name(&power, "Ativar Bluetooth");
    controls.add(&status);
    controls.add(&power);
    row(
        &adapter,
        "bluetooth-symbolic",
        "Bluetooth",
        "Rádio e dispositivos do sistema",
        &controls,
    );

    let devices = horizontal(8);
    devices.pack_start(&label("Meus dispositivos", "section-title"), true, true, 0);
    let scan = button("Buscar dispositivos", "primary", None);
    scan.set_sensitive(false);
    devices.add(&scan);
    page.add(&devices);
    let saved = style(vertical(0), "settings-card");
    page.add(&saved);

    let nearby_container = vertical(8);
    nearby_container.add(&label("Por perto", "section-title"));
    let nearby = style(vertical(0), "settings-card");
    nearby_container.add(&nearby);
    let reveal = gtk::Revealer::new();
    reveal.set_transition_type(gtk::RevealerTransitionType::SlideDown);
    reveal.set_transition_duration(180);
    reveal.add(&nearby_container);
    page.add(&reveal);

    let advanced = section(&page, "Adaptador e visibilidade");
    let adapter_choices = style(gtk::ComboBoxText::new(), "settings-combo");
    name(&adapter_choices, "Adaptador Bluetooth");
    row(
        &advanced,
        "bluetooth-symbolic",
        "Adaptador",
        "Selecione o adaptador a gerenciar",
        &adapter_choices,
    );
    let discoverable = gtk::Switch::new();
    discoverable.set_sensitive(false);
    name(&discoverable, "Deixar Bluetooth visível");
    row(
        &advanced,
        "network-transmit-symbolic",
        "Visível para outros dispositivos",
        "Visibilidade do computador",
        &discoverable,
    );

    let adapter_options = button(
        "Abrir adaptadores",
        "action",
        Some("emblem-system-symbolic"),
    );
    let weak = Rc::downgrade(ui);
    adapter_options.connect_clicked(move |_| {
        if let Some(ui) = weak.upgrade() {
            ui.launch(&["blueman-adapters"]);
        }
    });
    row(
        &advanced,
        "emblem-system-symbolic",
        "Mais opções do adaptador",
        "Configurações avançadas do Blueman",
        &adapter_options,
    );

    let audio = section(&page, "Áudio dos fones");
    let to_audio = ui.open_page_button("Abrir Áudio", "audio");
    row(
        &audio,
        "audio-headphones-symbolic",
        "Perfil e saída de áudio",
        "Configure os dispositivos Bluetooth conectados",
        &to_audio,
    );

    let autoswitch = "bluetooth.autoswitch-to-headset-profile";
    if let Ok(output) = ui.command(&["wpctl", "settings", autoswitch]) {
        let value = output
            .lines()
            .find_map(|line| line.trim().strip_prefix("Value: "))
            .unwrap_or("false");
        row(
            &audio,
            "audio-input-microphone-symbolic",
            "Microfone automático",
            "Ativar perfil de headset ao gravar",
            &toggle(ui, value.starts_with("true"), move |ui, next| {
                ui.command(&[
                    "wpctl",
                    "settings",
                    "--save",
                    autoswitch,
                    if next { "true" } else { "false" },
                ])
                .map(|_| ())
            }),
        );
    }
    let preference = "bluetooth.profile-preference";
    if let Ok(output) = ui.command(&["wpctl", "settings", preference]) {
        let value = output
            .lines()
            .find_map(|line| line.trim().strip_prefix("Value: "))
            .unwrap_or("quality");
        row(
            &audio,
            "audio-headphones-symbolic",
            "Preferência de áudio",
            "",
            &choice(
                ui,
                &[("quality", "Qualidade"), ("latency", "Menor latência")],
                if value.contains("latency") {
                    "latency"
                } else {
                    "quality"
                },
                move |ui, next| {
                    ui.command(&["wpctl", "settings", "--save", preference, next])
                        .map(|_| ())
                },
            ),
        );
    }

    let this = Rc::new(Bluetooth {
        ui: Rc::downgrade(ui),
        page,
        status,
        power,
        discoverable,
        adapter_choices,
        scan,
        saved,
        nearby,
        reveal,
        refresh_pending: RefCell::new(None),
        scan_timer: RefCell::new(None),
        bus: RefCell::new(None),
        subscriptions: RefCell::new(Vec::new()),
        objects: RefCell::new(HashMap::new()),
        selected: RefCell::new(None),
        selected_id: RefCell::new(None),
        starting: Cell::new(false),
        syncing: Cell::new(false),
        alive: Cell::new(true),
        scan_adapter: RefCell::new(None),
        has_searched: Cell::new(false),
        pairing: RefCell::new(None),
        pairing_id: Cell::new(0),
        agent: RefCell::new(None),
        prompt: RefCell::new(None),
    });
    this.bind();
    this.connect();
}

fn name(widget: &impl IsA<gtk::Widget>, title: &str) {
    if let Some(accessible) = widget.accessible() {
        accessible.set_name(title);
    }
}

impl Bluetooth {
    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        gio::bus_get(
            gio::BusType::System,
            gio::Cancellable::NONE,
            move |result| {
                let Some(this) = weak.upgrade().filter(|page| page.alive.get()) else {
                    return;
                };
                match result {
                    Ok(bus) => this.attach(bus),
                    Err(error) => {
                        this.status.set_text("Serviço Bluetooth indisponível");
                        this.report(&error.to_string(), true);
                    }
                }
            },
        );
    }

    fn attach(self: &Rc<Self>, bus: gio::DBusConnection) {
        for (sender, interface, member, arg0) in [
            (BLUEZ, OBJECTS, None, None),
            (BLUEZ, PROPERTIES, Some("PropertiesChanged"), None),
            (
                "org.freedesktop.DBus",
                "org.freedesktop.DBus",
                Some("NameOwnerChanged"),
                Some(BLUEZ),
            ),
        ] {
            let weak = Rc::downgrade(self);
            let id = bus.signal_subscribe(
                Some(sender),
                Some(interface),
                member,
                None,
                arg0,
                gio::DBusSignalFlags::NONE,
                move |_, _, _, _, _, _| {
                    if let Some(this) = weak.upgrade() {
                        this.schedule();
                    }
                },
            );
            self.subscriptions.borrow_mut().push(id);
        }
        self.bus.replace(Some(bus));
        self.refresh();
    }

    fn bind(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.scan.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.scan();
            }
        });
        for (switch, key) in [
            (&self.power, "Powered"),
            (&self.discoverable, "Discoverable"),
        ] {
            let weak = Rc::downgrade(self);
            switch.connect_state_set(move |_, active| {
                if let Some(this) = weak.upgrade() {
                    if this.syncing.get() {
                        return glib::Propagation::Proceed;
                    }
                    if let Some(path) = this.selected.borrow().clone() {
                        this.set_property(&path, ADAPTER, key, active.to_variant());
                    }
                }
                glib::Propagation::Stop
            });
        }
        let weak = Rc::downgrade(self);
        self.adapter_choices.connect_changed(move |choice| {
            let Some(this) = weak.upgrade().filter(|this| !this.syncing.get()) else {
                return;
            };
            this.stop_scan();
            this.has_searched.set(false);
            this.selected_id.replace(
                choice
                    .active_id()
                    .and_then(|id| ObjectPath::try_from(id.as_str()).ok()),
            );
            this.render();
        });
        let life = RefCell::new(Some(Rc::clone(self)));
        self.page.connect_destroy(move |_| {
            if let Some(this) = life.take() {
                this.cleanup();
            }
        });
        let weak = Rc::downgrade(self);
        self.page.connect_unmap(move |_| {
            if let Some(this) = weak.upgrade() {
                this.stop_scan();
            }
        });
    }

    fn cleanup(&self) {
        self.alive.set(false);
        self.stop_scan();
        if let Some(id) = self.refresh_pending.take() {
            id.remove();
        }
        self.cancel_pairing();
        if let Some(bus) = self.bus.borrow_mut().take() {
            for id in self.subscriptions.take() {
                bus.signal_unsubscribe(id);
            }
        }
    }

    fn fire(&self, path: &str, interface: &str, method: &str, args: Option<&glib::Variant>) {
        if let Some(bus) = self.bus.borrow().as_ref() {
            bus.call(
                Some(BLUEZ),
                path,
                interface,
                method,
                args,
                None,
                gio::DBusCallFlags::NONE,
                8_000,
                gio::Cancellable::NONE,
                |_| {},
            );
        }
    }

    fn call(
        &self,
        path: &str,
        interface: &str,
        method: &str,
        args: Option<&glib::Variant>,
        timeout: i32,
        complete: impl FnOnce(Response) + 'static,
    ) {
        if let Some(bus) = self.bus.borrow().as_ref() {
            bus.call(
                Some(BLUEZ),
                path,
                interface,
                method,
                args,
                None,
                gio::DBusCallFlags::NONE,
                timeout,
                gio::Cancellable::NONE,
                complete,
            );
        }
    }

    fn report(&self, message: &str, error: bool) {
        if let Some(ui) = self.ui.upgrade() {
            ui.status(message, error);
        }
    }

    fn schedule(self: &Rc<Self>) {
        if !self.alive.get() || self.refresh_pending.borrow().is_some() {
            return;
        }
        let weak = Rc::downgrade(self);
        self.refresh_pending
            .replace(Some(glib::timeout_add_local_once(
                Duration::from_millis(180),
                move || {
                    if let Some(this) = weak.upgrade() {
                        this.refresh_pending.take();
                        this.refresh();
                    }
                },
            )));
    }

    fn refresh(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.call(
            "/",
            OBJECTS,
            "GetManagedObjects",
            None,
            3_000,
            move |result| {
                let Some(this) = weak.upgrade().filter(|this| this.alive.get()) else {
                    return;
                };
                let objects = result
                    .ok()
                    .and_then(|result| result.get::<(Objects,)>().map(|value| value.0));
                let absent = objects.is_none();
                this.objects.replace(objects.unwrap_or_default());
                this.render();
                if absent {
                    this.status.set_text("Serviço BlueZ indisponível");
                }
            },
        );
    }

    fn render(self: &Rc<Self>) {
        let objects = self.objects.borrow();
        let adapters: BTreeMap<_, _> = objects
            .iter()
            .filter_map(|(path, item)| item.get(ADAPTER).map(|props| (path, props)))
            .collect();
        let chosen = self.selected_id.borrow();
        let selected = chosen
            .as_ref()
            .and_then(|path| {
                adapters
                    .get_key_value(&path)
                    .map(|(path, _)| (*path).clone())
            })
            .or_else(|| adapters.keys().next().map(|path| (*path).clone()));
        let properties = selected
            .as_ref()
            .and_then(|selected| adapters.get(&selected))
            .copied();
        let powered = properties.is_some_and(|properties| flag(properties, "Powered"));
        let visible = properties.is_some_and(|properties| flag(properties, "Discoverable"));
        self.selected.replace(selected.clone());

        let mut devices = devices(&objects, selected.as_ref());
        let connected = devices.iter().filter(|device| device.connected).count();
        self.status.set_text(&if selected.is_none() {
            "Nenhum adaptador encontrado".into()
        } else if !powered {
            "Desligado".into()
        } else if connected == 0 {
            "Ativo".into()
        } else if connected == 1 {
            "1 conectado".into()
        } else {
            format!("{connected} conectados")
        });
        self.syncing.set(true);
        self.adapter_choices.remove_all();
        for (path, properties) in &adapters {
            let alias = text(properties, "Alias").unwrap_or_else(|| "Bluetooth".into());
            let leaf = path.rsplit('/').next().unwrap_or("hci");
            self.adapter_choices
                .append(Some(path.as_ref()), &format!("{alias} · {leaf}"));
        }
        self.adapter_choices
            .set_active_id(selected.as_ref().map(|value| value.as_ref()));
        self.adapter_choices.set_sensitive(adapters.len() > 1);
        self.power.set_sensitive(selected.is_some());
        self.power.set_active(powered);
        self.discoverable.set_sensitive(powered);
        self.discoverable.set_active(visible);
        let searching = self.starting.get() || self.scan_adapter.borrow().is_some();
        self.scan.set_label(if searching {
            "Parar busca"
        } else {
            "Buscar dispositivos"
        });
        self.scan.set_sensitive(powered && !self.starting.get());
        self.reveal
            .set_reveal_child(powered && (searching || self.has_searched.get()));
        self.syncing.set(false);
        drop(chosen);
        drop(objects);

        devices
            .sort_by_cached_key(|device| (!device.connected, crate::catalog::folded(&device.name)));
        for group in [&self.saved, &self.nearby] {
            for child in group.children() {
                group.remove(&child);
            }
        }
        for device in devices {
            if device.paired || device.connected {
                self.device_row(&self.saved, device, powered);
            } else if device.nearby {
                self.device_row(&self.nearby, device, powered);
            }
        }
        for (group, empty) in [
            (&self.saved, "Nenhum dispositivo pareado"),
            (
                &self.nearby,
                if searching {
                    "Buscando dispositivos…"
                } else {
                    "Nenhum dispositivo encontrado"
                },
            ),
        ] {
            if group.children().is_empty() {
                group.add(&style(label(empty, "setting-detail"), "setting-row"));
            }
            group.show_all();
        }
    }

    fn device_row(self: &Rc<Self>, group: &gtk::Box, device: Device, powered: bool) {
        let notes = if self.pairing.borrow().as_ref() == Some(&device.id) {
            "Pareando…"
        } else if device.connected {
            "Conectado"
        } else if device.paired {
            "Pareado"
        } else {
            "Disponível"
        };
        let mut notes = notes.to_owned();
        if let Some(percent) = device.battery {
            notes.push_str(&format!(" · Bateria {percent}%"));
        }
        if device.trusted {
            notes.push_str(" · Confiável");
        }
        let controls = horizontal(6);
        let choice = if device.connected {
            "Desconectar"
        } else if device.paired {
            "Conectar"
        } else if self.pairing.borrow().as_ref() == Some(&device.id) {
            "Cancelar"
        } else {
            "Parear"
        };
        let action = button(choice, "action", None);
        action.set_sensitive(
            powered
                && (device.paired
                    || device.connected
                    || self.pairing.borrow().is_none()
                    || choice == "Cancelar"),
        );
        let id = device.id.clone();
        let weak = Rc::downgrade(self);
        action.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                match choice {
                    "Conectar" => this.device_action(&id, "Connect"),
                    "Desconectar" => this.device_action(&id, "Disconnect"),
                    "Cancelar" => {
                        this.cancel_pairing();
                        this.render();
                        this.schedule();
                    }
                    _ => this.pair(&id),
                }
            }
        });
        controls.add(&action);
        if device.connected || device.paired {
            let options = button("", "action", Some("view-more-symbolic"));
            name(&options, &format!("Opções de {}", device.name));
            let record = device.clone();
            let weak = Rc::downgrade(self);
            options.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.options(&record);
                }
            });
            controls.add(&options);
        }
        row(group, &device.icon, &device.name, &notes, &controls);
    }

    fn scan(self: &Rc<Self>) {
        if self.scan_adapter.borrow().is_some() {
            self.stop_scan();
            self.render();
            return;
        }
        let Some(adapter) = self.selected.borrow().clone() else {
            return;
        };
        let Some(bus) = self.bus.borrow().clone() else {
            return;
        };
        if self.starting.replace(true) {
            return;
        }
        self.render();
        let weak = Rc::downgrade(self);
        let started = adapter.clone();
        let completion = bus.clone();
        bus.call(
            Some(BLUEZ),
            &adapter,
            ADAPTER,
            "StartDiscovery",
            None,
            None,
            gio::DBusCallFlags::NONE,
            8_000,
            gio::Cancellable::NONE,
            move |result| {
                let Some(this) = weak
                    .upgrade()
                    .filter(|this| this.alive.get() && this.page.is_mapped())
                else {
                    if result.is_ok() {
                        completion.call(
                            Some(BLUEZ),
                            &started,
                            ADAPTER,
                            "StopDiscovery",
                            None,
                            None,
                            gio::DBusCallFlags::NONE,
                            8_000,
                            gio::Cancellable::NONE,
                            |_| {},
                        );
                    }
                    return;
                };
                this.starting.set(false);
                match result {
                    Ok(_) if this.selected.borrow().as_ref() == Some(&started) => {
                        this.scan_adapter.replace(Some(started));
                        this.has_searched.set(true);
                        let weak = Rc::downgrade(&this);
                        this.scan_timer
                            .replace(Some(glib::timeout_add_seconds_local_once(25, move || {
                                if let Some(this) = weak.upgrade() {
                                    this.scan_timer.take();
                                    this.stop_scan();
                                    this.render();
                                }
                            })));
                    }
                    Ok(_) => this.fire(&started, ADAPTER, "StopDiscovery", None),
                    Err(error) => this.report(&error.to_string(), true),
                }
                this.render();
                this.schedule();
            },
        );
    }

    fn stop_scan(&self) {
        if let Some(id) = self.scan_timer.take() {
            id.remove();
        }
        if let Some(path) = self.scan_adapter.take() {
            self.fire(&path, ADAPTER, "StopDiscovery", None);
        }
    }

    fn set_property(
        self: &Rc<Self>,
        path: &ObjectPath,
        interface: &str,
        property: &str,
        value: glib::Variant,
    ) {
        self.modify(
            path,
            PROPERTIES,
            "Set",
            Some((interface, property, value).to_variant()),
        );
    }

    fn device_action(self: &Rc<Self>, path: &ObjectPath, action: &str) {
        self.modify(path, DEVICE, action, None);
    }

    fn modify(
        self: &Rc<Self>,
        path: &str,
        interface: &str,
        method: &str,
        args: Option<glib::Variant>,
    ) {
        let weak = Rc::downgrade(self);
        self.call(
            path,
            interface,
            method,
            args.as_ref(),
            22_000,
            move |result| {
                if let Some(this) = weak.upgrade() {
                    if let Err(error) = result {
                        this.report(&error.to_string(), true);
                    }
                    this.schedule();
                }
            },
        );
    }

    fn options(self: &Rc<Self>, device: &Device) {
        let Some(ui) = self.ui.upgrade() else { return };
        let Some(adapter) = self.selected.borrow().clone() else {
            return;
        };
        let dialog = gtk::Dialog::builder()
            .title(&device.name)
            .transient_for(&ui.window)
            .modal(true)
            .build();
        dialog.set_widget_name("nagara-settings");
        dialog.style_context().add_class("catalog-dialog");
        let content = dialog.content_area();
        content.set_border_width(16);
        content.add(&label(&device.address, "setting-detail"));
        dialog.add_button("Fechar", gtk::ResponseType::Close);
        dialog.add_button(
            if device.trusted {
                "Remover confiança"
            } else {
                "Marcar como confiável"
            },
            gtk::ResponseType::Apply,
        );
        dialog.add_button("Esquecer dispositivo", gtk::ResponseType::Reject);
        dialog.show_all();
        let record = device.clone();
        let weak = Rc::downgrade(self);
        dialog.connect_response(move |dialog, response| {
            dialog.close();
            if let Some(this) = weak.upgrade() {
                if response == gtk::ResponseType::Apply {
                    this.set_property(
                        &record.id,
                        DEVICE,
                        "Trusted",
                        (!record.trusted).to_variant(),
                    );
                } else if response == gtk::ResponseType::Reject {
                    this.confirm_remove(&record, &adapter);
                }
            }
        });
    }

    fn confirm_remove(self: &Rc<Self>, device: &Device, adapter: &ObjectPath) {
        let Some(ui) = self.ui.upgrade() else { return };
        let dialog = gtk::MessageDialog::new(
            Some(&ui.window),
            gtk::DialogFlags::MODAL,
            gtk::MessageType::Question,
            gtk::ButtonsType::Cancel,
            &format!("Esquecer {}?", device.name),
        );
        dialog.set_secondary_text(Some("Será preciso parear de novo para conectar."));
        dialog.add_button("Esquecer", gtk::ResponseType::Ok);
        let weak = Rc::downgrade(self);
        let adapter = adapter.clone();
        let device = device.id.clone();
        dialog.connect_response(move |dialog, response| {
            dialog.close();
            if response == gtk::ResponseType::Ok {
                if let Some(this) = weak.upgrade() {
                    this.modify(
                        &adapter,
                        ADAPTER,
                        "RemoveDevice",
                        Some((device.clone(),).to_variant()),
                    );
                }
            }
        });
        dialog.show_all();
    }

    fn pair(self: &Rc<Self>, device: &ObjectPath) {
        if self.pairing.borrow().is_some() {
            return;
        }
        let Some(bus) = self.bus.borrow().clone() else {
            return;
        };
        self.pairing.replace(Some(device.clone()));
        let sequence = AGENT_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        self.pairing_id.set(sequence);
        self.render();

        let weak = Rc::downgrade(self);
        bus.call(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "GetNameOwner",
            Some(&(BLUEZ,).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            2_000,
            gio::Cancellable::NONE,
            move |result| {
                let Some(this) = weak
                    .upgrade()
                    .filter(|this| this.pairing_is_current(sequence))
                else {
                    return;
                };
                match result {
                    Ok(reply) => {
                        if let Some((owner,)) = reply.get::<(String,)>() {
                            if let Err(error) = this.register(&owner, sequence) {
                                this.finish_pairing(Err(&error.to_string()));
                            }
                        } else {
                            this.finish_pairing(Err("O BlueZ retornou um proprietário inválido."));
                        }
                    }
                    Err(error) => this.finish_pairing(Err(&error.to_string())),
                }
            },
        );
    }

    fn register(
        self: &Rc<Self>,
        owner: &str,
        sequence: u64,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let bus = self
            .bus
            .borrow()
            .clone()
            .ok_or("Conexão com o BlueZ indisponível")?;
        let path =
            ObjectPath::try_from(format!("/local/nagara/Settings/BluetoothAgent{sequence}"))?;
        let node = gio::DBusNodeInfo::for_xml(AGENT_XML)?;
        let interface = node
            .lookup_interface("org.bluez.Agent1")
            .ok_or("Agente BlueZ inválido")?;
        let id = bus.register_object(
            &path,
            &interface,
            |_, sender, path, _, method, args, invocation| {
                let instance =
                    AGENTS.with(|agents| agents.borrow().get(path).and_then(Weak::upgrade));
                if let Some(instance) = instance {
                    instance.agent_method(sender, method, &args, invocation);
                } else {
                    invocation.return_dbus_error(
                        "org.bluez.Error.Canceled",
                        "Agente de pareamento encerrado",
                    );
                }
            },
            |_, _, _, _, _| ().to_variant(),
            |_, _, _, _, _, _| false,
        )?;
        AGENTS.with(|agents| {
            agents
                .borrow_mut()
                .insert(path.as_str().to_owned(), Rc::downgrade(self))
        });
        self.agent.replace(Some(Agent {
            path: path.clone(),
            id,
            owner: owner.to_owned(),
        }));

        let weak = Rc::downgrade(self);
        bus.call(
            Some(owner),
            "/org/bluez",
            MANAGER,
            "RegisterAgent",
            Some(&(path, "KeyboardDisplay").to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            8_000,
            gio::Cancellable::NONE,
            move |result| {
                let Some(this) = weak
                    .upgrade()
                    .filter(|this| this.pairing_is_current(sequence))
                else {
                    return;
                };
                if let Err(error) = result {
                    this.finish_pairing(Err(&error.to_string()));
                    return;
                }
                this.start_pairing(sequence);
            },
        );
        Ok(())
    }

    fn start_pairing(self: &Rc<Self>, sequence: u64) {
        let Some(device) = self.pairing.borrow().clone() else {
            self.unregister();
            return;
        };
        let Some(bus) = self.bus.borrow().clone() else {
            return;
        };
        let Some(owner) = self
            .agent
            .borrow()
            .as_ref()
            .map(|agent| agent.owner.clone())
        else {
            return;
        };
        let weak = Rc::downgrade(self);
        bus.call(
            Some(&owner),
            &device,
            DEVICE,
            "Pair",
            None,
            None,
            gio::DBusCallFlags::NONE,
            90_000,
            gio::Cancellable::NONE,
            move |result| {
                if let Some(this) = weak
                    .upgrade()
                    .filter(|this| this.pairing_is_current(sequence))
                {
                    match result {
                        Ok(_) => this.finish_pairing(Ok(())),
                        Err(error) => this.finish_pairing(Err(&error.to_string())),
                    }
                }
            },
        );
    }

    fn finish_pairing(self: &Rc<Self>, result: Result<(), &str>) {
        self.pairing_id.set(0);
        self.pairing.take();
        self.clear_prompt();
        self.unregister();
        match result {
            Ok(()) => self.report("Dispositivo pareado", false),
            Err(error) => self.report(error, true),
        }
        self.render();
        self.schedule();
    }

    fn pairing_is_current(&self, sequence: u64) -> bool {
        self.alive.get() && self.pairing_id.get() == sequence
    }

    fn cancel_pairing(&self) {
        self.pairing_id.set(0);
        self.clear_prompt();
        if let Some(device) = self.pairing.take()
            && let Some(agent) = self.agent.borrow().as_ref()
            && let Some(bus) = self.bus.borrow().as_ref()
        {
            bus.call(
                Some(&agent.owner),
                &device,
                DEVICE,
                "CancelPairing",
                None,
                None,
                gio::DBusCallFlags::NONE,
                8_000,
                gio::Cancellable::NONE,
                |_| {},
            );
        }
        self.unregister();
    }

    fn unregister(&self) {
        let Some(agent) = self.agent.take() else {
            return;
        };
        AGENTS.with(|agents| agents.borrow_mut().remove(agent.path.as_str()));
        if let Some(bus) = self.bus.borrow().as_ref() {
            bus.call(
                Some(&agent.owner),
                "/org/bluez",
                MANAGER,
                "UnregisterAgent",
                Some(&(agent.path,).to_variant()),
                None,
                gio::DBusCallFlags::NONE,
                8_000,
                gio::Cancellable::NONE,
                |_| {},
            );
            let _ = bus.unregister_object(agent.id);
        }
    }

    fn clear_prompt(&self) {
        if let Some(prompt) = self.prompt.take() {
            if let Some(invocation) = prompt.invocation {
                invocation.return_dbus_error("org.bluez.Error.Canceled", "Pareamento cancelado");
            }
            prompt.dialog.close();
        }
    }

    fn agent_method(
        self: &Rc<Self>,
        sender: &str,
        method: &str,
        args: &glib::Variant,
        invocation: gio::DBusMethodInvocation,
    ) {
        if !self
            .agent
            .borrow()
            .as_ref()
            .is_some_and(|agent| agent.owner == sender)
        {
            rejected(invocation, "Solicitação de pareamento inválida");
            return;
        }
        if matches!(method, "Cancel" | "Release") {
            self.clear_prompt();
            invocation.return_value(None);
            return;
        }
        let selected = self.pairing.borrow().clone();
        let Some(device) = args
            .try_child_get::<ObjectPath>(0)
            .ok()
            .flatten()
            .filter(|device| Some(device) == selected.as_ref())
        else {
            rejected(invocation, "Dispositivo diferente do selecionado");
            return;
        };
        let Some(ui) = self.ui.upgrade() else {
            rejected(invocation, "Janela de pareamento fechada");
            return;
        };
        let kind = match method {
            "RequestPinCode" => PromptKind::Pin,
            "RequestPasskey" => PromptKind::Passkey,
            "DisplayPinCode" | "DisplayPasskey" => PromptKind::Display,
            _ => PromptKind::Confirm,
        };
        let code = || {
            args.try_child_get::<u32>(1)
                .ok()
                .flatten()
                .map(|code| format!("{code:06}"))
        };
        let message = match method {
            "RequestPinCode" => Some("Digite o PIN mostrado no dispositivo.".into()),
            "RequestPasskey" => Some("Digite a chave de até seis dígitos.".into()),
            "DisplayPinCode" => args
                .try_child_get::<String>(1)
                .ok()
                .flatten()
                .map(|pin| format!("Digite {pin} no dispositivo.")),
            "DisplayPasskey" => code().map(|code| format!("Digite {code} no dispositivo.")),
            "RequestConfirmation" => {
                code().map(|code| format!("Confirme o código {code} nos dois dispositivos."))
            }
            "RequestAuthorization" => Some("Permitir pareamento?".into()),
            "AuthorizeService" => Some("Autorizar a conexão deste dispositivo?".into()),
            _ => None,
        };
        let Some(message) = message else {
            rejected(invocation, "Método de pareamento inválido ou indisponível");
            return;
        };

        self.clear_prompt();
        let title = self
            .objects
            .borrow()
            .get(&device)
            .and_then(|data| data.get(DEVICE))
            .map(device_name)
            .unwrap_or_else(|| "Dispositivo Bluetooth".into());
        let dialog = gtk::MessageDialog::new(
            Some(&ui.window),
            gtk::DialogFlags::MODAL | gtk::DialogFlags::DESTROY_WITH_PARENT,
            gtk::MessageType::Question,
            gtk::ButtonsType::None,
            &title,
        );
        dialog.set_secondary_text(Some(&message));
        let mut input = None;
        let invocation = if kind == PromptKind::Display {
            dialog.add_button("Fechar", gtk::ResponseType::Close);
            invocation.return_value(None);
            None
        } else {
            dialog.add_button("Cancelar", gtk::ResponseType::Cancel);
            let accept = dialog.add_button("Confirmar", gtk::ResponseType::Ok);
            if matches!(kind, PromptKind::Pin | PromptKind::Passkey) {
                let entry = gtk::Entry::new();
                entry.set_activates_default(true);
                dialog.set_default_response(gtk::ResponseType::Ok);
                entry.set_max_length(if kind == PromptKind::Pin { 16 } else { 6 });
                if kind == PromptKind::Passkey {
                    entry.set_input_purpose(gtk::InputPurpose::Digits);
                }
                accept.set_sensitive(false);
                entry.connect_changed(move |entry| {
                    accept.set_sensitive(prompt_answer(kind, &entry.text()).is_some());
                });
                dialog.content_area().pack_end(&entry, false, false, 0);
                input = Some(entry);
            }
            Some(invocation)
        };
        let weak = Rc::downgrade(self);
        dialog.connect_response(move |dialog, response| {
            let Some(this) = weak.upgrade() else { return };
            let Some(prompt) = this.prompt.take() else {
                return;
            };
            if let Some(invocation) = prompt.invocation {
                let value = input
                    .as_ref()
                    .map(gtk::prelude::EntryExt::text)
                    .unwrap_or_default();
                if response == gtk::ResponseType::Ok {
                    if let Some(reply) = prompt_answer(kind, &value) {
                        invocation.return_value(reply.as_ref());
                    } else {
                        rejected(invocation, "Código de pareamento inválido");
                    }
                } else {
                    rejected(invocation, "Pareamento recusado");
                }
            }
            dialog.close();
        });
        self.prompt.replace(Some(Prompt {
            dialog: dialog.clone(),
            invocation,
        }));
        dialog.show_all();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PromptKind {
    Pin,
    Passkey,
    Confirm,
    Display,
}

fn rejected(invocation: gio::DBusMethodInvocation, message: &str) {
    invocation.return_dbus_error("org.bluez.Error.Rejected", message);
}

fn prompt_answer(kind: PromptKind, value: &str) -> Option<Option<glib::Variant>> {
    match kind {
        PromptKind::Pin if !value.is_empty() && value.len() <= 16 => {
            Some(Some((value,).to_variant()))
        }
        PromptKind::Passkey
            if !value.is_empty()
                && value.len() <= 6
                && value.bytes().all(|digit| digit.is_ascii_digit()) =>
        {
            value
                .parse::<u32>()
                .ok()
                .map(|code| Some((code,).to_variant()))
        }
        PromptKind::Confirm => Some(None),
        _ => None,
    }
}

fn flag(properties: &Properties, key: &str) -> bool {
    properties
        .get(key)
        .and_then(glib::Variant::get::<bool>)
        .unwrap_or(false)
}

fn text(properties: &Properties, key: &str) -> Option<String> {
    properties
        .get(key)
        .and_then(glib::Variant::get::<String>)
        .filter(|value| !value.is_empty())
}

fn device_name(properties: &Properties) -> String {
    ["Alias", "Name", "Address"]
        .into_iter()
        .find_map(|key| text(properties, key))
        .unwrap_or_else(|| "Dispositivo Bluetooth".into())
}

fn devices(objects: &Objects, adapter: Option<&ObjectPath>) -> Vec<Device> {
    let Some(adapter) = adapter else {
        return Vec::new();
    };
    objects
        .iter()
        .filter_map(|(path, interfaces)| {
            let properties = interfaces.get(DEVICE)?;
            if &properties.get("Adapter")?.get::<ObjectPath>()? != adapter {
                return None;
            }
            let icon = text(properties, "Icon").unwrap_or_else(|| "bluetooth".into());
            Some(Device {
                id: path.clone(),
                name: device_name(properties),
                address: text(properties, "Address").unwrap_or_default(),
                icon: if icon.ends_with("-symbolic") {
                    icon
                } else {
                    format!("{icon}-symbolic")
                },
                connected: flag(properties, "Connected"),
                paired: flag(properties, "Paired") || flag(properties, "Bonded"),
                trusted: flag(properties, "Trusted"),
                nearby: properties
                    .get("RSSI")
                    .and_then(glib::Variant::get::<i16>)
                    .is_some(),
                battery: interfaces
                    .get(BATTERY)
                    .and_then(|battery| battery.get("Percentage"))
                    .and_then(glib::Variant::get::<u8>),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_encodes_pin_passkey_and_confirmation() {
        assert_eq!(
            prompt_answer(PromptKind::Pin, "00700")
                .unwrap()
                .unwrap()
                .get::<(String,)>(),
            Some(("00700".into(),)),
        );
        assert_eq!(
            prompt_answer(PromptKind::Passkey, "000042")
                .unwrap()
                .unwrap()
                .get::<(u32,)>(),
            Some((42,)),
        );
        assert!(prompt_answer(PromptKind::Passkey, "").is_none());
        assert!(prompt_answer(PromptKind::Passkey, "1234567").is_none());
        assert!(prompt_answer(PromptKind::Passkey, "١").is_none());
        assert!(prompt_answer(PromptKind::Confirm, "").unwrap().is_none());
    }

    #[test]
    fn discovers_bonded_devices_and_battery_on_selected_adapter() {
        let adapter = ObjectPath::try_from("/org/bluez/hci0").unwrap();
        let other = ObjectPath::try_from("/org/bluez/hci1").unwrap();
        let path = ObjectPath::try_from("/org/bluez/hci0/dev_AB_CD").unwrap();
        let objects = HashMap::from([(
            path,
            HashMap::from([
                (
                    DEVICE.into(),
                    HashMap::from([
                        ("Adapter".into(), adapter.to_variant()),
                        ("Alias".into(), "Fone".to_variant()),
                        ("Bonded".into(), true.to_variant()),
                        ("Connected".into(), true.to_variant()),
                    ]),
                ),
                (
                    BATTERY.into(),
                    HashMap::from([("Percentage".into(), 72_u8.to_variant())]),
                ),
            ]),
        )]);
        assert!(devices(&objects, Some(&other)).is_empty());
        let selected = devices(&objects, Some(&adapter));
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].name, "Fone");
        assert!(selected[0].paired && selected[0].connected);
        assert_eq!(selected[0].battery, Some(72));
    }
}
