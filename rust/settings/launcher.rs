use super::*;
use crate::catalog::Options;
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

pub(super) fn style_dialog(dialog: &impl IsA<gtk::Window>) {
    let dialog = dialog.as_ref();
    dialog.set_widget_name("nagara-settings");
    dialog.style_context().add_class("catalog-dialog");
    dialog.set_destroy_with_parent(true);
    if let Some(visual) = WidgetExt::screen(dialog).and_then(|screen| screen.rgba_visual()) {
        dialog.set_visual(Some(&visual));
    }
}

pub(super) fn page(ui: &Rc<Ui>, page: &gtk::Box) {
    let data = catalog::read(&files::launcher_file(&ui.paths));
    let options = Options::new(&data);
    let sample = style(horizontal(7), "launcher-preview-surface");
    sample.set_halign(gtk::Align::Center);
    sample.set_margin_top(22);
    sample.set_margin_bottom(22);
    for entry in catalog::entries(&data)
        .into_iter()
        .take(options.visible_apps as usize)
    {
        let image = gtk::Image::from_gicon(&entry.icon, gtk::IconSize::Dialog);
        image.set_pixel_size(options.icon_size);
        sample.pack_start(&image, false, false, 0);
    }
    page.pack_start(&sample, false, false, 0);
    let group = section(page, "Visual");
    for (key, title, current, min, max, unit) in [
        (
            "icon_size",
            "Tamanho dos ícones",
            options.icon_size,
            26,
            46,
            " px",
        ),
        (
            "visible_apps",
            "Aplicativos visíveis",
            options.visible_apps,
            4,
            9,
            "",
        ),
        (
            "opacity",
            "Opacidade do fundo",
            options.opacity,
            50,
            100,
            "%",
        ),
        (
            "scroll_speed",
            "Velocidade de rolagem",
            (options.scroll_speed * 100.0).round() as i32,
            50,
            175,
            "%",
        ),
        (
            "animation_duration",
            "Duração da animação",
            options.duration as i32,
            0,
            450,
            " ms",
        ),
    ] {
        row(
            &group,
            "view-app-grid-symbolic",
            title,
            "",
            &slider(ui, current, min, max, unit, move |ui, next| {
                files::update_launcher(&ui.paths, |data| {
                    data[key] = Value::from(next);
                    Ok(())
                })
            }),
        );
    }
    row(
        &group,
        "applications-graphics-symbolic",
        "Usar opacidade do tema",
        "",
        &toggle(ui, options.theme_opacity, |ui, next| {
            files::update_launcher(&ui.paths, |data| {
                data["theme_opacity"] = Value::Bool(next);
                Ok(())
            })
        }),
    );
    let actions = section(page, "Comportamento");
    row(
        &actions,
        "system-search-symbolic",
        "Abrir com pesquisa",
        "",
        &toggle(ui, options.search_on_open, |ui, next| {
            files::update_launcher(&ui.paths, |data| {
                data["search_on_open"] = Value::Bool(next);
                Ok(())
            })
        }),
    );
    let manage = button("Gerenciar", "primary", Some("view-app-grid-symbolic"));
    let weak = Rc::downgrade(ui);
    manage.connect_clicked(move |_| {
        if let Some(ui) = weak.upgrade() {
            editor(&ui);
        }
    });
    row(
        &actions,
        "view-app-grid-symbolic",
        "Aplicativos do lançador",
        "Atalhos, aplicativos ocultos e entradas personalizadas",
        &manage,
    );
}

enum EditorEntry {
    Desktop(gio::DesktopAppInfo),
    Custom(Value),
}

fn editor(ui: &Rc<Ui>) {
    let dialog = gtk::Dialog::builder()
        .title("Aplicativos do lançador")
        .transient_for(&ui.window)
        .modal(true)
        .use_header_bar(1)
        .build();
    style_dialog(&dialog);
    dialog.set_default_size(620, 570);
    dialog.add_button("Fechar", gtk::ResponseType::Close);
    dialog.connect_response(|dialog, response| {
        if response != gtk::ResponseType::DeleteEvent {
            dialog.close();
        }
    });
    let area = dialog.content_area();
    area.set_border_width(14);
    area.set_spacing(10);
    let top = horizontal(8);
    let search = style(gtk::SearchEntry::new(), "settings-search");
    search.set_placeholder_text(Some("Filtrar aplicativos"));
    top.pack_start(&search, true, true, 0);
    let add = button("Adicionar atalho", "primary", Some("list-add-symbolic"));
    top.pack_end(&add, false, false, 0);
    area.pack_start(&top, false, false, 0);
    let message = label("", "status-error");
    area.pack_start(&message, false, false, 0);
    let scroll = scroll();
    let list = style(vertical(0), "catalog-list");
    scroll.add(&list);
    area.pack_start(&scroll, true, true, 0);
    let rows = Rc::new(Entries {
        paths: Rc::clone(&ui.paths),
        dialog: dialog.downgrade(),
        rows: list,
        query: search.downgrade(),
        message,
    });
    let weak = Rc::downgrade(&rows);
    search.connect_search_changed(move |_| {
        if let Some(rows) = weak.upgrade() {
            rows.refresh();
        }
    });
    let weak = Rc::downgrade(&rows);
    add.connect_clicked(move |_| {
        if let Some(rows) = weak.upgrade() {
            rows.add();
        }
    });
    let monitor = gio::AppInfoMonitor::get();
    let weak = Rc::downgrade(&rows);
    let handler = monitor.connect_changed(move |_| {
        if let Some(rows) = weak.upgrade() {
            rows.refresh();
        }
    });
    let life = RefCell::new(Some((rows.clone(), monitor, handler)));
    dialog.connect_destroy(move |_| {
        if let Some((_, monitor, handler)) = life.take() {
            monitor.disconnect(handler);
        }
    });
    rows.refresh();
    dialog.show_all();
}

struct Entries {
    paths: Rc<Paths>,
    dialog: glib::WeakRef<gtk::Dialog>,
    rows: gtk::Box,
    query: glib::WeakRef<gtk::SearchEntry>,
    message: gtk::Label,
}

impl Entries {
    fn refresh(self: &Rc<Self>) {
        for row in self.rows.children() {
            self.rows.remove(&row);
        }
        let config = catalog::read(&files::launcher_file(&self.paths));
        let query = self
            .query
            .upgrade()
            .map(|entry| catalog::folded(entry.text().as_str()))
            .unwrap_or_default();
        let empty = Vec::new();
        let hidden = config["hidden_apps"].as_array().unwrap_or(&empty);
        let mut entries: Vec<_> = gio::AppInfo::all()
            .into_iter()
            .filter_map(|item| item.downcast::<gio::DesktopAppInfo>().ok())
            .filter(|item| item.should_show() && item.id().is_some())
            .map(|item| (item.display_name().to_string(), EditorEntry::Desktop(item)))
            .collect();
        for item in config["shortcuts"].as_array().into_iter().flatten() {
            if let (Some(name), Some(_)) = (item["name"].as_str(), item["id"].as_str()) {
                entries.push((name.to_owned(), EditorEntry::Custom(item.clone())));
            }
        }
        entries.sort_by_cached_key(|(name, _)| catalog::folded(name));
        for (name, entry) in entries {
            let (id, detail, image, custom) = match entry {
                EditorEntry::Desktop(app) => (
                    app.id().map(|id| id.to_string()).unwrap_or_default(),
                    app.description()
                        .map(|text| text.to_string())
                        .unwrap_or_default(),
                    app.icon(),
                    false,
                ),
                EditorEntry::Custom(item) => (
                    item["id"].as_str().unwrap_or("").to_owned(),
                    item["target"].as_str().unwrap_or("").to_owned(),
                    item["icon"]
                        .as_str()
                        .map(|path| gio::FileIcon::new(&gio::File::for_path(path)).upcast()),
                    true,
                ),
            };
            let terms = catalog::folded(&format!("{name} {id} {detail}"));
            if !query.split_whitespace().all(|word| terms.contains(word)) {
                continue;
            }
            let masked = hidden.iter().any(|item| item.as_str() == Some(&id));
            let line = style(horizontal(10), "catalog-row");
            let image = image
                .map(|icon| gtk::Image::from_gicon(&icon, gtk::IconSize::Button))
                .unwrap_or_else(|| icon("application-x-executable-symbolic"));
            image.set_pixel_size(26);
            line.pack_start(&image, false, false, 0);
            let details = vertical(4);
            details.pack_start(&label(&name, "setting-title"), false, false, 0);
            let description = if masked {
                format!("Oculto · {detail}")
            } else {
                detail
            };
            if !description.is_empty() {
                details.pack_start(&label(&description, "setting-detail"), false, false, 0);
            }
            line.pack_start(&details, true, true, 0);
            let action = button(
                if custom {
                    "Apagar"
                } else if masked {
                    "Restaurar"
                } else {
                    "Ocultar"
                },
                "action",
                None,
            );
            let weak = Rc::downgrade(self);
            action.connect_clicked(move |_| {
                let Some(rows) = weak.upgrade() else { return };
                if custom {
                    let Some(parent) = rows.dialog.upgrade() else {
                        return;
                    };
                    let confirm = gtk::MessageDialog::new(
                        Some(&parent),
                        gtk::DialogFlags::MODAL,
                        gtk::MessageType::Question,
                        gtk::ButtonsType::YesNo,
                        &format!("Apagar o atalho de {name}?"),
                    );
                    let response = confirm.run();
                    confirm.close();
                    if response != gtk::ResponseType::Yes {
                        return;
                    }
                }
                let result = files::update_launcher(&rows.paths, |data| {
                    if custom {
                        if let Some(items) = data["shortcuts"].as_array_mut() {
                            items.retain(|item| item["id"].as_str() != Some(&id));
                        }
                    } else {
                        let mut items = data["hidden_apps"].as_array().cloned().unwrap_or_default();
                        items.retain(|item| item.as_str() != Some(&id));
                        if !masked {
                            items.push(Value::String(id.clone()));
                        }
                        data["hidden_apps"] = Value::Array(items);
                    }
                    Ok(())
                });
                rows.changed(result);
            });
            line.pack_end(&action, false, false, 0);
            self.rows.pack_start(&line, false, false, 0);
        }
        if self.rows.children().is_empty() {
            self.rows.pack_start(
                &label("Nenhum aplicativo encontrado", "setting-row"),
                false,
                false,
                0,
            );
        }
        self.rows.show_all();
    }

    fn changed(self: &Rc<Self>, result: Result<()>) {
        match result {
            Ok(()) => {
                self.message.set_text("");
                self.refresh();
            }
            Err(error) => self.message.set_text(&error.to_string()),
        }
    }

    fn add(self: &Rc<Self>) {
        let Some(parent) = self.dialog.upgrade() else {
            return;
        };
        let dialog = gtk::Dialog::builder()
            .title("Adicionar atalho")
            .transient_for(&parent)
            .modal(true)
            .use_header_bar(1)
            .build();
        style_dialog(&dialog);
        dialog.set_default_size(500, 350);
        dialog.add_button("Cancelar", gtk::ResponseType::Cancel);
        dialog.add_button("Adicionar", gtk::ResponseType::Ok);
        let area = dialog.content_area();
        area.set_border_width(14);
        area.set_spacing(9);
        let kinds = style(gtk::ComboBoxText::new(), "settings-combo");
        kinds.append(
            Some("file"),
            "Arquivo (.exe, AppImage, .desktop ou executável)",
        );
        kinds.append(Some("flatpak"), "Flatpak instalado");
        kinds.append(Some("command"), "Comando do sistema");
        kinds.set_active_id(Some("file"));
        let name = style(gtk::Entry::new(), "settings-search");
        name.set_placeholder_text(Some("Nome do atalho (opcional)"));
        let file = gtk::FileChooserButton::new("Escolher aplicativo", gtk::FileChooserAction::Open);
        let target = style(gtk::Entry::new(), "settings-search");
        let permission =
            gtk::CheckButton::with_label("Permitir a execução do arquivo, se necessário");
        let image = gtk::FileChooserButton::new("Escolher ícone", gtk::FileChooserAction::Open);
        let filter = gtk::FileFilter::new();
        filter.add_pixbuf_formats();
        image.add_filter(filter);
        let error = label("", "status-error");
        area.pack_start(&kinds, false, false, 0);
        area.pack_start(&name, false, false, 0);
        area.pack_start(&file, false, false, 0);
        area.pack_start(&target, false, false, 0);
        area.pack_start(&permission, false, false, 0);
        area.pack_start(&label("Ícone (opcional)", "setting-title"), false, false, 0);
        area.pack_start(&image, false, false, 0);
        area.pack_start(&error, false, false, 0);
        let update = move |kind: Option<&str>,
                           file: &gtk::FileChooserButton,
                           target: &gtk::Entry,
                           permission: &gtk::CheckButton| {
            let is_file = kind == Some("file");
            file.set_visible(is_file);
            target.set_visible(!is_file);
            target.set_placeholder_text(Some(if kind == Some("flatpak") {
                "ID do Flatpak"
            } else {
                "Comando e argumentos"
            }));
            let needs_permission = file
                .filename()
                .is_some_and(|file| !matches!(suffix(&file).as_str(), "exe" | "desktop"));
            permission.set_visible(is_file && needs_permission);
        };
        let weak_file = file.downgrade();
        let weak_target = target.downgrade();
        let weak_permission = permission.downgrade();
        kinds.connect_changed(move |kinds| {
            if let (Some(file), Some(target), Some(permission)) = (
                weak_file.upgrade(),
                weak_target.upgrade(),
                weak_permission.upgrade(),
            ) {
                update(kinds.active_id().as_deref(), &file, &target, &permission);
            }
        });
        let weak_kind = kinds.downgrade();
        let weak_target = target.downgrade();
        let weak_permission = permission.downgrade();
        file.connect_file_set(move |file| {
            if let (Some(kinds), Some(target), Some(permission)) = (
                weak_kind.upgrade(),
                weak_target.upgrade(),
                weak_permission.upgrade(),
            ) {
                update(kinds.active_id().as_deref(), file, &target, &permission);
            }
        });
        dialog.show_all();
        update(Some("file"), &file, &target, &permission);
        while dialog.run() == gtk::ResponseType::Ok {
            let kind = kinds.active_id().unwrap_or_else(|| "file".into());
            let text = if kind == "file" {
                file.filename()
                    .map(|path| path.to_string_lossy().into_owned())
                    .unwrap_or_default()
            } else {
                target.text().to_string()
            };
            match add_entry(
                &self.paths,
                &kind,
                name.text().as_str(),
                &text,
                image.filename(),
                permission.is_active(),
            ) {
                Ok(()) => {
                    self.changed(Ok(()));
                    break;
                }
                Err(issue) => error.set_text(&issue.to_string()),
            }
        }
        dialog.close();
    }
}

fn suffix(path: &Path) -> String {
    path.extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn add_entry(
    paths: &Paths,
    kind: &str,
    name: &str,
    target: &str,
    icon: Option<PathBuf>,
    allow: bool,
) -> Result<()> {
    let name = name.trim();
    let target = target.trim();
    if target.is_empty() {
        return Err("Informe o destino do atalho".into());
    }
    let default = match kind {
        "file" => {
            let path = Path::new(target);
            if !path.is_file() {
                return Err("Escolha um arquivo existente".into());
            }
            match suffix(path).as_str() {
                "desktop" => gio::DesktopAppInfo::from_filename(path)
                    .ok_or("Arquivo .desktop inválido")?
                    .display_name()
                    .to_string(),
                "exe" => {
                    if glib::find_program_in_path("wine").is_none() {
                        return Err("Esse programa precisa do Wine".into());
                    }
                    path.file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                }
                _ => {
                    let meta = fs::metadata(path)?;
                    let mode = meta.permissions().mode();
                    if mode & 0o111 == 0 {
                        if !allow {
                            return Err("Marque a opção para permitir a execução".into());
                        }
                        fs::set_permissions(path, fs::Permissions::from_mode(mode | 0o100))?;
                    }
                    path.file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                }
            }
        }
        "flatpak" => {
            if !regex::Regex::new(r"^[A-Za-z_][A-Za-z0-9_-]*(?:\.[A-Za-z_][A-Za-z0-9_-]*){2,}$")?
                .is_match(target)
            {
                return Err("Informe um ID do Flatpak, como org.mozilla.firefox".into());
            }
            let found = files::command(&["flatpak", "info", "--show-ref", target])?;
            if !found.starts_with("app/") {
                return Err("Esse ID não é de um aplicativo Flatpak".into());
            }
            if name.is_empty()
                && icon.is_none()
                && let Some(app) = gio::DesktopAppInfo::new(&format!("{target}.desktop"))
                    .filter(|item| item.should_show())
                && let Some(id) = app.id()
            {
                return files::update_launcher(paths, |data| {
                    if let Some(hidden) = data["hidden_apps"].as_array_mut() {
                        hidden.retain(|item| item.as_str() != Some(id.as_str()));
                    }
                    Ok(())
                });
            }
            target.rsplit('.').next().unwrap_or(target).to_owned()
        }
        "command" => {
            let argv = glib::shell_parse_argv(target)?;
            let program = argv
                .first()
                .filter(|item| glib::find_program_in_path(item).is_some())
                .ok_or("Comando não encontrado")?;
            Path::new(program)
                .file_name()
                .unwrap_or(program)
                .to_string_lossy()
                .into_owned()
        }
        _ => return Err("Tipo de atalho desconhecido".into()),
    };
    let mut record = json!({"id": format!("custom-{}", glib::uuid_string_random().replace('-', "")),
        "kind": kind, "name": if name.is_empty() { &default } else { name }, "target": target});
    if let Some(icon) = icon {
        record["icon"] = Value::String(icon.to_string_lossy().into_owned());
    }
    files::update_launcher(paths, |data| {
        if !data["shortcuts"].is_array() {
            data["shortcuts"] = json!([]);
        }
        data["shortcuts"]
            .as_array_mut()
            .ok_or("Lista de atalhos inválida")?
            .push(record);
        Ok(())
    })
}
