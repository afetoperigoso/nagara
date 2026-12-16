"""Bluetooth settings backed by the system BlueZ service."""

from gi.repository import Gio, GLib, Gtk

from settings_widgets import box, button, icon, label, styled

BLUEZ = "org.bluez"
ADAPTER = f"{BLUEZ}.Adapter1"
DEVICE = f"{BLUEZ}.Device1"
PROPERTIES = "org.freedesktop.DBus.Properties"
OBJECTS = "org.freedesktop.DBus.ObjectManager"
AGENT_PATH = "/local/nagara/Settings/BluetoothAgent"
AGENT_MANAGER = f"{BLUEZ}.AgentManager1"
AGENT = Gio.DBusNodeInfo.new_for_xml("""
<node><interface name="org.bluez.Agent1">
  <method name="Release"/>
  <method name="Cancel"/>
  <method name="RequestPinCode">
    <arg type="o" direction="in"/><arg type="s" direction="out"/>
  </method>
  <method name="DisplayPinCode">
    <arg type="o" direction="in"/><arg type="s" direction="in"/>
  </method>
  <method name="RequestPasskey">
    <arg type="o" direction="in"/><arg type="u" direction="out"/>
  </method>
  <method name="DisplayPasskey">
    <arg type="o" direction="in"/><arg type="u" direction="in"/><arg type="q" direction="in"/>
  </method>
  <method name="RequestConfirmation">
    <arg type="o" direction="in"/><arg type="u" direction="in"/>
  </method>
  <method name="RequestAuthorization"><arg type="o" direction="in"/></method>
  <method name="AuthorizeService">
    <arg type="o" direction="in"/><arg type="s" direction="in"/>
  </method>
</interface></node>
""").interfaces[0]


class BluetoothPage(Gtk.Box):
    def __init__(self, window):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, spacing=13)
        self.window = window
        self.bus = None
        self.subscriptions = []
        self.objects = {}
        self.adapter = None
        self.selected_adapter = None
        self.active = False
        self.alive = True
        self.syncing = False
        self.loading = False
        self.refresh_id = 0
        self.scan_timer = 0
        self.scan_path = None
        self.starting_scan = False
        self.last_scan = False
        self.pairing = None
        self.agent_owner = None
        self.agent_id = 0
        self.prompt = None
        self.prompt_invocation = None
        self.pending = set()
        self.found = set()
        self.device_signature = None
        self.adapter_signature = None

        card = styled(box(spacing=0), "settings-card")
        self.add(card)
        header = styled(box(True, 12), "setting-row")
        header.add(styled(icon("bluetooth-symbolic", 20), "row-icon"))
        summary = box(spacing=4, valign=Gtk.Align.CENTER)
        summary.add(label("Bluetooth", "setting-title"))
        self.adapter_status = label("Lendo adaptador…", "setting-detail")
        summary.add(self.adapter_status)
        header.pack_start(summary, True, True, 0)
        self.power = Gtk.Switch(valign=Gtk.Align.CENTER, sensitive=False)
        self.power.get_accessible().set_name("Ativar Bluetooth")
        self.power.connect("state-set", self.change_adapter, "Powered")
        header.pack_end(self.power, False, False, 0)
        card.add(header)

        devices = box(True, 8)
        devices.pack_start(label("Meus dispositivos", "section-title"), True, True, 0)
        self.scan = button("Buscar dispositivos", self.toggle_scan, "primary", "system-search-symbolic")
        self.scan_text = self.scan.get_child().get_children()[-1]
        self.scan.set_sensitive(False)
        devices.add(self.scan)
        self.add(devices)
        self.saved = styled(box(), "settings-card")
        self.add(self.saved)

        nearby = box(spacing=8)
        nearby.add(label("Por perto", "section-title"))
        self.nearby = styled(box(), "settings-card")
        nearby.add(self.nearby)
        self.nearby_revealer = Gtk.Revealer(transition_type=Gtk.RevealerTransitionType.SLIDE_DOWN,
                                           transition_duration=180)
        self.nearby_revealer.add(nearby)
        self.add(self.nearby_revealer)

        advanced = styled(box(), "settings-card")
        self.adapter_options, adapter_body = self.disclosure("Adaptador e visibilidade", "bluetooth-symbolic")
        advanced.add(self.adapter_options)
        self.adapter_control = styled(Gtk.ComboBoxText(), "settings-combo")
        self.adapter_control.get_accessible().set_name("Adaptador Bluetooth")
        self.adapter_control.connect("changed", self.select_adapter)
        adapter_row = styled(box(True, 12), "setting-row")
        adapter_row.pack_start(label("Adaptador", "setting-title"), True, True, 0)
        adapter_row.add(self.adapter_control)
        adapter_body.add(adapter_row)
        adapter_body.add(Gtk.Separator())
        visible = styled(box(True, 12), "setting-row")
        info = box(spacing=3)
        info.add(label("Visível para outros dispositivos", "setting-title"))
        self.visible_detail = label("", "setting-detail")
        info.add(self.visible_detail)
        visible.pack_start(info, True, True, 0)
        self.discoverable = Gtk.Switch(valign=Gtk.Align.CENTER, sensitive=False)
        self.discoverable.get_accessible().set_name("Deixar Bluetooth visível")
        self.discoverable.connect("state-set", self.change_adapter, "Discoverable")
        visible.add(self.discoverable)
        adapter_body.add(visible)
        manage = button("Mais opções do adaptador", lambda: window.launch("blueman-adapters"),
                        symbol="emblem-system-symbolic")
        manage.set_halign(Gtk.Align.START)
        manage.set_margin_start(13)
        manage.set_margin_bottom(12)
        adapter_body.add(manage)
        advanced.add(Gtk.Separator())
        self.headphones, self.audio = self.disclosure("Áudio dos fones", "audio-headphones-symbolic")
        advanced.add(self.headphones)
        self.add(advanced)
        self.show_all()

    @staticmethod
    def disclosure(title, symbol):
        expander = styled(Gtk.Expander(), "settings-disclosure")
        expander.get_accessible().set_name(title)
        expander.set_label_fill(True)
        caption = box(True, 8)
        caption.add(icon(symbol, 16))
        caption.add(label(title, "setting-title"))
        expander.set_label_widget(caption)
        content = box()
        expander.add(content)
        return expander, content

    def enter(self):
        self.active = True
        if self.bus:
            self.queue_refresh()
        elif not self.loading:
            self.loading = True
            Gio.bus_get(Gio.BusType.SYSTEM, None, self.bus_ready)

    def leave(self):
        self.active = False
        if self.scan_path:
            self.stop_scan()

    def close(self):
        self.leave()
        self.alive = False
        if self.refresh_id:
            GLib.source_remove(self.refresh_id)
            self.refresh_id = 0
        if self.bus:
            if self.pairing:
                self.call(self.pairing, DEVICE, "CancelPairing")
            self.clear_prompt()
            self.unregister_agent()
            for subscription in self.subscriptions:
                self.bus.signal_unsubscribe(subscription)
            self.subscriptions.clear()

    def bus_ready(self, _source, result):
        self.loading = False
        if not self.alive:
            return
        try:
            self.attach_bus(Gio.bus_get_finish(result))
        except GLib.Error as error:
            self.adapter_status.set_text("Serviço Bluetooth indisponível")
            self.window.show_status(error.message, error=True)

    def attach_bus(self, connection):
        self.bus = connection
        for sender, interface, member, arg0 in (
            (BLUEZ, OBJECTS, None, None),
            (BLUEZ, PROPERTIES, "PropertiesChanged", None),
            ("org.freedesktop.DBus", "org.freedesktop.DBus", "NameOwnerChanged", BLUEZ),
        ):
            self.subscriptions.append(self.bus.signal_subscribe(
                sender, interface, member, None, arg0, Gio.DBusSignalFlags.NONE, self.changed))
        self.queue_refresh()

    def changed(self, _conn, _sender, _path, _interface, _signal, _data):
        self.queue_refresh()

    def queue_refresh(self):
        if self.active and self.alive and not self.refresh_id:
            self.refresh_id = GLib.timeout_add(180, self.refresh)

    def refresh(self):
        self.refresh_id = 0
        if self.active:
            self.call("/", OBJECTS, "GetManagedObjects", finished=self.got_objects, quiet=True)
        return GLib.SOURCE_REMOVE

    def call(self, path, interface, method, args=None, finished=None, timeout=8000, quiet=False):
        def reply(connection, result):
            try:
                value, error = connection.call_finish(result), None
            except GLib.Error as err:
                value, error = None, err
            if self.alive:
                if error and self.active and not quiet:
                    Gio.DBusError.strip_remote_error(error)
                    self.window.show_status(error.message, error=True)
                if finished:
                    finished(value, error)
        self.bus.call(BLUEZ, path, interface, method, args, None, Gio.DBusCallFlags.NONE,
                      timeout, None, reply)

    def got_objects(self, value, error):
        self.objects = value.unpack()[0] if not error else {}
        self.render()
        if error:
            self.adapter_status.set_text("Serviço BlueZ indisponível")

    def select_adapter(self, control):
        if not self.syncing:
            self.selected_adapter = control.get_active_id()
            self.found.clear()
            self.last_scan = False
            self.stop_scan()
            self.render()

    def change_adapter(self, _switch, state, key):
        path = self.adapter
        if self.syncing:
            return False
        if path and path not in self.pending:
            self.pending.add(path)
            self.call(path, PROPERTIES, "Set", GLib.Variant("(ssv)", (ADAPTER, key, GLib.Variant("b", state))),
                      finished=lambda _value, _error: self.finish_action(path))
            self.render()
        return True

    def finish_action(self, path):
        self.pending.discard(path)
        self.queue_refresh()

    def render(self):
        adapters = {path: item[ADAPTER] for path, item in self.objects.items() if ADAPTER in item}
        self.adapter = self.selected_adapter if self.selected_adapter in adapters else next(iter(adapters), None)
        props = adapters.get(self.adapter, {})
        powered = props.get("Powered", False)
        available = bool(self.adapter)
        count = sum(bool(item[DEVICE].get("Connected")) and item[DEVICE].get("Adapter") == self.adapter
                    for item in self.objects.values() if DEVICE in item)
        connected = "Ativo" if not count else f"{count} conectado" if count == 1 else f"{count} conectados"
        if not available:
            self.adapter_status.set_text("Nenhum adaptador encontrado")
        else:
            self.adapter_status.set_text(connected if powered else "Desligado")
        self.syncing = True
        adapter_names = [(path, f'{spec.get("Alias", "Bluetooth")} · {path.rsplit("/", 1)[-1]}')
                         for path, spec in adapters.items()]
        if adapter_names != self.adapter_signature:
            self.adapter_signature = adapter_names
            self.adapter_control.remove_all()
            for path, name in adapter_names:
                self.adapter_control.append(path, name)
        self.adapter_control.set_active_id(self.adapter)
        self.adapter_control.set_sensitive(len(adapters) > 1)
        self.power.set_active(powered)
        self.power.set_sensitive(available and self.adapter not in self.pending)
        self.discoverable.set_active(props.get("Discoverable", False))
        self.discoverable.set_sensitive(powered and self.adapter not in self.pending)
        self.syncing = False
        timeout = props.get("DiscoverableTimeout")
        self.visible_detail.set_text(f"Visibilidade por {timeout} s de cada vez" if timeout else "Visibilidade do computador")
        self.scan_text.set_text("Parar busca" if self.scan_path else "Buscar dispositivos")
        self.scan.set_sensitive(powered and not self.starting_scan)
        self.render_devices(powered)

    def render_devices(self, powered):
        devices = [(path, item[DEVICE]) for path, item in self.objects.items()
                   if DEVICE in item and self.adapter and item[DEVICE].get("Adapter") == self.adapter]
        if self.scan_path == self.adapter and self.scan_path:
            self.found.update(path for path, device in devices if device.get("RSSI") is not None)
        devices.sort(key=lambda pair: (not pair[1].get("Connected"), self.device_name(pair[0]).casefold()))
        attributes = ("Paired", "Bonded", "Connected", "Trusted", "Icon")
        scanning = self.starting_scan or bool(self.scan_path)
        self.nearby_revealer.set_reveal_child(powered and (scanning or self.last_scan))
        signature = (scanning, powered, self.pairing, tuple(sorted(self.pending)),
                     [(path, self.device_name(path), [device.get(key) for key in attributes], path in self.found,
                       self.objects[path].get(f"{BLUEZ}.Battery1", {}).get("Percentage"))
                      for path, device in devices])
        if signature == self.device_signature:
            return
        self.device_signature = signature
        for group in (self.saved, self.nearby):
            for item in group.get_children():
                item.destroy()
        for path, device in devices:
            saved = device.get("Paired") or device.get("Bonded") or device.get("Connected")
            if saved:
                self.device_card(self.saved, path, device, powered)
            elif path in self.found:
                self.device_card(self.nearby, path, device, powered)
        for group, empty in ((self.saved, "Nenhum dispositivo pareado"),
                             (self.nearby, "Buscando dispositivos…" if scanning else "Nenhum dispositivo encontrado")):
            if not group.get_children():
                group.add(styled(label(empty, "setting-detail"), "setting-row"))
            group.show_all()

    def device_name(self, path):
        device = self.objects.get(path, {}).get(DEVICE, {})
        return device.get("Alias") or device.get("Name") or device.get("Address") or "Dispositivo Bluetooth"

    def device_card(self, group, path, device, powered):
        connected = device.get("Connected", False)
        paired = device.get("Paired") or device.get("Bonded")
        pending = path in self.pending or self.pairing == path
        if group.get_children():
            group.add(Gtk.Separator())
        row = styled(box(True, 12), "setting-row")
        row.add(styled(icon(device.get("Icon", "bluetooth") + "-symbolic"), "row-icon"))
        text = box(spacing=4, valign=Gtk.Align.CENTER)
        name = self.device_name(path)
        text.add(label(name, "setting-title"))
        detail = "Conectado" if connected else "Pareado" if paired else "Disponível"
        if pending:
            detail = "Pareando…" if self.pairing == path else "Aplicando…"
        battery = self.objects[path].get(f"{BLUEZ}.Battery1", {}).get("Percentage")
        if battery is not None:
            detail += f"  ·  Bateria {battery}%"
        if device.get("Trusted"):
            detail += "  ·  Confiável"
        text.add(label(detail, "setting-detail"))
        row.pack_start(text, True, True, 0)
        if paired or connected:
            action = "Disconnect" if connected else "Connect"
            control = button("Desconectar" if connected else "Conectar",
                             lambda: self.device_action(path, action), "action")
            options = button("", lambda: self.device_options(path), "action", "view-more-symbolic")
            options.set_tooltip_text(f"Opções de {name}")
            options.get_accessible().set_name(f"Opções de {name}")
            options.set_sensitive(not pending)
            row.pack_end(options, False, False, 0)
        elif self.pairing == path:
            control = button("Cancelar", lambda: self.call(path, DEVICE, "CancelPairing"))
        else:
            control = button("Parear", lambda: self.pair(path), "action")
        control.set_sensitive(powered and (self.pairing == path or not pending))
        row.pack_end(control, False, False, 0)
        group.add(row)

    def toggle_scan(self):
        if self.scan_path:
            self.stop_scan()
        elif self.adapter:
            path = self.adapter
            self.starting_scan = True
            self.render()

            def started(_value, error):
                self.starting_scan = False
                if not error:
                    self.found.clear()
                    self.last_scan = True
                    self.scan_path = path
                    if self.active and self.adapter == path:
                        self.scan_timer = GLib.timeout_add_seconds(25, self.end_scan)
                    else:
                        self.stop_scan()
                self.render()
                self.queue_refresh()

            self.call(path, ADAPTER, "StartDiscovery", finished=started)

    def end_scan(self):
        self.scan_timer = 0
        self.stop_scan()
        return GLib.SOURCE_REMOVE

    def stop_scan(self):
        if self.scan_timer:
            GLib.source_remove(self.scan_timer)
            self.scan_timer = 0
        if self.scan_path:
            path, self.scan_path = self.scan_path, None
            self.call(path, ADAPTER, "StopDiscovery", quiet=True)
            if self.alive:
                self.render()

    def device_action(self, path, action):
        self.pending.add(path)
        self.render()
        self.call(path, DEVICE, action, finished=lambda _value, _error: self.finish_action(path), timeout=22000)

    def device_options(self, path):
        device = self.objects.get(path, {}).get(DEVICE, {})
        if not device:
            return
        conversation = Gtk.Dialog(title=self.device_name(path), transient_for=self.window, modal=True)
        conversation.add_button("Fechar", Gtk.ResponseType.CLOSE)
        conversation.add_button("Esquecer dispositivo", 1)
        trusted = device.get("Trusted", False)
        conversation.add_button("Remover confiança" if trusted else "Marcar como confiável", 2)
        content = conversation.get_content_area()
        content.set_border_width(16)
        content.add(label(device.get("Address", ""), "setting-detail"))
        conversation.show_all()
        response = conversation.run()
        conversation.destroy()
        if response == 1:
            confirm = Gtk.MessageDialog(transient_for=self.window, modal=True, buttons=Gtk.ButtonsType.CANCEL,
                                        text=f'Esquecer {self.device_name(path)}?',
                                        secondary_text="Será preciso parear de novo para conectar.")
            confirm.add_button("Esquecer", Gtk.ResponseType.OK)
            accepted = confirm.run() == Gtk.ResponseType.OK
            confirm.destroy()
            if accepted:
                self.call(device["Adapter"], ADAPTER, "RemoveDevice", GLib.Variant("(o)", (path,)),
                          finished=lambda _value, _error: self.queue_refresh())
        elif response == 2:
            args = GLib.Variant("(ssv)", (DEVICE, "Trusted", GLib.Variant("b", not trusted)))
            self.call(path, PROPERTIES, "Set", args, finished=lambda _value, _error: self.queue_refresh())

    def pair(self, path):
        if self.pairing:
            return
        self.pairing = path
        self.render()
        self.bus.call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus",
                      "GetNameOwner", GLib.Variant("(s)", (BLUEZ,)), None, Gio.DBusCallFlags.NONE,
                      2000, None, self.register_agent)

    def register_agent(self, bus, result):
        if not self.alive or not self.pairing:
            return
        try:
            self.agent_owner = bus.call_finish(result).unpack()[0]
            self.agent_id = self.bus.register_object(AGENT_PATH, AGENT, self.agent_method, None, None)
        except GLib.Error as error:
            self.window.show_status(error.message, error=True)
            self.pair_finished(None, error)
            return
        self.call("/org/bluez", AGENT_MANAGER, "RegisterAgent", GLib.Variant("(os)", (AGENT_PATH, "KeyboardDisplay")),
                  finished=self.agent_ready)

    def agent_ready(self, _value, error):
        if error:
            self.pair_finished(None, error)
            return
        self.call(self.pairing, DEVICE, "Pair", finished=self.pair_finished, timeout=90000)

    def pair_finished(self, _value, error):
        self.clear_prompt()
        self.unregister_agent()
        self.pairing = None
        if not error and self.active:
            self.window.show_status("Dispositivo pareado")
        self.render()
        self.queue_refresh()

    def unregister_agent(self):
        if not self.agent_id:
            return
        self.call("/org/bluez", AGENT_MANAGER, "UnregisterAgent", GLib.Variant("(o)", (AGENT_PATH,)), quiet=True)
        self.bus.unregister_object(self.agent_id)
        self.agent_id = 0
        self.agent_owner = None

    def clear_prompt(self):
        dialog, response = self.prompt, self.prompt_invocation
        self.prompt = self.prompt_invocation = None
        if dialog:
            dialog.destroy()
        if response:
            response.return_dbus_error(f"{BLUEZ}.Error.Canceled", "Pareamento cancelado")

    def agent_method(self, _connection, sender, _path, _interface, method, params, invocation):
        # The registered agent only accepts requests from the BlueZ service.
        if sender != self.agent_owner:
            invocation.return_dbus_error(f"{BLUEZ}.Error.Rejected", "Solicitação de pareamento inválida")
            return
        values = params.unpack()
        if method in ("Cancel", "Release"):
            self.clear_prompt()
            invocation.return_value(None)
            return
        if not values or values[0] != self.pairing:
            invocation.return_dbus_error(f"{BLUEZ}.Error.Rejected", "Dispositivo diferente do selecionado")
            return
        self.clear_prompt()
        request = method in ("RequestPinCode", "RequestPasskey")
        display = method in ("DisplayPinCode", "DisplayPasskey")
        message = {
            "RequestPinCode": "Digite o PIN mostrado no dispositivo",
            "RequestPasskey": "Digite a chave de até seis dígitos",
            "DisplayPinCode": f"Digite {values[1]} no dispositivo" if display else "",
            "DisplayPasskey": f"Digite {values[1]:06d} no dispositivo" if method == "DisplayPasskey" else "",
            "RequestConfirmation": f"Confirme o código {values[1]:06d} nos dois dispositivos"
                                   if method == "RequestConfirmation" else "",
            "RequestAuthorization": "Permitir pareamento?",
            "AuthorizeService": "Autorizar a conexão deste dispositivo?",
        }.get(method)
        if message is None:
            invocation.return_dbus_error(f"{BLUEZ}.Error.Rejected", "Método de pareamento indisponível")
            return
        self.prompt = Gtk.MessageDialog(transient_for=self.window, modal=True,
                                        text=self.device_name(values[0]), secondary_text=message)
        if display:
            invocation.return_value(None)
            self.prompt.add_button("Fechar", Gtk.ResponseType.CLOSE)
            self.prompt.connect("response", lambda _dlg, _response: self.clear_prompt())
        else:
            self.prompt_invocation = invocation
            self.prompt.add_button("Cancelar", Gtk.ResponseType.CANCEL)
            confirm = self.prompt.add_button("Confirmar", Gtk.ResponseType.OK)
            entry = Gtk.Entry()
            if request:
                entry.set_max_length(6 if method == "RequestPasskey" else 16)
                self.prompt.get_message_area().pack_end(entry, False, False, 0)
                confirm.set_sensitive(False)
                entry.connect("changed", lambda widget: confirm.set_sensitive(
                    bool(widget.get_text()) and (method != "RequestPasskey"
                                                or (widget.get_text().isascii() and widget.get_text().isdigit()))))
            self.prompt.connect("response", self.respond_agent, method, entry)
        self.prompt.show_all()

    def respond_agent(self, _dialog, response, method, entry):
        invocation, self.prompt_invocation = self.prompt_invocation, None
        if response != Gtk.ResponseType.OK:
            invocation.return_dbus_error(f"{BLUEZ}.Error.Rejected", "Pareamento recusado")
        elif method == "RequestPinCode":
            invocation.return_value(GLib.Variant("(s)", (entry.get_text(),)))
        elif method == "RequestPasskey":
            invocation.return_value(GLib.Variant("(u)", (int(entry.get_text()),)))
        else:
            invocation.return_value(None)
        self.clear_prompt()
