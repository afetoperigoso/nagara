use crate::{Paths, Result, xdg};
use gtk::glib;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs::{self, DirBuilder, File},
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
};

type Manifest = BTreeMap<PathBuf, String>;
type Profile = BTreeMap<PathBuf, Item>;

struct Item {
    data: Vec<u8>,
    mode: u32,
}

struct Change<'a> {
    path: &'a Path,
    item: &'a Item,
    original: Option<Item>,
}

pub fn run(paths: &Paths, adopt: bool) -> Result<i32> {
    if adopt && !paths.legacy().join("bar.json").is_file() {
        return Err("O perfil Nagara existente não foi encontrado.".into());
    }
    let state = paths.state.join("nagara-shell");
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&state)?;
    let lock = File::options()
        .create(true)
        .append(true)
        .open(state.join("install.lock"))?;
    lock.lock()?;

    let packaged = paths.root == Path::new("/usr/share/nagara");
    let cli = if packaged {
        PathBuf::from("/usr/bin/nagara")
    } else {
        xdg("NAGARA_BIN_DIR", paths.home.join(".local/bin")).join("nagara")
    };
    let mut items = render(paths, &cli, adopt)?;
    if !packaged {
        let wrapper = format!(
            "#!/bin/sh\nexec {} \"$@\"\n",
            quote(path_text(&paths.root.join("nagara"))?)
        );
        items.insert(cli.clone(), Item::text(wrapper, 0o755));
    }
    if !adopt {
        let data = xdg("XDG_DATA_HOME", paths.home.join(".local/share"));
        let command = json_string(&path_text(&cli)?.replace('%', "%%"));
        let desktop = format!(
            "[Desktop Entry]\nType=Application\nName=Configurações do Nagara\nExec={command} settings\nIcon=preferences-system\nCategories=Settings;DesktopSettings;\n"
        );
        items.insert(
            data.join("applications/local.nagara.Settings.desktop"),
            Item::text(desktop, 0o644),
        );
        for relative in [
            "umbriel/nagara-colors.toml",
            "nagara-widgets/widgets.toml",
            "mako/nagara-colors",
            "waybar/colors.css",
        ] {
            let path = paths.config.join(relative);
            if !path.try_exists()? {
                items.insert(
                    path,
                    Item {
                        data: fs::read(paths.root.join("defaults").join(relative))?,
                        mode: 0o644,
                    },
                );
            }
        }
    }
    let mut migrated = Manifest::new();
    if adopt && !paths.bar().is_file() {
        migrate_legacy_links(paths, &cli, &mut items, &mut migrated)?;
    }
    let changed = activate(
        paths,
        &state.join("manifest.json"),
        &items,
        adopt,
        &migrated,
    )?;
    if changed != 0 {
        println!("Arquivos atualizados: {changed}.");
    }
    Ok(0)
}

fn migrate_legacy_links(
    paths: &Paths,
    cli: &Path,
    profile: &mut Profile,
    expected: &mut Manifest,
) -> Result<()> {
    let old = paths.home.join(".local/bin/eos-theme");
    let old = path_text(&old)?;
    let cli = path_text(cli)?;
    let config = paths.config.join("umbriel/config.toml");
    let destination = if config.is_symlink() {
        let target = config.canonicalize()?;
        let expected = paths.legacy().join("config.toml").canonicalize().ok();
        (expected.as_ref() == Some(&target)).then_some(target)
    } else {
        Some(config)
    };
    if let Some(config) = destination
        && let Some(current) = original(&config)?
    {
        let source = std::str::from_utf8(&current.data)?;
        if source.contains(old) {
            let mut document = source.parse::<toml_edit::DocumentMut>()?;
            let mut changed = false;
            if let Some(bindings) = document
                .get_mut("keybinds")
                .and_then(toml_edit::Item::as_table_like_mut)
            {
                for (key, action) in [("Mod+W", "wallpaper"), ("Mod+Shift+W", "choose")] {
                    if let Some(item) = bindings.get_mut(key) {
                        let value = match item.as_value_mut() {
                            Some(value @ toml_edit::Value::String(_)) => Some(value),
                            Some(toml_edit::Value::InlineTable(table)) => table.get_mut("action"),
                            _ => None,
                        };
                        if let Some(value) = value {
                            let old_action = format!("spawn {} {action}", quote(old));
                            if value.as_str() == Some(&old_action) {
                                let decor = value.decor().clone();
                                *value = format!("spawn {} theme {action}", quote(cli)).into();
                                *value.decor_mut() = decor;
                                changed = true;
                            }
                        }
                    }
                }
            }
            if changed {
                expected.insert(config.clone(), hash(&current.data));
                profile.insert(config, Item::text(document.to_string(), current.mode));
            }
        }
    }
    let service = paths.config.join("systemd/user/nagara-wallpaper.service");
    if let Some(current) = original(&service)? {
        let source = std::str::from_utf8(&current.data)?;
        let config = source
            .split_inclusive('\n')
            .map(|line| {
                let command = line.trim_end_matches(['\r', '\n']);
                if command == "ExecStartPost=%h/.local/bin/eos-theme background"
                    || command == format!("ExecStartPost={old} background")
                {
                    format!(
                        "ExecStartPost={} theme background{}",
                        json_string(cli),
                        &line[command.len()..]
                    )
                } else {
                    line.into()
                }
            })
            .collect::<String>();
        if config != source {
            expected.insert(service.clone(), hash(&current.data));
            profile.insert(service, Item::text(config, current.mode));
        }
    }
    Ok(())
}

impl Item {
    fn text(data: String, mode: u32) -> Self {
        Self {
            data: data.into_bytes(),
            mode,
        }
    }
}

fn path_text(path: &Path) -> Result<&str> {
    path.to_str()
        .ok_or_else(|| format!("Caminho sem codificação UTF-8: {}", path.display()).into())
}

fn json_string(text: &str) -> String {
    Value::String(text.into()).to_string()
}

fn quote(text: &str) -> String {
    if !text.is_empty()
        && text
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || b"_@%+=:,./-".contains(&ch))
    {
        text.into()
    } else {
        format!("'{}'", text.replace('\'', "'\"'\"'"))
    }
}

fn files(root: &Path, results: &mut Vec<PathBuf>) -> io::Result<()> {
    for item in fs::read_dir(root)? {
        let item = item?;
        let path = item.path();
        if item.file_type()?.is_dir() {
            if item.file_name() != "__pycache__" {
                files(&path, results)?;
            }
        } else if path.is_file() && path.extension().is_none_or(|ext| ext != "c") {
            results.push(path);
        }
    }
    Ok(())
}

fn render(paths: &Paths, cli: &Path, adopt: bool) -> Result<Profile> {
    let config = path_text(&paths.config)?;
    let command = quote(path_text(cli)?);
    let joined = |relative: &str| -> Result<String> {
        Ok(json_string(path_text(&paths.config.join(relative))?))
    };
    let mut replacements = vec![
        ("@CONFIG@".into(), config.into()),
        ("@COMMAND@".into(), command.clone()),
        (
            "@SESSION@".into(),
            json_string(&format!("{command} session")),
        ),
        ("@COLORS@".into(), joined("umbriel/nagara-colors.toml")?),
        ("@WIDGETS@".into(), joined("nagara-widgets/widgets.toml")?),
        (
            "@ANIMATION@".into(),
            joined("umbriel/notification-slide/effect.toml")?,
        ),
        (
            "@WALLPAPER@".into(),
            json_string(&format!("spawn {command} theme wallpaper")),
        ),
    ];
    for action in ["launcher", "panel", "settings", "clipboard"] {
        replacements.push((
            format!("@{}@", action.to_ascii_uppercase()),
            json_string(&format!("spawn {command} {action}")),
        ));
    }
    let payload = paths.root.join("payload");
    let mut source_files = Vec::new();
    if adopt {
        for component in ["nagara-panel", "nagara-widgets"] {
            files(&payload.join(component), &mut source_files)?;
        }
    } else {
        files(&payload, &mut source_files)?;
    }
    let mut profile = BTreeMap::new();
    for source in source_files {
        let relative = source.strip_prefix(&payload)?;
        let mut data = fs::read_to_string(&source)?;
        if relative == Path::new("waybar/nagara.json") {
            let mut bar = serde_json::from_str::<Value>(&data)?;
            bar["clock"]["on-click"] = format!("{command} panel").into();
            bar["custom/notificacoes"]["on-click"] = format!("{command} notifications").into();
            for key in ["cffi/borda", "cffi/minimizadas"] {
                let module_path = bar[key]["module_path"]
                    .as_str()
                    .ok_or("Módulo ausente da configuração da Waybar")?;
                bar[key]["module_path"] = module_path.replace("@CONFIG@", config).into();
            }
            data = serde_json::to_string_pretty(&bar)? + "\n";
        } else {
            for (token, value) in &replacements {
                data = data.replace(token, value);
            }
        }
        profile.insert(paths.config.join(relative), Item::text(data, 0o644));
    }
    if !adopt {
        for name in ["borda.so.1", "minimizadas.so.2"] {
            profile.insert(
                paths.config.join("waybar").join(name),
                Item {
                    data: fs::read(paths.root.join("build").join(name))?,
                    mode: 0o755,
                },
            );
        }
    }
    Ok(profile)
}

fn hash(data: &[u8]) -> String {
    glib::compute_checksum_for_data(glib::ChecksumType::Sha256, data)
        .expect("SHA-256 disponível")
        .to_string()
}

fn atomic_write(path: &Path, item: &Item) -> io::Result<()> {
    let parent = path.parent().expect("destino com diretório");
    fs::create_dir_all(parent)?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(&item.data)?;
    temp.as_file()
        .set_permissions(fs::Permissions::from_mode(item.mode))?;
    temp.as_file().sync_all()?;
    temp.persist(path)?;
    Ok(())
}

fn original(path: &Path) -> Result<Option<Item>> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Ok(Some(Item {
            data: fs::read(path)?,
            mode: meta.permissions().mode() & 0o777,
        })),
        Ok(_) => Err(format!("Destino fora do perfil gerenciado: {}", path.display()).into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn activate(
    paths: &Paths,
    manifest_path: &Path,
    profile: &Profile,
    adopt: bool,
    expected: &Manifest,
) -> Result<usize> {
    let mut manifest: Manifest = match original(manifest_path)? {
        Some(item) => serde_json::from_slice(&item.data)?,
        None => Manifest::new(),
    };
    let components = [paths.panel(), paths.config.join("nagara-widgets")];
    let mut changes = Vec::new();
    for (path, item) in profile {
        let old = original(path)?;
        if expected
            .get(path)
            .is_some_and(|digest| old.as_ref().is_none_or(|item| &hash(&item.data) != digest))
        {
            return Err(
                format!("A configuração mudou durante a adoção: {}", path.display()).into(),
            );
        }
        if let Some(existing) = &old {
            if existing.data == item.data {
                continue;
            }
            let first_adoption = adopt
                && path
                    .parent()
                    .is_some_and(|parent| components.iter().any(|component| component == parent))
                && !manifest.contains_key(path);
            if !first_adoption
                && !expected.contains_key(path)
                && manifest.get(path) != Some(&hash(&existing.data))
            {
                return Err(format!("Conflito com configuração local: {}", path.display()).into());
            }
        }
        changes.push(Change {
            path,
            item,
            original: old,
        });
    }
    if changes.is_empty() {
        return Ok(0);
    }

    manifest.extend(
        profile
            .iter()
            .filter(|(path, _)| !expected.contains_key(*path))
            .map(|(path, item)| (path.clone(), hash(&item.data))),
    );
    let manifest_item = Item::text(serde_json::to_string_pretty(&manifest)? + "\n", 0o600);
    let mut applied = Vec::new();
    let result = (|| -> io::Result<()> {
        for change in &changes {
            atomic_write(change.path, change.item)?;
            applied.push(change);
        }
        atomic_write(manifest_path, &manifest_item)
    })();
    if let Err(error) = result {
        let mut failures = Vec::new();
        for change in applied.into_iter().rev() {
            let undo = match &change.original {
                Some(item) => atomic_write(change.path, item),
                None => fs::remove_file(change.path),
            };
            if let Err(error) = undo {
                failures.push(format!("{}: {error}", change.path.display()));
            }
        }
        if !failures.is_empty() {
            return Err(format!("{error}. Falha ao desfazer: {}", failures.join(", ")).into());
        }
        return Err(error.into());
    }
    Ok(changes.len())
}

pub(crate) fn write_text_if_changed(path: &Path, data: &str) -> Result<bool> {
    let existing = original(path)?;
    if existing
        .as_ref()
        .is_some_and(|item| item.data == data.as_bytes())
    {
        return Ok(false);
    }
    let mode = existing.map_or(0o600, |item| item.mode);
    atomic_write(path, &Item::text(data.to_owned(), mode))?;
    Ok(true)
}
