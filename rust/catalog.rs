use gtk::{gio, glib, prelude::*};
use serde_json::Value;
use std::{
    collections::HashSet,
    ffi::{OsStr, OsString},
    fs,
    path::Path,
};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

use crate::Result;

pub fn read(path: &Path) -> Value {
    fs::read(path)
        .ok()
        .and_then(|data| serde_json::from_slice(&data).ok())
        .unwrap_or_default()
}

pub fn folded(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    for ch in text.nfd().filter(|ch| !is_combining_mark(*ch)) {
        match ch {
            'ß' | 'ẞ' => result.push_str("ss"),
            'ς' => result.push('σ'),
            _ => result.extend(ch.to_lowercase()),
        }
    }
    result
}

pub struct Options {
    pub icon_size: i32,
    pub visible_apps: i32,
    pub opacity: i32,
    pub scroll_speed: f64,
    pub duration: u32,
    pub theme_opacity: bool,
    pub search_on_open: bool,
}

impl Options {
    pub fn new(data: &Value) -> Self {
        let number = |key: &str, default, min, max| {
            data[key].as_i64().unwrap_or(default).clamp(min, max) as i32
        };
        Self {
            icon_size: number("icon_size", 36, 26, 46),
            visible_apps: number("visible_apps", 7, 4, 9),
            opacity: number("opacity", 76, 50, 100),
            scroll_speed: f64::from(number("scroll_speed", 100, 50, 175)) / 100.0,
            duration: number("animation_duration", 230, 0, 450) as u32,
            theme_opacity: data["theme_opacity"].as_bool().unwrap_or(true),
            search_on_open: data["search_on_open"].as_bool().unwrap_or(false),
        }
    }
}

pub struct Entry {
    id: String,
    pub name: String,
    pub terms: String,
    pub icon: gio::Icon,
    launch: Launch,
}

enum Launch {
    Desktop(gio::DesktopAppInfo),
    Shortcut { kind: String, target: String },
}

fn fallback_icon() -> gio::Icon {
    gio::ThemedIcon::new("application-x-executable").upcast()
}

pub fn entries(data: &Value) -> Vec<Entry> {
    let hidden: HashSet<_> = data["hidden_apps"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let mut entries = Vec::new();
    for app in gio::AppInfo::all() {
        let Ok(app) = app.downcast::<gio::DesktopAppInfo>() else {
            continue;
        };
        let Some(id) = app.id() else { continue };
        if hidden.contains(id.as_str()) || !app.should_show() {
            continue;
        }
        let id = id.to_string();
        let name = app.display_name().to_string();
        let mut metadata = vec![
            name.clone(),
            id.clone(),
            app.executable().to_string_lossy().into_owned(),
        ];
        metadata.extend(app.description().map(|value| value.to_string()));
        metadata.extend(app.generic_name().map(|value| value.to_string()));
        metadata.extend(app.keywords().into_iter().map(|value| value.to_string()));
        metadata.push(
            if app.string("X-Flatpak").is_some() {
                "Flatpak"
            } else {
                "Instalado no sistema"
            }
            .into(),
        );
        entries.push(Entry {
            id,
            name,
            terms: folded(&metadata.join(" ")),
            icon: app.icon().unwrap_or_else(fallback_icon),
            launch: Launch::Desktop(app),
        });
    }
    for item in data["shortcuts"].as_array().into_iter().flatten() {
        let (Some(id), Some(name), Some(kind), Some(target)) = (
            item["id"].as_str(),
            item["name"].as_str(),
            item["kind"].as_str(),
            item["target"].as_str(),
        ) else {
            continue;
        };
        if [id, name, target]
            .iter()
            .any(|value| value.is_empty() || value.contains('\0'))
            || !matches!(kind, "file" | "command" | "flatpak")
        {
            continue;
        }
        let icon = item["icon"]
            .as_str()
            .filter(|path| Path::new(path).is_file())
            .map(|path| gio::FileIcon::new(&gio::File::for_path(path)).upcast())
            .or_else(|| match kind {
                "flatpak" => gio::DesktopAppInfo::new(&format!("{target}.desktop"))
                    .and_then(|desktop| desktop.icon())
                    .or_else(|| {
                        Some(
                            gio::ThemedIcon::from_names(&[target, "application-x-executable"])
                                .upcast(),
                        )
                    }),
                "file" if extension(Path::new(target)) == "desktop" => {
                    gio::DesktopAppInfo::from_filename(target).and_then(|desktop| desktop.icon())
                }
                _ => None,
            })
            .unwrap_or_else(fallback_icon);
        entries.push(Entry {
            id: id.into(),
            name: name.into(),
            terms: folded(&format!("{name} {id} {target}")),
            icon,
            launch: Launch::Shortcut {
                kind: kind.into(),
                target: target.into(),
            },
        });
    }
    entries.sort_by_cached_key(|entry| (folded(&entry.name), entry.id.clone()));
    entries
}

fn extension(path: &Path) -> String {
    path.extension()
        .and_then(OsStr::to_str)
        .unwrap_or_default()
        .to_ascii_lowercase()
}

pub(crate) fn launch_desktop(
    app: &gio::DesktopAppInfo,
    context: Option<&gio::AppLaunchContext>,
) -> Result<()> {
    let app =
        if app.boolean("Terminal") && glib::find_program_in_path("xdg-terminal-exec").is_none() {
            let path = app
                .filename()
                .ok_or("O aplicativo não tem um arquivo .desktop")?;
            let desktop = glib::KeyFile::new();
            desktop.load_from_file(path, glib::KeyFileFlags::KEEP_TRANSLATIONS)?;
            let command = desktop.string("Desktop Entry", "Exec")?;
            desktop.set_boolean("Desktop Entry", "Terminal", false);
            desktop.set_boolean("Desktop Entry", "DBusActivatable", false);
            desktop.set_string("Desktop Entry", "Exec", &format!("kitty -- {command}"));
            gio::DesktopAppInfo::from_keyfile(&desktop)
                .ok_or("Não foi possível ler esse arquivo .desktop.")?
        } else {
            app.clone()
        };
    app.launch(&[], context)?;
    Ok(())
}

impl Entry {
    pub fn launch(&self, context: Option<&gio::AppLaunchContext>) -> Result<()> {
        let (kind, target) = match &self.launch {
            Launch::Desktop(app) => return launch_desktop(app, context),
            Launch::Shortcut { kind, target } => (kind, target),
        };
        let mut directory = None;
        let args = match kind.as_str() {
            "flatpak" => vec![
                OsString::from("flatpak"),
                OsString::from("run"),
                target.into(),
            ],
            "command" => glib::shell_parse_argv(target)?,
            _ => {
                let path = Path::new(target);
                if !path.is_file() {
                    return Err("O arquivo do atalho foi movido ou removido.".into());
                }
                directory = path.parent();
                match extension(path).as_str() {
                    "exe" => vec![OsString::from("wine"), target.into()],
                    "desktop" => {
                        return launch_desktop(
                            &gio::DesktopAppInfo::from_filename(path)
                                .ok_or("Não foi possível ler esse arquivo .desktop.")?,
                            context,
                        );
                    }
                    _ => vec![target.into()],
                }
            }
        };
        let launcher = gio::SubprocessLauncher::new(gio::SubprocessFlags::NONE);
        if let Some(directory) = directory {
            launcher.set_cwd(directory);
        }
        launcher.spawn(&args.iter().map(OsString::as_os_str).collect::<Vec<_>>())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn preserves_launcher_preferences_and_ignores_malformed_values() {
        let data = json!({
            "visible_apps": 20,
            "scroll_speed": 45,
            "icon_size": true,
            "opacity": 65,
            "theme_opacity": false,
            "search_on_open": true
        });
        let options = Options::new(&data);
        assert_eq!(options.visible_apps, 9);
        assert_eq!(options.scroll_speed, 0.5);
        assert_eq!(options.icon_size, 36);
        assert_eq!(options.opacity, 65);
        assert!(!options.theme_opacity);
        assert!(options.search_on_open);
    }

    #[test]
    fn searches_portuguese_names_without_accents() {
        assert_eq!(folded("Configurações de Áudio"), "configuracoes de audio");
        assert_eq!(folded("Straße"), "strasse");
    }
}
