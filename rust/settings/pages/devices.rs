use super::*;
use serde_json::Value;
use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

fn hud_error(ui: &Ui, error: impl std::fmt::Display) {
    ui.status(&error.to_string(), true);
}

pub(super) fn network(ui: &Rc<Ui>, page: &gtk::Box) {
    let group = section(page, "Conectividade");
    match ui.command(&["nmcli", "-t", "radio", "wifi"]) {
        Ok(current) => row(
            &group,
            "network-wireless-symbolic",
            "Wi-Fi",
            "Rádio sem fio do NetworkManager",
            &toggle(ui, current == "enabled", |ui, enabled| {
                ui.command(&["nmcli", "radio", "wifi", if enabled { "on" } else { "off" }])
                    .map(|_| ())
            }),
        ),
        Err(error) => row(
            &group,
            "network-wireless-symbolic",
            "Wi-Fi",
            &error.to_string(),
            &reload_button(ui, "network"),
        ),
    }
    row(
        &group,
        "network-wired-symbolic",
        "Perfis de rede",
        "Wi-Fi, rede cabeada, VPN e DNS",
        &command(ui, "Gerenciar", &["nm-connection-editor"]),
    );
    row(
        &group,
        "bluetooth-symbolic",
        "Bluetooth",
        "Parear e gerenciar dispositivos",
        &ui.open_page_button("Abrir", "bluetooth"),
    );
}

fn volume(target: &str) -> (i32, bool) {
    let status = files::command(&["wpctl", "get-volume", target]).unwrap_or_default();
    let volume = status
        .split_whitespace()
        .nth(1)
        .and_then(|value| value.parse::<f64>().ok())
        .unwrap_or(0.0);
    ((volume * 100.0).round() as i32, status.contains("[MUTED]"))
}

fn pulse(kind: &str) -> Result<Vec<Value>> {
    Ok(serde_json::from_str(&files::command(&[
        "pactl", "-f", "json", "list", kind,
    ])?)?)
}

fn devices(kind: &str) -> Vec<Value> {
    pulse(&format!("{kind}s"))
        .unwrap_or_default()
        .into_iter()
        .filter(|entry| {
            entry["name"]
                .as_str()
                .is_some_and(|name| !name.ends_with(".monitor"))
        })
        .collect()
}

pub(super) fn audio(ui: &Rc<Ui>, page: &gtk::Box) {
    let tabs = gtk::Stack::new();
    tabs.set_vhomogeneous(false);
    let switcher = style(gtk::StackSwitcher::new(), "settings-tabs");
    switcher.set_halign(gtk::Align::Start);
    switcher.set_stack(Some(&tabs));
    page.pack_start(&switcher, false, false, 0);
    page.pack_start(&tabs, false, false, 0);
    let volumes = vertical(13);
    tabs.add_titled(&volumes, "devices", "Dispositivos");
    let apps = vertical(13);
    tabs.add_titled(&apps, "apps", "Aplicativos");
    for (kind, target, title, icon) in [
        (
            "sink",
            "@DEFAULT_AUDIO_SINK@",
            "Saída",
            "audio-speakers-symbolic",
        ),
        (
            "source",
            "@DEFAULT_AUDIO_SOURCE@",
            "Microfone",
            "audio-input-microphone-symbolic",
        ),
    ] {
        let settings = section(&volumes, title);
        let current = ui
            .command(&["pactl", &format!("get-default-{kind}")])
            .unwrap_or_default();
        let devices = devices(kind);
        let entries: Vec<_> = devices
            .iter()
            .filter_map(|entry| Some((entry["name"].as_str()?, entry["description"].as_str()?)))
            .collect();
        if entries.is_empty() {
            row(
                &settings,
                icon,
                "Dispositivo padrão",
                "Nenhum dispositivo disponível",
                &reload_button(ui, "audio"),
            );
        } else {
            row(
                &settings,
                icon,
                "Dispositivo padrão",
                "",
                &choice(ui, &entries, &current, move |ui, value| {
                    ui.command(&["pactl", &format!("set-default-{kind}"), value])
                        .map(|_| ())
                }),
            );
        }
        let (level, muted) = volume(target);
        let controls = horizontal(8);
        controls.pack_start(
            &slider(ui, level, 0, 100.max(level), "%", move |ui, value| {
                ui.command(&[
                    "wpctl",
                    "set-volume",
                    "-l",
                    "1.0",
                    target,
                    &format!("{value}%"),
                ])
                .map(|_| ())
            }),
            false,
            false,
            0,
        );
        controls.pack_start(
            &toggle(ui, muted, move |ui, state| {
                ui.command(&["wpctl", "set-mute", target, if state { "1" } else { "0" }])
                    .map(|_| ())
            }),
            false,
            false,
            0,
        );
        row(&settings, icon, "Volume e silêncio", "", &controls);
    }
    let available = devices("sink");
    let mut app_streams = BTreeMap::<(String, String), Vec<Value>>::new();
    match pulse("sink-inputs") {
        Ok(streams) => {
            for stream in streams {
                if let Some(id) = stream_app(&stream) {
                    app_streams.entry(id).or_default().push(stream);
                }
            }
        }
        Err(error) => hud_error(ui, error),
    }
    for ((id, name), streams) in app_streams {
        let group = section(&apps, &name);
        let discord = format!("{id} {name}")
            .to_ascii_lowercase()
            .contains("discord");
        let entries: Vec<_> = available
            .iter()
            .filter_map(|device| {
                let name = device["name"].as_str()?;
                if discord && name == "sunshine_game" {
                    return None;
                }
                Some((name, device["description"].as_str().unwrap_or(name)))
            })
            .collect();
        let current = available
            .iter()
            .find(|entry| {
                streams
                    .iter()
                    .all(|stream| stream["sink"] == entry["index"])
            })
            .and_then(|device| device["name"].as_str())
            .unwrap_or("");
        let app = (id, name);
        row(
            &group,
            "audio-headphones-symbolic",
            "Saída de áudio",
            "",
            &choice(ui, &entries, current, move |ui, value| {
                if !devices("sink")
                    .into_iter()
                    .any(|sink| sink["name"].as_str() == Some(value))
                {
                    return Err("Essa saída de áudio não está mais disponível".into());
                }
                let streams = pulse("sink-inputs")?;
                let mut moved = false;
                for stream in streams
                    .iter()
                    .filter(|stream| stream_app(stream).as_ref() == Some(&app))
                {
                    let id = stream["index"]
                        .as_u64()
                        .ok_or("Fluxo de áudio inválido")?
                        .to_string();
                    ui.command(&["pactl", "move-sink-input", &id, value])?;
                    moved = true;
                }
                if moved {
                    Ok(())
                } else {
                    Err("O aplicativo parou de reproduzir áudio".into())
                }
            }),
        );
        for stream in streams {
            let Some(index) = stream["index"].as_u64() else {
                continue;
            };
            let serial = stream["properties"]["object.serial"].clone();
            let volume = stream["volume"]
                .as_object()
                .into_iter()
                .flat_map(|values| values.values())
                .filter_map(|entry| {
                    entry["value_percent"]
                        .as_str()?
                        .trim_end_matches('%')
                        .parse::<i32>()
                        .ok()
                })
                .max()
                .unwrap_or(0);
            let serial_value = serial.clone();
            let controls = horizontal(8);
            controls.pack_start(
                &slider(ui, volume, 0, 100.max(volume), "%", move |ui, next| {
                    stream_command(ui, index, &serial_value, "volume", &format!("{next}%"))
                }),
                false,
                false,
                0,
            );
            controls.pack_start(
                &toggle(
                    ui,
                    stream["mute"].as_bool().unwrap_or(false),
                    move |ui, next| {
                        stream_command(ui, index, &serial, "mute", if next { "1" } else { "0" })
                    },
                ),
                false,
                false,
                0,
            );
            row(
                &group,
                "audio-volume-medium-symbolic",
                stream["properties"]["media.name"]
                    .as_str()
                    .unwrap_or("Volume"),
                "",
                &controls,
            );
        }
    }
    if apps.children().is_empty() {
        let group = section(&apps, "Aplicativos");
        row(
            &group,
            "audio-volume-medium-symbolic",
            "Nenhum aplicativo reproduzindo áudio",
            "",
            &reload_button(ui, "audio"),
        );
    }
}

fn stream_app(stream: &Value) -> Option<(String, String)> {
    let props = &stream["properties"];
    Some((
        props["application.id"].as_str().unwrap_or("").to_owned(),
        props["application.name"].as_str()?.to_owned(),
    ))
}

fn stream_command(ui: &Ui, id: u64, serial: &Value, operation: &str, arg: &str) -> Result<()> {
    if !pulse("sink-inputs")?.iter().any(|stream| {
        stream["index"].as_u64() == Some(id) && &stream["properties"]["object.serial"] == serial
    }) {
        return Err("O aplicativo encerrou esse fluxo de áudio".into());
    }
    ui.command(&[
        "pactl",
        &format!("set-sink-input-{operation}"),
        &id.to_string(),
        arg,
    ])
    .map(|_| ())
}

#[derive(Clone)]
struct Monitor {
    id: String,
    config_name: String,
    title: String,
    width: i32,
    height: i32,
    position: (i32, i32),
}

fn monitors() -> Result<Vec<Monitor>> {
    let data: Vec<Value> =
        serde_json::from_str(&files::command(&["umbriel", "outputs", "--json"])?)?;
    Ok(data
        .iter()
        .filter_map(|item| {
            if item["enabled"].as_bool() != Some(true) {
                return None;
            }
            let id = item["name"].as_str()?;
            let model = item["model"]
                .as_str()
                .filter(|model| !model.is_empty())
                .unwrap_or(id);
            let hz = item["modes"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|mode| mode["current"].as_bool() == Some(true))
                .and_then(|mode| mode["refresh_mhz"].as_f64())
                .filter(|hz| *hz > 0.0)
                .map(|hz| format!(" · {:.0} Hz", hz / 1000.0))
                .unwrap_or_default();
            Some(Monitor {
                id: id.to_owned(),
                config_name: item["config_name"].as_str().unwrap_or(id).to_owned(),
                title: format!("{model}{hz}"),
                width: item["logical_size"]["width"].as_i64()? as i32,
                height: item["logical_size"]["height"].as_i64()? as i32,
                position: (
                    item["position"]["x"].as_i64()? as i32,
                    item["position"]["y"].as_i64()? as i32,
                ),
            })
        })
        .collect())
}

fn overlaps(monitors: &[Monitor]) -> Result<()> {
    let mut access = vec![Vec::new(); monitors.len()];
    for (index, current) in monitors.iter().enumerate() {
        for (other_index, other) in monitors.iter().enumerate().skip(index + 1) {
            let h = (current.position.0 + current.width).min(other.position.0 + other.width)
                - current.position.0.max(other.position.0);
            let v = (current.position.1 + current.height).min(other.position.1 + other.height)
                - current.position.1.max(other.position.1);
            if h > 0 && v > 0 {
                return Err(
                    "Os monitores estão sobrepostos. Alinhe uma borda de cada tela.".into(),
                );
            }
            if (h == 0 && v > 0) || (h > 0 && v == 0) {
                access[index].push(other_index);
                access[other_index].push(index);
            }
        }
    }
    if !monitors.is_empty() {
        let mut seen = BTreeSet::from([0]);
        let mut pending = vec![0];
        while let Some(current) = pending.pop() {
            for next in &access[current] {
                if seen.insert(*next) {
                    pending.push(*next);
                }
            }
        }
        if seen.len() != monitors.len() {
            return Err("Encoste as bordas dos monitores para o ponteiro poder atravessar.".into());
        }
    }
    Ok(())
}

fn save_monitors(ui: &Ui, initial: &[Monitor], target: &[Monitor]) -> Result<()> {
    let active = monitors()?;
    if active.len() != initial.len()
        || active.iter().any(|current| {
            !initial
                .iter()
                .any(|monitor| monitor.id == current.id && monitor.position == current.position)
        })
    {
        return Err("A disposição dos monitores mudou. Recarregue a lista.".into());
    }
    overlaps(target)?;
    files::edit_umbriel(&ui.paths, |doc| {
        for (monitor, original) in target.iter().zip(initial) {
            if monitor.position == original.position {
                continue;
            }
            let mut array = toml_edit::Array::new();
            array.push(i64::from(monitor.position.0));
            array.push(i64::from(monitor.position.1));
            let section = files::table(doc, &["output"])?;
            let id = if section.contains_key(&monitor.config_name) {
                &monitor.config_name
            } else {
                &monitor.id
            };
            files::table(doc, &["output", id])?.insert("position", value(array));
        }
        Ok(())
    })
}

fn transform(monitors: &[Monitor], width: f64, height: f64) -> (f64, f64, f64) {
    let x_min = monitors
        .iter()
        .map(|monitor| monitor.position.0)
        .min()
        .unwrap_or(0);
    let y_min = monitors
        .iter()
        .map(|monitor| monitor.position.1)
        .min()
        .unwrap_or(0);
    let x_max = monitors
        .iter()
        .map(|monitor| monitor.position.0 + monitor.width)
        .max()
        .unwrap_or(1);
    let y_max = monitors
        .iter()
        .map(|monitor| monitor.position.1 + monitor.height)
        .max()
        .unwrap_or(1);
    let w = f64::from((x_max - x_min).max(1));
    let h = f64::from((y_max - y_min).max(1));
    let zoom = ((width - 30.0) / w).min((height - 24.0) / h).max(0.01);
    (
        (width - w * zoom) / 2.0 - f64::from(x_min) * zoom,
        (height - h * zoom) / 2.0 - f64::from(y_min) * zoom,
        zoom,
    )
}

pub(super) fn displays(ui: &Rc<Ui>, page: &gtk::Box) {
    let group = section(page, "Disposição dos monitores");
    let original = match monitors() {
        Ok(items) if !items.is_empty() => items,
        Ok(_) => {
            row(
                &group,
                "video-display-symbolic",
                "Nenhum monitor ativo",
                "",
                &reload_button(ui, "displays"),
            );
            return;
        }
        Err(error) => {
            row(
                &group,
                "video-display-symbolic",
                "Monitores indisponíveis",
                &error.to_string(),
                &reload_button(ui, "displays"),
            );
            return;
        }
    };
    let state = Rc::new(RefCell::new(original.clone()));
    let map = style(gtk::DrawingArea::new(), "monitor-map");
    map.set_size_request(-1, 175);
    group.pack_start(&map, false, false, 0);
    let selection = style(gtk::ComboBoxText::new(), "settings-combo");
    for monitor in &original {
        selection.append(Some(&monitor.id), &monitor.title);
    }
    selection.set_active(Some(0));
    row(&group, "video-display-symbolic", "Monitor", "", &selection);
    let x = gtk::SpinButton::with_range(-32768.0, 32768.0, 1.0);
    let y = gtk::SpinButton::with_range(-32768.0, 32768.0, 1.0);
    x.set_value(original[0].position.0.into());
    y.set_value(original[0].position.1.into());
    let controls = horizontal(8);
    controls.add(&label("X", "setting-value"));
    controls.add(&x);
    controls.add(&label("Y", "setting-value"));
    controls.add(&y);
    let apply = button("Aplicar", "primary", None);
    controls.add(&apply);
    controls.add(&reload_button(ui, "displays"));
    row(
        &group,
        "view-grid-symbolic",
        "Posição",
        "Arraste o monitor no mapa ou informe as coordenadas",
        &controls,
    );
    let status = label("", "status-error");
    group.pack_start(&status, false, false, 0);
    let syncing = Rc::new(Cell::new(false));
    let selected = Rc::new(Cell::new(0usize));
    let sync = {
        let state = state.clone();
        let selected = selected.clone();
        let syncing = syncing.clone();
        let x = x.downgrade();
        let y = y.downgrade();
        let status = status.downgrade();
        let map = map.downgrade();
        let apply = apply.downgrade();
        let original = original.clone();
        Rc::new(move || {
            let current = state.borrow();
            let index = selected.get();
            let error = overlaps(&current).err().map(|error| error.to_string());
            if let Some(status) = status.upgrade() {
                status.set_text(error.as_deref().unwrap_or(""));
            }
            if let Some(apply) = apply.upgrade() {
                apply.set_sensitive(
                    error.is_none()
                        && current
                            .iter()
                            .zip(&original)
                            .any(|(a, b)| a.position != b.position),
                );
            }
            syncing.set(true);
            if let (Some(x), Some(y)) = (x.upgrade(), y.upgrade()) {
                x.set_value(current[index].position.0.into());
                y.set_value(current[index].position.1.into());
            }
            syncing.set(false);
            if let Some(map) = map.upgrade() {
                map.queue_draw();
            }
        })
    };
    let copy = selected.clone();
    let sync_selection = sync.clone();
    selection.connect_changed(move |combo| {
        if let Some(index) = combo.active() {
            copy.set(index as usize);
            sync_selection();
        }
    });
    for (axis, spin) in [(&x, true), (&y, false)] {
        let state = state.clone();
        let selected = selected.clone();
        let syncing = syncing.clone();
        let sync = sync.clone();
        axis.connect_value_changed(move |axis| {
            if syncing.get() {
                return;
            }
            {
                let mut state = state.borrow_mut();
                let point = &mut state[selected.get()].position;
                if spin {
                    point.0 = axis.value_as_int();
                } else {
                    point.1 = axis.value_as_int();
                }
            }
            sync();
        });
    }
    let drag = Rc::new(Cell::new(None::<(f64, f64, i32, i32, f64)>));
    map.add_events(
        gdk::EventMask::BUTTON_PRESS_MASK
            | gdk::EventMask::BUTTON_RELEASE_MASK
            | gdk::EventMask::POINTER_MOTION_MASK,
    );
    let copy = state.clone();
    let current = selected.clone();
    map.connect_draw(move |map, cr| {
        let monitors = copy.borrow();
        let (ox, oy, zoom) = transform(
            &monitors,
            map.allocated_width().into(),
            map.allocated_height().into(),
        );
        for (index, monitor) in monitors.iter().enumerate() {
            let x = ox + f64::from(monitor.position.0) * zoom;
            let y = oy + f64::from(monitor.position.1) * zoom;
            let w = f64::from(monitor.width) * zoom;
            let h = f64::from(monitor.height) * zoom;
            let _ = cr.save();
            cr.rectangle(x + 1.0, y + 1.0, (w - 2.0).max(0.0), (h - 2.0).max(0.0));
            let color = map.style_context().lookup_color(if index == current.get() {
                "panel_accent"
            } else {
                "panel_fg"
            });
            if let Some(color) = color {
                cr.set_source_rgba(
                    color.red(),
                    color.green(),
                    color.blue(),
                    if index == current.get() { 0.45 } else { 0.17 },
                );
            }
            let _ = cr.fill_preserve();
            if let Some(color) = color {
                cr.set_source_rgba(color.red(), color.green(), color.blue(), 0.85);
            }
            let _ = cr.stroke();
            cr.rectangle(x, y, w, h);
            cr.clip();
            cr.set_source_rgb(0.96, 0.96, 0.96);
            cr.set_font_size(11.0);
            cr.move_to(x + 8.0, y + h * 0.5);
            let _ = cr.show_text(&monitor.id);
            let _ = cr.restore();
        }
        glib::Propagation::Proceed
    });
    let copy = state.clone();
    let cursor = drag.clone();
    let combo = selection.downgrade();
    map.connect_button_press_event(move |map, event| {
        let (x, y) = event.position();
        let monitors = copy.borrow();
        let (ox, oy, zoom) = transform(
            &monitors,
            map.allocated_width().into(),
            map.allocated_height().into(),
        );
        let layout = ((x - ox) / zoom, (y - oy) / zoom);
        let found = monitors
            .iter()
            .enumerate()
            .find(|(_, item)| {
                layout.0 >= f64::from(item.position.0)
                    && layout.0 < f64::from(item.position.0 + item.width)
                    && layout.1 >= f64::from(item.position.1)
                    && layout.1 < f64::from(item.position.1 + item.height)
            })
            .map(|(index, monitor)| (index, monitor.position));
        drop(monitors);
        if let Some((index, (left, top))) = found {
            cursor.set(Some((x, y, left, top, zoom)));
            if let Some(combo) = combo.upgrade() {
                combo.set_active(Some(index as u32));
            }
        }
        glib::Propagation::Proceed
    });
    let copy = state.clone();
    let current = selected.clone();
    let cursor = drag.clone();
    let sync_motion = sync.clone();
    map.connect_motion_notify_event(move |_, event| {
        if let Some((start_x, start_y, left, top, zoom)) = cursor.get() {
            let (x, y) = event.position();
            let mut next = (
                left + ((x - start_x) / zoom).round() as i32,
                top + ((y - start_y) / zoom).round() as i32,
            );
            let mut monitors = copy.borrow_mut();
            let index = current.get();
            let (width, height) = (monitors[index].width, monitors[index].height);
            let threshold = (8.0 / zoom).round() as i32;
            for (other_index, monitor) in monitors.iter().enumerate() {
                if other_index == index {
                    continue;
                }
                for target in [
                    monitor.position.0 - width,
                    monitor.position.0 + monitor.width,
                    monitor.position.0,
                ] {
                    if (next.0 - target).abs() <= threshold {
                        next.0 = target;
                        break;
                    }
                }
                for target in [
                    monitor.position.1 - height,
                    monitor.position.1 + monitor.height,
                    monitor.position.1,
                ] {
                    if (next.1 - target).abs() <= threshold {
                        next.1 = target;
                        break;
                    }
                }
            }
            monitors[index].position = next;
            drop(monitors);
            sync_motion();
        }
        glib::Propagation::Proceed
    });
    map.connect_button_release_event(move |_, _| {
        drag.set(None);
        glib::Propagation::Proceed
    });
    let weak = Rc::downgrade(ui);
    apply.connect_clicked(move |_| {
        if let Some(ui) = weak.upgrade() {
            let result = save_monitors(&ui, &original, &state.borrow());
            if ui.report(result) {
                let weak = Rc::downgrade(&ui);
                glib::timeout_add_local_once(Duration::from_millis(400), move || {
                    if let Some(ui) = weak.upgrade()
                        && ui.current.borrow().as_str() == "displays"
                    {
                        ui.open("displays");
                    }
                });
            }
        }
    });
    sync();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn monitor_layout_rejects_overlap_and_gap() {
        let base = Monitor {
            id: "A".into(),
            config_name: "A".into(),
            title: "A".into(),
            position: (0, 0),
            width: 100,
            height: 80,
        };
        let mut other = base.clone();
        other.position = (100, 0);
        assert!(overlaps(&[base.clone(), other.clone()]).is_ok());
        other.position = (99, 0);
        assert!(overlaps(&[base.clone(), other.clone()]).is_err());
        other.position = (101, 0);
        assert!(overlaps(&[base, other]).is_err());
    }
}
