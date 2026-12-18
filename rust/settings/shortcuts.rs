use super::*;
use std::collections::BTreeSet;
use toml_edit::{Item, value};

const SYMBOL: &str = "input-keyboard-symbolic";

pub(super) fn page(ui: &Rc<Ui>, page: &gtk::Box) {
    let config = files::window_config(&ui.paths);
    let group = section(page, "Repetição do teclado");
    for (key, title, detail, default, min, max, unit) in [
        (
            "repeat_rate",
            "Velocidade de repetição",
            "Pressionamentos por segundo",
            25,
            0,
            100,
            "/s",
        ),
        (
            "repeat_delay",
            "Espera inicial",
            "Tempo até a primeira repetição",
            600,
            150,
            1000,
            " ms",
        ),
    ] {
        let current = files::get(&config, &["input", "keyboard", key])
            .and_then(toml::Value::as_integer)
            .map(|value| value as i32)
            .unwrap_or(default);
        row(
            &group,
            SYMBOL,
            title,
            detail,
            &slider(ui, current, min, max, unit, move |ui, next| {
                files::set_umbriel(
                    &ui.paths,
                    &["input", "keyboard"],
                    key,
                    value(i64::from(next)),
                )
            }),
        );
    }
    let heading = horizontal(8);
    heading.pack_start(&label("Atalhos do sistema", "section-title"), true, true, 0);
    let search = style(gtk::SearchEntry::new(), "settings-search");
    search.set_placeholder_text(Some("Filtrar atalhos"));
    heading.pack_start(&search, false, false, 0);
    let add = button("Novo atalho", "primary", Some("list-add-symbolic"));
    heading.pack_end(&add, false, false, 0);
    page.pack_start(&heading, false, false, 0);
    let rows = style(vertical(0), "settings-card");
    page.pack_start(&rows, false, false, 0);
    let weak = Rc::downgrade(ui);
    let list = rows.downgrade();
    search.connect_search_changed(move |search| {
        if let (Some(ui), Some(list)) = (weak.upgrade(), list.upgrade()) {
            render(&ui, &list, search.text().as_str());
        }
    });
    let weak = Rc::downgrade(ui);
    let list = rows.downgrade();
    let query = search.downgrade();
    add.connect_clicked(move |_| {
        if let (Some(ui), Some(list), Some(search)) =
            (weak.upgrade(), list.upgrade(), query.upgrade())
            && edit(&ui, None)
        {
            render(&ui, &list, search.text().as_str());
        }
    });
    render(ui, &rows, "");
}

fn action(value: &toml::Value) -> &str {
    value
        .as_str()
        .or_else(|| value.get("action").and_then(toml::Value::as_str))
        .unwrap_or("")
}

fn render(ui: &Rc<Ui>, list: &gtk::Box, input: &str) {
    for widget in list.children() {
        list.remove(&widget);
    }
    let config = files::window_config(&ui.paths);
    let query = catalog::folded(input);
    let Some(bindings) = config.get("keybinds").and_then(toml::Value::as_table) else {
        list.pack_start(
            &label("Nenhum atalho configurado", "setting-row"),
            false,
            false,
            0,
        );
        list.show_all();
        return;
    };
    for (key, setting) in bindings {
        let title = action(setting);
        let display = key.replace("Mod+", "Super+");
        let search = catalog::folded(&format!("{title} {display} {key}"));
        if !query.split_whitespace().all(|word| search.contains(word)) {
            continue;
        }
        let control = horizontal(6);
        control.pack_start(&label(&display, "shortcut"), false, false, 0);
        let edit_button = button("Editar", "action", None);
        let remove = button("", "action", Some("edit-delete-symbolic"));
        remove.set_tooltip_text(Some("Apagar atalho"));
        control.pack_start(&edit_button, false, false, 0);
        control.pack_start(&remove, false, false, 0);
        row(list, SYMBOL, title, "", &control);
        let weak = Rc::downgrade(ui);
        let rows = list.downgrade();
        let chord = key.clone();
        let query = input.to_owned();
        edit_button.connect_clicked(move |_| {
            if let (Some(ui), Some(list)) = (weak.upgrade(), rows.upgrade())
                && edit(&ui, Some(chord.as_str()))
            {
                render(&ui, &list, &query);
            }
        });
        let weak = Rc::downgrade(ui);
        let rows = list.downgrade();
        let chord = key.clone();
        let query = input.to_owned();
        remove.connect_clicked(move |_| {
            if let (Some(ui), Some(list)) = (weak.upgrade(), rows.upgrade()) {
                let prompt = gtk::MessageDialog::new(
                    Some(&ui.window),
                    gtk::DialogFlags::MODAL,
                    gtk::MessageType::Question,
                    gtk::ButtonsType::YesNo,
                    &format!("Apagar o atalho {}?", chord.replace("Mod+", "Super+")),
                );
                let response = prompt.run();
                prompt.close();
                if response == gtk::ResponseType::Yes
                    && ui.report(files::edit_umbriel(&ui.paths, |doc| {
                        let table = files::table(doc, &["keybinds"])?;
                        if table.remove(&chord).is_none() {
                            return Err("O atalho já foi removido".into());
                        }
                        Ok(())
                    }))
                {
                    render(&ui, &list, &query);
                }
            }
        });
    }
    if list.children().is_empty() {
        list.pack_start(
            &label("Nenhum atalho encontrado", "setting-row"),
            false,
            false,
            0,
        );
    }
    list.show_all();
}

fn edit(ui: &Ui, previous: Option<&str>) -> bool {
    let dialog = gtk::Dialog::with_buttons(
        Some(if previous.is_some() {
            "Editar atalho"
        } else {
            "Novo atalho"
        }),
        Some(&ui.window),
        gtk::DialogFlags::MODAL,
        &[
            ("Cancelar", gtk::ResponseType::Cancel),
            ("Salvar", gtk::ResponseType::Ok),
        ],
    );
    super::launcher::style_dialog(&dialog);
    let area = dialog.content_area();
    area.set_border_width(14);
    area.set_spacing(8);
    let chord = style(gtk::Entry::new(), "settings-search");
    chord.set_placeholder_text(Some("Super+Shift+J"));
    area.pack_start(&label("Combinação", "setting-title"), false, false, 0);
    area.pack_start(&chord, false, false, 0);
    let actions = style(gtk::ComboBoxText::with_entry(), "settings-combo");
    let config = files::window_config(&ui.paths);
    let options = config.get("keybinds").and_then(toml::Value::as_table);
    let mut known = BTreeSet::from([
        "window-close",
        "window-toggle-fullscreen",
        "window-toggle-floating",
        "overview-toggle",
        "workspace-previous",
        "workspace-next",
        "spawn kitty",
        "spawn nautilus",
    ]);
    if let Some(options) = options {
        known.extend(options.values().map(action).filter(|v| !v.is_empty()));
    }
    for item in known {
        actions.append_text(item);
    }
    let Some(entry) = actions.child().and_downcast::<gtk::Entry>() else {
        dialog.close();
        return false;
    };
    let previous_value = previous.and_then(|key| options.and_then(|table| table.get(key)));
    if let Some(value) = previous_value {
        chord.set_text(
            previous
                .unwrap_or("")
                .rsplit(',')
                .next()
                .unwrap_or("")
                .replace("Mod+", "Super+")
                .as_str(),
        );
        entry.set_text(action(value));
    }
    area.pack_start(&label("Ação do Umbriel", "setting-title"), false, false, 0);
    area.pack_start(&actions, false, false, 0);
    let feedback = label("", "status-error");
    feedback.set_line_wrap(true);
    area.pack_start(&feedback, false, false, 0);
    dialog.set_default_size(430, 230);
    dialog.set_default_response(gtk::ResponseType::Ok);
    chord.set_activates_default(true);
    dialog.show_all();
    let mut changed = false;
    while dialog.run() == gtk::ResponseType::Ok {
        let result = save(
            ui,
            previous,
            chord.text().as_str(),
            entry.text().as_str(),
            previous_value,
        );
        match result {
            Ok(()) => {
                ui.status("Atalho salvo", false);
                changed = true;
                break;
            }
            Err(error) => feedback.set_text(&error.to_string()),
        }
    }
    dialog.close();
    changed
}

fn normalize(input: &str) -> Result<String> {
    let mut parts: Vec<_> = input.split('+').map(str::trim).collect();
    let key = parts.pop().unwrap_or("");
    if key.is_empty()
        || !key
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == b'_')
    {
        return Err("Use uma combinação como Super+Shift+J, Ctrl+F2 ou Print".into());
    }
    let order = ["Mod", "Ctrl", "Alt", "Shift", "Mod2", "Mod3", "Mod5"];
    let mut chosen = Vec::new();
    for part in parts {
        let part = match part.to_ascii_lowercase().as_str() {
            "mod" | "super" | "logo" | "meta" => "Mod",
            "ctrl" | "control" => "Ctrl",
            "alt" => "Alt",
            "shift" => "Shift",
            "mod2" => "Mod2",
            "mod3" => "Mod3",
            "mod5" => "Mod5",
            _ => return Err(format!("Modificador inválido: {part}").into()),
        };
        if chosen.contains(&part) {
            return Err("Modificador repetido".into());
        }
        chosen.push(part);
    }
    let mut result: Vec<String> = order
        .into_iter()
        .filter(|part| chosen.contains(part))
        .map(str::to_owned)
        .collect();
    result.push(if key.len() == 1 {
        key.to_ascii_uppercase()
    } else {
        key.to_owned()
    });
    Ok(result.join("+"))
}

fn identity(chord: &str) -> String {
    let (prefix, keys) = chord.rsplit_once(',').unwrap_or(("", chord));
    format!(
        "{prefix},{}",
        normalize(keys).unwrap_or_else(|_| keys.into())
    )
    .to_ascii_lowercase()
}

fn save(
    ui: &Ui,
    previous: Option<&str>,
    input: &str,
    chosen: &str,
    expected: Option<&toml::Value>,
) -> Result<()> {
    let chosen = chosen.trim();
    if chosen.is_empty() {
        return Err("Selecione ou escreva uma ação".into());
    }
    let keys = normalize(input)?;
    let chord = if let Some((prefix, _)) = previous.and_then(|prior| prior.rsplit_once(',')) {
        format!("{prefix},{keys}")
    } else {
        keys
    };
    files::edit_umbriel(&ui.paths, |doc| {
        let current: toml::Value = doc.to_string().parse()?;
        if let Some(old) = previous
            && files::get(&current, &["keybinds", old]) != expected
        {
            return Err("O atalho mudou. Recarregue a lista.".into());
        }
        let table = files::table(doc, &["keybinds"])?;
        if table
            .iter()
            .any(|(key, _)| Some(key) != previous && identity(key) == identity(&chord))
        {
            return Err("Essa combinação já está em uso".into());
        }
        let mut binding = if let Some(old) = previous {
            table.remove(old).ok_or("Atalho não encontrado")?
        } else {
            value(chosen)
        };
        if let Item::Value(toml_edit::Value::InlineTable(ref mut properties)) = binding {
            properties.insert("action", toml_edit::Value::from(chosen));
        } else {
            binding = value(chosen);
        }
        table.insert(&chord, binding);
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normalized_shortcut_preserves_submap_identity() {
        assert_eq!(normalize("ctrl+Super+j").unwrap(), "Mod+Ctrl+J");
        assert_eq!(
            identity("submap[monitor],Super+a"),
            identity("submap[monitor],Mod+A")
        );
        assert_ne!(identity("submap[monitor],Super+a"), identity("Super+A"));
        assert!(normalize("Mod+Super+A").is_err());
    }
}
