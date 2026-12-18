mod devices;

use super::*;
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use toml_edit::value;

pub(super) fn populate(ui: &Rc<Ui>, key: &str, page: &gtk::Box) {
    match key {
        "appearance" => appearance(ui, page),
        "bar" => bar(ui, page),
        "launcher" => super::launcher::page(ui, page),
        "windows" => windows(ui, page),
        "displays" => devices::displays(ui, page),
        "shortcuts" => super::shortcuts::page(ui, page),
        "notifications" => notifications(ui, page),
        "audio" => devices::audio(ui, page),
        "media" => media(ui, page),
        "capture" => capture(ui, page),
        "network" => devices::network(ui, page),
        "bluetooth" => super::bluetooth::populate(ui, page),
        "system" => system(ui, page),
        _ => appearance(ui, page),
    }
}

fn number(config: &toml::Value, path: &[&str], default: i32) -> i32 {
    files::get(config, path)
        .and_then(toml::Value::as_integer)
        .and_then(|v| i32::try_from(v).ok())
        .unwrap_or(default)
}
fn enabled(config: &toml::Value, path: &[&str], default: bool) -> bool {
    files::get(config, path)
        .and_then(toml::Value::as_bool)
        .unwrap_or(default)
}
fn text<'a>(config: &'a toml::Value, path: &[&str], default: &'a str) -> &'a str {
    files::get(config, path)
        .and_then(toml::Value::as_str)
        .unwrap_or(default)
}

fn command_button(ui: &Rc<Ui>, title: &str, command: Vec<String>) -> gtk::Button {
    let button = button(title, "action", None);
    let weak = Rc::downgrade(ui);
    button.connect_clicked(move |_| {
        if let Some(ui) = weak.upgrade() {
            let arguments = command.iter().map(String::as_str).collect::<Vec<_>>();
            ui.launch(&arguments);
        }
    });
    button
}

fn command(ui: &Rc<Ui>, title: &str, command: &[&str]) -> gtk::Button {
    command_button(
        ui,
        title,
        command.iter().map(|item| item.to_string()).collect(),
    )
}

fn reload_button(ui: &Rc<Ui>, key: &'static str) -> gtk::Button {
    let button = button("Atualizar", "action", Some("view-refresh-symbolic"));
    let weak = Rc::downgrade(ui);
    button.connect_clicked(move |_| {
        if let Some(ui) = weak.upgrade() {
            ui.open(key);
        }
    });
    button
}

fn theme_command(ui: &Ui, args: &[&str]) -> Result<String> {
    let executable = ui.nagara();
    let path = executable.to_str().ok_or("Caminho do Nagara inválido")?;
    let mut command = vec![path, "theme"];
    command.extend_from_slice(args);
    files::command_timeout(&command, "20s")
}

fn theme_state(ui: &Ui) -> (String, Option<PathBuf>) {
    let state = files::json(&ui.paths.state.join("endeavouros/settings.json"));
    let current = state["theme"].as_str().unwrap_or("nagara").to_owned();
    let wallpaper = state["wallpaper"]
        .as_str()
        .map(|wallpaper| {
            PathBuf::from(wallpaper.replace("__HOME__", &ui.paths.home.to_string_lossy()))
        })
        .filter(|wallpaper| wallpaper.is_file());
    (current, wallpaper)
}

fn wallpaper_preview(wallpaper: Option<&Path>, height: i32) -> gtk::DrawingArea {
    let field = gtk::DrawingArea::new();
    field.set_size_request(-1, height);
    let preview = wallpaper
        .and_then(|path| gtk::gdk_pixbuf::Pixbuf::from_file_at_scale(path, 1050, 500, true).ok());
    field.connect_draw(move |widget, cr| {
        if let Some(preview) = &preview {
            let width = f64::from(widget.allocated_width());
            let height = f64::from(widget.allocated_height());
            let scale =
                (width / f64::from(preview.width())).max(height / f64::from(preview.height()));
            let _ = cr.save();
            cr.translate(
                (width - f64::from(preview.width()) * scale) / 2.0,
                (height - f64::from(preview.height()) * scale) * 0.43,
            );
            cr.scale(scale, scale);
            cr.set_source_pixbuf(preview, 0.0, 0.0);
            let _ = cr.paint();
            let _ = cr.restore();
        }
        glib::Propagation::Proceed
    });
    field
}

fn appearance(ui: &Rc<Ui>, page: &gtk::Box) {
    let (active, wallpaper) = theme_state(ui);
    let hero = style(gtk::Overlay::new(), "wallpaper-hero");
    hero.add(&wallpaper_preview(wallpaper.as_deref(), 177));
    let overlay = horizontal(12);
    overlay.set_valign(gtk::Align::End);
    overlay.set_margin_start(12);
    overlay.set_margin_end(12);
    overlay.set_margin_bottom(12);
    let picker = button(
        "Trocar wallpaper",
        "primary",
        Some("preferences-desktop-wallpaper-symbolic"),
    );
    let weak = Rc::downgrade(ui);
    picker.connect_clicked(move |_| {
        if let Some(ui) = weak.upgrade()
            && let Err(error) = Command::new(ui.nagara())
                .args(["theme", "wallpaper"])
                .spawn()
        {
            ui.status(&error.to_string(), true);
        }
    });
    overlay.pack_start(&picker, false, false, 0);
    if let Some(name) = wallpaper.as_ref().and_then(|path| path.file_name()) {
        let name = label(&name.to_string_lossy(), "wallpaper-name");
        name.set_max_width_chars(26);
        overlay.pack_end(&name, false, false, 0);
    }
    hero.add_overlay(&overlay);
    page.pack_start(&hero, false, false, 0);
    page.pack_start(&label("Paletas", "appearance-heading"), false, false, 0);
    let collection = style(vertical(9), "appearance-palettes");
    let palettes = theme_command(ui, &["palettes"])
        .ok()
        .and_then(|data| serde_json::from_str::<Value>(&data).ok());
    for (title, values) in [
        (
            "Do wallpaper",
            &[
                ("nagara", "Do wallpaper"),
                ("mist", "Névoa"),
                ("ink", "Tinta"),
                ("bicolor", "Duas cores"),
                ("analog", "Matizes"),
                ("contrast", "Contraste"),
                ("monochrome", "Monocromática"),
            ][..],
        ),
        (
            "Fixas",
            &[
                ("matte-black", "Preto fosco"),
                ("tokyo-night", "Tokyo Night"),
            ][..],
        ),
    ] {
        collection.pack_start(&label(title, "appearance-subheading"), false, false, 0);
        let tiles = gtk::Grid::builder()
            .column_homogeneous(true)
            .column_spacing(8)
            .row_spacing(8)
            .build();
        for (index, &(key, name)) in values.iter().enumerate() {
            let tile = button("", "theme-tile", None);
            let contents = horizontal(7);
            contents.pack_start(&label(name, "setting-title"), true, true, 0);
            if let Some(colors) = palettes.as_ref().and_then(|data| data[key][2].as_array()) {
                for color in colors
                    .iter()
                    .filter_map(Value::as_str)
                    .filter_map(|color| gdk::RGBA::parse(color).ok())
                    .take(4)
                {
                    let dot = gtk::DrawingArea::new();
                    dot.set_size_request(10, 12);
                    dot.connect_draw(move |dot, cr| {
                        cr.set_source_rgba(color.red(), color.green(), color.blue(), color.alpha());
                        cr.arc(
                            5.0,
                            f64::from(dot.allocated_height()) / 2.0,
                            4.25,
                            0.0,
                            std::f64::consts::TAU,
                        );
                        let _ = cr.fill();
                        glib::Propagation::Proceed
                    });
                    contents.pack_end(&dot, false, false, 0);
                }
            }
            tile.add(&contents);
            if key == active {
                tile.style_context().add_class("theme-active");
            }
            let weak = Rc::downgrade(ui);
            tile.connect_clicked(move |_| {
                if let Some(ui) = weak.upgrade() {
                    let result = theme_command(&ui, &["refresh", "--preset", key]).map(|_| ());
                    if ui.report(result) {
                        ui.refresh_theme();
                        ui.open("appearance");
                    }
                }
            });
            let columns = values.len().min(3);
            tiles.attach(
                &tile,
                (index % columns) as i32,
                (index / columns) as i32,
                1,
                1,
            );
        }
        collection.pack_start(&tiles, false, false, 0);
    }
    page.pack_start(&collection, false, false, 0);
    page.pack_start(
        &label("Personalização", "appearance-heading"),
        false,
        false,
        0,
    );
    let config = files::window_config(&ui.paths);
    let pointer = section(page, "Ponteiro");
    row(
        &pointer,
        "input-mouse-symbolic",
        "Tamanho do ponteiro",
        "Tamanho do cursor dentro da sessão",
        &slider(
            ui,
            number(&config, &["input", "cursor", "size"], 24),
            16,
            72,
            " px",
            |ui, next| {
                files::set_umbriel(
                    &ui.paths,
                    &["input", "cursor"],
                    "size",
                    value(i64::from(next)),
                )
            },
        ),
    );
    if let Some(schema) = gio::SettingsSchemaSource::default()
        .and_then(|source| source.lookup("org.gnome.desktop.interface", true))
    {
        let group = section(page, "Tipografia");
        let settings = gio::Settings::new_full(&schema, gio::SettingsBackend::NONE, None);
        let control = gtk::FontButton::with_font(&settings.string("font-name"));
        control.set_use_font(true);
        control.set_sensitive(settings.is_writable("font-name"));
        let weak = Rc::downgrade(ui);
        control.connect_font_set(move |control| {
            if let (Some(ui), Some(font)) = (weak.upgrade(), control.font()) {
                ui.report(settings.set_string("font-name", &font).map_err(Into::into));
            }
        });
        row(
            &group,
            "preferences-desktop-font-symbolic",
            "Fonte dos aplicativos GTK",
            "Selecionar família e tamanho",
            &control,
        );
    }
}

const CLOCKS: &[(&str, &str, &str, i64)] = &[
    ("time", "Só a hora", "%H:%M", 60),
    ("seconds", "Hora com segundos", "%H:%M:%S", 1),
    ("date", "Data e hora", "%d/%m · %H:%M", 60),
    (
        "weekday",
        "Dia da semana, data e hora",
        "%a, %d %b · %H:%M",
        60,
    ),
];

fn bar(ui: &Rc<Ui>, page: &gtk::Box) {
    let config = files::json(&files::bar_path(&ui.paths));
    let group = section(page, "Fundo e tamanho");
    for (key, title, min, max, unit) in [
        ("opacity", "Opacidade do fundo", 0, 100, "%"),
        ("icons", "Tamanho dos ícones", 14, 29, " px"),
        (
            "workspace_radius",
            "Cantos do destaque dos workspaces",
            0,
            9,
            " px",
        ),
    ] {
        row(
            &group,
            "view-more-symbolic",
            title,
            "",
            &slider(
                ui,
                files::bar_style(&ui.paths, key, None).unwrap_or(min),
                min,
                max,
                unit,
                move |ui, next| files::bar_style(&ui.paths, key, Some(next)).map(|_| ()),
            ),
        );
    }
    row(
        &group,
        "view-fullscreen-symbolic",
        "Altura da barra",
        "",
        &slider(
            ui,
            config["height"].as_i64().unwrap_or(32) as i32,
            28,
            48,
            " px",
            |ui, next| {
                files::edit_bar(&ui.paths, |data| {
                    data["height"] = next.into();
                    Ok(())
                })
            },
        ),
    );
    let modules = section(page, "O que aparece na barra");
    for (group, key, title, symbol) in [
        (
            "modules-left",
            "clock",
            "Relógio",
            "preferences-system-time-symbolic",
        ),
        (
            "modules-right",
            "group/aplicativos",
            "Bandeja de aplicativos",
            "view-app-grid-symbolic",
        ),
        (
            "modules-right",
            "pulseaudio",
            "Volume",
            "audio-volume-high-symbolic",
        ),
        (
            "modules-right",
            "custom/notificacoes",
            "Notificações",
            "preferences-system-notifications-symbolic",
        ),
    ] {
        let active = config[group]
            .as_array()
            .is_some_and(|items| items.iter().any(|item| item.as_str() == Some(key)));
        row(
            &modules,
            symbol,
            title,
            "",
            &toggle(ui, active, move |ui, next| {
                files::edit_bar(&ui.paths, |data| {
                    let list = data[group]
                        .as_array_mut()
                        .ok_or("Lista de módulos não encontrada")?;
                    list.retain(|name| name.as_str() != Some(key));
                    if next {
                        let order = ["group/aplicativos", "pulseaudio", "custom/notificacoes"];
                        let position = order.iter().position(|item| *item == key);
                        let index = position
                            .and_then(|position| {
                                list.iter().position(|item| {
                                    order[position + 1..]
                                        .iter()
                                        .any(|name| item.as_str() == Some(name))
                                })
                            })
                            .unwrap_or(list.len());
                        list.insert(index, key.into());
                    }
                    Ok(())
                })
            }),
        );
    }
    let extras = section(page, "Relógio e bandeja");
    let format = config["clock"]["format"].as_str().unwrap_or("{:%H:%M}");
    let active = CLOCKS
        .iter()
        .find(|(_, _, raw, _)| format == format!("{{:{raw}}}"))
        .map(|item| item.0)
        .unwrap_or("time");
    let options: Vec<_> = CLOCKS
        .iter()
        .map(|&(key, title, _, _)| (key, title))
        .collect();
    row(
        &extras,
        "preferences-system-time-symbolic",
        "Formato do relógio",
        "",
        &choice(ui, &options, active, |ui, next| {
            files::edit_bar(&ui.paths, |data| {
                let (_, _, display, interval) = CLOCKS
                    .iter()
                    .find(|item| item.0 == next)
                    .ok_or("Formato inválido")?;
                data["clock"]["format"] = format!("{{:{display}}}").into();
                data["clock"]["interval"] = (*interval).into();
                Ok(())
            })
        }),
    );
    let click = config["group/aplicativos"]["drawer"]["click-to-reveal"]
        .as_bool()
        .unwrap_or(true);
    row(
        &extras,
        "input-mouse-symbolic",
        "Como revelar a bandeja",
        "",
        &choice(
            ui,
            &[("click", "Ao clicar"), ("hover", "Ao passar o mouse")],
            if click { "click" } else { "hover" },
            |ui, next| {
                files::edit_bar(&ui.paths, |data| {
                    data["group/aplicativos"]["drawer"]["click-to-reveal"] =
                        (next == "click").into();
                    Ok(())
                })
            },
        ),
    );
    row(
        &extras,
        "input-keyboard-symbolic",
        "Atalho do menu lateral",
        "",
        &ui.open_page_button("Ver atalhos", "shortcuts"),
    );
}

fn windows(ui: &Rc<Ui>, page: &gtk::Box) {
    let config = files::window_config(&ui.paths);
    let opening = section(page, "Como os aplicativos abrem");
    let original = fs::read_to_string(files::umbriel(&ui.paths)).unwrap_or_default();
    let current = original
        .lines()
        .find_map(|line| line.strip_prefix("# BEGIN NAGARA OPENING "))
        .unwrap_or("layout");
    row(
        &opening,
        "view-fullscreen-symbolic",
        "Modo de abertura",
        "Aplica às próximas janelas",
        &choice(
            ui,
            &[
                ("layout", "Seguir o layout"),
                ("floating", "Janela flutuante"),
                ("maximized", "Maximizada com margens"),
                ("edges", "Maximizada até as bordas"),
                ("fullscreen", "Tela cheia"),
            ],
            current,
            set_opening,
        ),
    );

    let finish = section(page, "Bordas e cantos");
    let sample = style(vertical(0), "window-sample");
    let preview = style(vertical(0), "window-sample-frame");
    preview.set_halign(gtk::Align::Center);
    preview.pack_start(&label("Prévia da janela", "setting-title"), false, false, 0);
    sample.add(&preview);
    finish.pack_start(&sample, false, false, 0);
    for (field, title, path, min, max, default) in [
        (
            "corner_radius",
            "Arredondamento do sistema",
            &["appearance"][..],
            0,
            24,
            8,
        ),
        (
            "border_width",
            "Espessura do contorno",
            &["appearance"][..],
            0,
            6,
            1,
        ),
        (
            "radius",
            "Raio do desfoque",
            &["appearance", "blur"][..],
            0,
            24,
            5,
        ),
    ] {
        let current = files::get(&config, path)
            .and_then(|value| value.get(field))
            .and_then(toml::Value::as_integer)
            .unwrap_or(i64::from(default)) as i32;
        row(
            &finish,
            "view-restore-symbolic",
            title,
            "",
            &slider(ui, current, min, max, " px", move |ui, next| {
                files::set_umbriel(&ui.paths, path, field, value(i64::from(next)))?;
                ui.refresh_theme();
                Ok(())
            }),
        );
    }
    for (path, title) in [
        (&["appearance", "shadow"][..], "Sombra"),
        (&["appearance", "blur"][..], "Desfoque"),
    ] {
        let active = files::get(&config, path)
            .and_then(|field| field.get("enabled"))
            .and_then(toml::Value::as_bool)
            .unwrap_or(true);
        row(
            &finish,
            "image-filter-symbolic",
            title,
            "",
            &toggle(ui, active, move |ui, next| {
                files::set_umbriel(&ui.paths, path, "enabled", value(next))
            }),
        );
    }
    let colors = horizontal(8);
    let control = gtk::ColorButton::new();
    let current = fs::read_to_string(ui.paths.panel().join("border-color")).unwrap_or_default();
    if let Ok(color) = gdk::RGBA::parse(current.trim()) {
        control.set_rgba(&color);
    }
    let weak = Rc::downgrade(ui);
    control.connect_color_set(move |control| {
        if let Some(ui) = weak.upgrade() {
            let color = control.rgba();
            let color = format!(
                "#{:02x}{:02x}{:02x}",
                (color.red() * 255.0).round() as u8,
                (color.green() * 255.0).round() as u8,
                (color.blue() * 255.0).round() as u8
            );
            ui.report(set_border_color(&ui, &color));
        }
    });
    colors.pack_start(&control, false, false, 0);
    let automatic = button("Do wallpaper", "action", None);
    let weak = Rc::downgrade(ui);
    automatic.connect_clicked(move |_| {
        if let Some(ui) = weak.upgrade() {
            ui.report(set_border_color(&ui, ""));
        }
    });
    colors.pack_end(&automatic, false, false, 0);
    row(
        &finish,
        "applications-graphics-symbolic",
        "Cor do contorno",
        "Escolha uma cor ou acompanhe o wallpaper",
        &colors,
    );
    let layout = section(page, "Layout");
    row(
        &layout,
        "view-grid-symbolic",
        "Espaçamento entre janelas",
        "",
        &slider(
            ui,
            number(&config, &["layout", "gap"], 8),
            0,
            24,
            " px",
            |ui, next| files::set_umbriel(&ui.paths, &["layout"], "gap", value(i64::from(next))),
        ),
    );
    let motion = section(page, "Movimento e foco");
    row(
        &motion,
        "media-playback-start-symbolic",
        "Animações do Umbriel",
        "",
        &toggle(
            ui,
            enabled(&config, &["animation", "enabled"], true),
            |ui, next| files::set_umbriel(&ui.paths, &["animation"], "enabled", value(next)),
        ),
    );
    row(
        &motion,
        "input-mouse-symbolic",
        "Foco da janela",
        "",
        &choice(
            ui,
            &[
                ("off", "Ao clicar"),
                ("sloppy", "Ao passar o mouse"),
                ("always", "Seguir ponteiro"),
            ],
            text(&config, &["input", "focus", "follows_mouse"], "off"),
            |ui, next| {
                files::set_umbriel(&ui.paths, &["input", "focus"], "follows_mouse", value(next))
            },
        ),
    );
}

fn set_border_color(ui: &Ui, color: &str) -> Result<()> {
    let path = ui.paths.panel().join("border-color");
    let previous = fs::read(&path).ok();
    files::atomic(&path, format!("{color}\n").as_bytes())?;
    if let Err(error) = theme_command(ui, &["refresh"]) {
        if let Some(previous) = previous {
            files::atomic(&path, &previous)?;
        } else {
            fs::remove_file(&path)?;
        }
        return Err(error);
    }
    ui.refresh_theme();
    Ok(())
}

fn set_opening(ui: &Ui, mode: &str) -> Result<()> {
    let path = files::umbriel(&ui.paths).canonicalize()?;
    let original = fs::read_to_string(&path)?;
    let marker =
        regex::Regex::new(r"(?ms)^# BEGIN NAGARA OPENING [a-z]+\n.*?^# END NAGARA OPENING\n\n")?;
    let mut result = marker.replace_all(&original, "").into_owned();
    let field = match mode {
        "layout" => return files::save_umbriel(&path, &original, &result),
        "floating" => "default_floating",
        "maximized" => "default_maximize",
        "edges" => "default_maximize_to_edges",
        "fullscreen" => "default_fullscreen",
        _ => return Err("Modo desconhecido".into()),
    };
    let mut block = format!(
        "# BEGIN NAGARA OPENING {mode}\n[[window_rule]]\nmatch.is_dialog = false\n{field} = true\n"
    );
    if mode == "floating" {
        block.push_str("default_floating_size = { width = 0.70, height = 0.70 }\ndefault_position = { x = 0, y = 0, anchor = \"center\" }\n");
    }
    let parsed: toml::Value = result.parse()?;
    if let Some(rules) = parsed.get("window_rule").and_then(toml::Value::as_array) {
        for rule in rules {
            let Some(selectors) = rule.get("match").and_then(toml::Value::as_table) else {
                continue;
            };
            if !["app_id", "title", "xdg_tag", "content_type"]
                .iter()
                .any(|key| selectors.contains_key(*key))
                || rule.get(field).is_some()
                || ![
                    "default_floating",
                    "default_maximize",
                    "default_maximize_to_edges",
                    "default_fullscreen",
                    "default_floating_size",
                    "default_floating_size_px",
                    "default_position",
                    "default_scratchpad",
                    "default_scrolling_extent",
                    "default_scrolling_extent_px",
                ]
                .iter()
                .any(|key| rule.get(*key).is_some())
            {
                continue;
            }
            block.push_str("\n[[window_rule]]\n");
            for (key, selector) in selectors {
                block.push_str(&format!("match.{key} = {selector}\n"));
            }
            block.push_str(&format!("{field} = false\n"));
        }
    }
    block.push_str("# END NAGARA OPENING\n\n");
    if let Some(position) = regex::Regex::new(r"(?m)^\s*\[\[window_rule\]\]")?.find(&result) {
        result.insert_str(position.start(), &format!("\n{block}"));
    } else {
        result.push('\n');
        result.push_str(&block);
    }
    files::save_umbriel(&path, &original, &result)
}

fn notifications(ui: &Rc<Ui>, page: &gtk::Box) {
    let group = section(page, "Avisos na tela");
    let quiet = ui
        .command(&["makoctl", "mode"])
        .is_ok_and(|data| data.lines().any(|line| line == "nagara-quiet"));
    row(
        &group,
        "notifications-disabled-symbolic",
        "Não perturbe",
        "Silenciar avisos na tela",
        &toggle(ui, quiet, |ui, next| {
            ui.command(&[
                "makoctl",
                "mode",
                if next { "-a" } else { "-r" },
                "nagara-quiet",
            ])?;
            Ok(())
        }),
    );
    let timeout = files::mako(&ui.paths, "default-timeout", None, "30000")
        .ok()
        .and_then(|value| value.parse::<i32>().ok())
        .unwrap_or(30000)
        / 1000;
    row(
        &group,
        "alarm-symbolic",
        "Tempo na tela",
        "",
        &slider(ui, timeout, 3, 30, " s", |ui, next| {
            files::mako(
                &ui.paths,
                "default-timeout",
                Some(&(next * 1000).to_string()),
                "30000",
            )
            .map(|_| ())
        }),
    );
    let anchor = files::mako(&ui.paths, "anchor", None, "top-center")
        .unwrap_or_else(|_| "top-center".into());
    row(
        &group,
        "find-location-symbolic",
        "Posição dos avisos",
        "",
        &choice(
            ui,
            &[
                ("top-center", "Superior central"),
                ("top-right", "Superior direito"),
                ("top-left", "Superior esquerdo"),
                ("bottom-right", "Inferior direito"),
                ("bottom-left", "Inferior esquerdo"),
            ],
            &anchor,
            |ui, next| files::mako(&ui.paths, "anchor", Some(next), "top-center").map(|_| ()),
        ),
    );
    let visible = files::mako(&ui.paths, "max-visible", None, "5")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(5);
    row(
        &group,
        "view-more-symbolic",
        "Avisos simultâneos",
        "",
        &slider(ui, visible, 1, 9, "", |ui, next| {
            files::mako(&ui.paths, "max-visible", Some(&next.to_string()), "5").map(|_| ())
        }),
    );
}

fn media(ui: &Rc<Ui>, page: &gtk::Box) {
    let player = section(page, "Reprodução");
    let current = label("", "setting-title");
    let update = |current: &gtk::Label| {
        let metadata = files::command(&[
            "playerctl",
            "--player=spotify,%any",
            "metadata",
            "--format",
            "{{artist}} — {{title}}",
        ])
        .unwrap_or_else(|_| "Nenhuma faixa em reprodução".into());
        current.set_text(&metadata);
    };
    update(&current);
    let indicator = current.downgrade();
    glib::timeout_add_seconds_local(3, move || {
        if let Some(indicator) = indicator.upgrade() {
            update(&indicator);
            glib::ControlFlow::Continue
        } else {
            glib::ControlFlow::Break
        }
    });
    let controls = horizontal(8);
    for (title, symbol, operation) in [
        ("Anterior", "media-skip-backward-symbolic", "previous"),
        (
            "Tocar/Pausar",
            "media-playback-start-symbolic",
            "play-pause",
        ),
        ("Próxima", "media-skip-forward-symbolic", "next"),
    ] {
        let action = button("", "media-action", Some(symbol));
        action.set_tooltip_text(Some(title));
        let weak = Rc::downgrade(ui);
        action.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                ui.report(
                    ui.command(&["playerctl", "--player=spotify,%any", operation])
                        .map(|_| ()),
                );
            }
        });
        controls.pack_start(&action, false, false, 0);
    }
    row(
        &player,
        "audio-x-generic-symbolic",
        "Faixa atual",
        "",
        &current,
    );
    row(
        &player,
        "media-playback-start-symbolic",
        "Controles de mídia",
        "",
        &controls,
    );
    let app = section(page, "Reprodutor");
    row(
        &app,
        "audio-x-generic-symbolic",
        "Spotify",
        "Abrir aplicativo de música",
        &command(ui, "Abrir", &["gtk-launch", "spotify-launcher"]),
    );
}

fn capture(ui: &Rc<Ui>, page: &gtk::Box) {
    let group = section(page, "Shotori");
    let config = files::window_config(&ui.paths);
    for (title, detail, pattern) in [
        (
            "Editor de captura",
            "Selecionar, desenhar e anotar",
            "/umbriel-capture",
        ),
        (
            "Monitor em foco",
            "Copiar direto para a área de transferência",
            "/umbriel-capture full --screen",
        ),
        (
            "Todos os monitores",
            "Copiar em uma única imagem",
            "/shotori full --full",
        ),
    ] {
        let keys = config
            .get("keybinds")
            .and_then(toml::Value::as_table)
            .into_iter()
            .flatten()
            .filter_map(|(key, value)| {
                let action = value
                    .as_str()
                    .or_else(|| value.get("action").and_then(toml::Value::as_str))?;
                (if pattern == "/umbriel-capture" {
                    action.ends_with(pattern)
                } else {
                    action.contains(pattern)
                })
                .then(|| key.replace("Mod+", "Super+"))
            })
            .collect::<Vec<_>>();
        row(
            &group,
            "camera-photo-symbolic",
            title,
            detail,
            &label(
                &if keys.is_empty() {
                    "Sem atalho".into()
                } else {
                    keys.join(" · ")
                },
                "shortcut",
            ),
        );
    }
    row(
        &group,
        "edit-select-all-symbolic",
        "Copiar texto da imagem",
        "OCR no editor",
        &label("Ctrl + O", "shortcut"),
    );
    row(
        &group,
        "document-save-symbolic",
        "Salvar manualmente",
        "Salvar a partir do editor",
        &label("Ctrl + S", "shortcut"),
    );
    let tools = section(page, "Ferramentas");
    row(
        &tools,
        "camera-photo-symbolic",
        "Capturar agora",
        "",
        &command_button(
            ui,
            "Abrir editor",
            vec![
                ui.paths
                    .config
                    .join("shotori/umbriel-capture")
                    .to_string_lossy()
                    .into_owned(),
            ],
        ),
    );
    row(
        &tools,
        "folder-pictures-symbolic",
        "Pasta de capturas",
        "",
        &command_button(
            ui,
            "Abrir",
            vec![
                "xdg-open".into(),
                ui.paths
                    .home
                    .join("Pictures/Screenshots")
                    .to_string_lossy()
                    .into_owned(),
            ],
        ),
    );
    row(
        &tools,
        "preferences-system-symbolic",
        "Opções do Shotori",
        "",
        &command_button(
            ui,
            "Abrir",
            vec![
                ui.paths
                    .home
                    .join(".local/bin/shotori")
                    .to_string_lossy()
                    .into_owned(),
                "settings".into(),
            ],
        ),
    );
    row(
        &tools,
        "edit-paste-symbolic",
        "Área de transferência",
        "",
        &command_button(
            ui,
            "Abrir",
            vec![
                ui.nagara().to_string_lossy().into_owned(),
                "clipboard".into(),
            ],
        ),
    );
}

fn system(ui: &Rc<Ui>, page: &gtk::Box) {
    let group = section(page, "Desempenho");
    let cpu = label("—", "setting-value");
    let memory = label("—", "setting-value");
    let load = || -> Option<(u64, u64)> {
        let stat = fs::read_to_string("/proc/stat").ok()?;
        let fields = stat
            .lines()
            .next()?
            .split_whitespace()
            .skip(1)
            .filter_map(|item| item.parse::<u64>().ok())
            .collect::<Vec<_>>();
        Some((
            fields.iter().take(8).sum(),
            fields.get(3)? + fields.get(4).copied().unwrap_or(0),
        ))
    };
    let initial = std::cell::Cell::new(load());
    let cpu_weak = cpu.downgrade();
    let mem_weak = memory.downgrade();
    let sample = move || {
        let Some(cpu) = cpu_weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        if let Some(current) = load() {
            if let Some(old) = initial.replace(Some(current)) {
                let total = current.0.saturating_sub(old.0);
                let idle = current.1.saturating_sub(old.1);
                if total != 0 {
                    cpu.set_text(&format!(
                        "{:.0}%",
                        100.0 * (1.0 - idle as f64 / total as f64)
                    ));
                }
            }
        }
        if let Some(mem) = mem_weak.upgrade()
            && let Ok(info) = fs::read_to_string("/proc/meminfo")
        {
            let amount = |key| {
                info.lines()
                    .find_map(|line| line.strip_prefix(key))?
                    .split_whitespace()
                    .next()?
                    .parse::<f64>()
                    .ok()
            };
            if let (Some(total), Some(free)) = (amount("MemTotal:"), amount("MemAvailable:")) {
                mem.set_text(&format!(
                    "{:.1} / {:.1} GiB",
                    (total - free) / 1048576.0,
                    total / 1048576.0
                ));
            }
        }
        glib::ControlFlow::Continue
    };
    sample();
    glib::timeout_add_seconds_local(2, sample);
    row(
        &group,
        "utilities-system-monitor-symbolic",
        "CPU",
        "Uso de processamento",
        &cpu,
    );
    row(
        &group,
        "utilities-system-monitor-symbolic",
        "Memória",
        "Memória RAM em uso",
        &memory,
    );
    let session = section(page, "Sessão");
    row(
        &session,
        "view-grid-symbolic",
        "Menu lateral",
        "Calendário, atalhos, mídia e controles rápidos",
        &command_button(
            ui,
            "Abrir",
            vec![ui.nagara().to_string_lossy().into_owned(), "panel".into()],
        ),
    );
    row(
        &session,
        "dialog-information-symbolic",
        "Nagara",
        "Versão instalada",
        &label(env!("CARGO_PKG_VERSION"), "setting-value"),
    );
}
