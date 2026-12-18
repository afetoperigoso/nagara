use crate::{Paths, Result};
use serde_json::Value;
use std::{
    fs,
    io::{ErrorKind, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::Command,
};
use toml_edit::{DocumentMut, Item, Table};

pub(super) fn command(args: &[&str]) -> Result<String> {
    command_timeout(args, "4s")
}

pub(super) fn command_timeout(args: &[&str], timeout: &str) -> Result<String> {
    let output = Command::new("timeout").arg(timeout).args(args).output()?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let message = [stderr.trim(), stdout.trim()]
            .into_iter()
            .find(|value| !value.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("{} falhou ({})", args[0], output.status));
        return Err(message.into());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

pub(super) fn json(path: &Path) -> Value {
    fs::read(path)
        .ok()
        .and_then(|data| serde_json::from_slice(&data).ok())
        .unwrap_or_default()
}

pub(super) fn atomic(path: &Path, data: &[u8]) -> Result<()> {
    let parent = path.parent().ok_or("Diretório de configuração inválido")?;
    fs::create_dir_all(parent)?;
    let mut staged = tempfile::NamedTempFile::new_in(parent)?;
    staged.write_all(data)?;
    if let Ok(meta) = path.metadata() {
        staged.as_file().set_permissions(meta.permissions())?;
    }
    staged.persist(path)?;
    Ok(())
}

pub(super) fn umbriel(paths: &Paths) -> PathBuf {
    paths.config.join("umbriel/config.toml")
}
pub(super) fn window_config(paths: &Paths) -> toml::Value {
    fs::read_to_string(umbriel(paths))
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or_else(|| toml::Value::Table(Default::default()))
}
pub(super) fn get<'a>(config: &'a toml::Value, path: &[&str]) -> Option<&'a toml::Value> {
    path.iter().try_fold(config, |value, key| value.get(*key))
}

pub(super) fn edit_umbriel(
    paths: &Paths,
    mutate: impl FnOnce(&mut DocumentMut) -> Result<()>,
) -> Result<()> {
    let path = umbriel(paths).canonicalize()?;
    let original = fs::read_to_string(&path)?;
    let mut doc: DocumentMut = original.parse()?;
    mutate(&mut doc)?;
    let text = doc.to_string();
    save_umbriel(&path, &original, &text)
}

pub(super) fn save_umbriel(path: &Path, original: &str, text: &str) -> Result<()> {
    if text == original {
        return Ok(());
    }
    let mut staged = tempfile::NamedTempFile::new_in(path.parent().ok_or("Caminho inválido")?)?;
    staged.write_all(text.as_bytes())?;
    staged
        .as_file()
        .set_permissions(path.metadata()?.permissions())?;
    let candidate = staged.path().to_str().ok_or("Caminho inválido")?;
    command(&["umbriel", "config", "validate", "--json", "-c", candidate]).map_err(|error| {
        if let Ok(report) = serde_json::from_str::<Value>(&error.to_string())
            && let Some(message) = report["diagnostics"][0]["message"].as_str()
        {
            return message.to_owned();
        }
        error.to_string()
    })?;
    if fs::read_to_string(path)? != original {
        return Err("A configuração mudou. Recarregue a seção.".into());
    }
    staged.persist(path)?;
    Ok(())
}

pub(super) fn table<'a>(doc: &'a mut DocumentMut, path: &[&str]) -> Result<&'a mut Table> {
    let mut table = doc.as_table_mut();
    for key in path {
        if !table.contains_key(key) {
            table.insert(key, Item::Table(Table::new()));
        }
        table = table
            .get_mut(key)
            .and_then(Item::as_table_mut)
            .ok_or("Seção inválida no perfil")?;
    }
    Ok(table)
}

pub(super) fn set_umbriel(paths: &Paths, path: &[&str], key: &str, value: Item) -> Result<()> {
    edit_umbriel(paths, |doc| {
        table(doc, path)?.insert(key, value);
        Ok(())
    })
}

pub(super) fn launcher_file(paths: &Paths) -> PathBuf {
    paths.panel().join("launcher.json")
}

pub(super) fn update_launcher(
    paths: &Paths,
    change: impl FnOnce(&mut Value) -> Result<()>,
) -> Result<()> {
    let path = launcher_file(paths);
    let directory = path.parent().ok_or("Caminho inválido")?;
    fs::create_dir_all(directory)?;
    let lock = fs::File::open(directory)?;
    lock.lock()?;
    let mut content = match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes)?,
        Err(error) if error.kind() == ErrorKind::NotFound => serde_json::json!({}),
        Err(error) => return Err(error.into()),
    };
    if !content.is_object() {
        return Err("Configuração do lançador inválida".into());
    }
    change(&mut content)?;
    atomic(
        &path,
        (serde_json::to_string_pretty(&content)? + "\n").as_bytes(),
    )
}

pub(super) fn bar_path(paths: &Paths) -> PathBuf {
    if paths.bar().is_file() {
        paths.bar()
    } else {
        paths.legacy().join("bar.json")
    }
}

pub(super) fn edit_bar(paths: &Paths, change: impl FnOnce(&mut Value) -> Result<()>) -> Result<()> {
    let path = bar_path(paths).canonicalize()?;
    let original = fs::read_to_string(&path)?;
    let mut config: Value = serde_json::from_str(&original)?;
    let before = config.clone();
    change(&mut config)?;
    if before != config {
        if fs::read_to_string(&path)? != original {
            return Err("A configuração da barra mudou. Tente de novo.".into());
        }
        atomic(
            &path,
            (serde_json::to_string_pretty(&config)? + "\n").as_bytes(),
        )?;
        if let Ok(pids) = command(&["pgrep", "-x", "waybar"]) {
            for pid in pids.lines().filter_map(|line| line.parse::<i32>().ok()) {
                let Ok(args) = fs::read(format!("/proc/{pid}/cmdline")) else {
                    continue;
                };
                let args: Vec<_> = args.split(|byte| *byte == 0).collect();
                if args.windows(2).any(|entry| {
                    matches!(entry[0], b"-c" | b"--config")
                        && std::str::from_utf8(entry[1])
                            .ok()
                            .and_then(|name| Path::new(name).canonicalize().ok())
                            .as_ref()
                            == Some(&path)
                }) {
                    unsafe {
                        libc::kill(pid, libc::SIGUSR2);
                    }
                }
            }
        }
    }
    Ok(())
}

const BAR_FIELDS: &[(&str, &str, i32)] = &[
    (
        "opacity",
        r"(?:window#waybar\s*>\s*box|\.modules-left,\s*\.modules-right)\s*\{[^}]*?background\s*:\s*alpha\(@background,\s*(0(?:\.\d+)?|1(?:\.0+)?)\s*\)",
        70,
    ),
    (
        "icons",
        r"#custom-painel, #custom-bandeja, #pulseaudio, #custom-notificacoes\s*\{[^}]*\}\s*#custom-bandeja\s*\{[^}]*\}\s*#custom-painel, #pulseaudio, #custom-notificacoes\s*\{[^}]*?font-size:\s*(\d+)px",
        23,
    ),
    (
        "workspace_radius",
        r"#workspaces button\s*\{[^}]*?border-radius:\s*(\d+)px",
        3,
    ),
];

pub(super) fn bar_style(paths: &Paths, key: &str, save: Option<i32>) -> Result<i32> {
    let (_, pattern, fallback) = BAR_FIELDS
        .iter()
        .find(|entry| entry.0 == key)
        .ok_or("Ajuste inválido")?;
    let path = paths.config.join("waybar/style.css");
    let mut file = match fs::OpenOptions::new()
        .read(true)
        .write(save.is_some())
        .open(path)
    {
        Ok(file) => file,
        Err(_) if save.is_none() => return Ok(*fallback),
        Err(error) => return Err(error.into()),
    };
    if save.is_some() {
        file.lock()?;
    }
    let mut source = String::new();
    file.read_to_string(&mut source)?;
    let regex = regex::Regex::new(pattern)?;
    let Some(value) = regex.captures(&source).and_then(|caps| caps.get(1)) else {
        return if save.is_some() {
            Err("Ajuste não localizado no CSS ativo".into())
        } else {
            Ok(*fallback)
        };
    };
    let current: f64 = value.as_str().parse()?;
    let scale = if key == "opacity" { 100.0 } else { 1.0 };
    if let Some(save) = save {
        let raw = if key == "opacity" {
            format!("{:.2}", f64::from(save) / scale)
        } else {
            save.to_string()
        };
        source.replace_range(value.range(), &raw);
        file.seek(SeekFrom::Start(0))?;
        file.write_all(source.as_bytes())?;
        file.set_len(source.len() as u64)?;
    }
    Ok((current * scale).round() as i32)
}

pub(super) fn mako(paths: &Paths, key: &str, save: Option<&str>, default: &str) -> Result<String> {
    let path = paths.config.join("mako/config");
    let original = match fs::read_to_string(&path) {
        Ok(value) => value,
        Err(_) if save.is_none() => return Ok(default.into()),
        Err(error) => return Err(error.into()),
    };
    let (header, tail) = original
        .split_once("\n[")
        .map(|(head, tail)| (head, format!("\n[{tail}")))
        .unwrap_or((&original, String::new()));
    let field = format!("{key}=");
    let existing = header
        .lines()
        .find_map(|line| line.strip_prefix(&field))
        .unwrap_or(default)
        .trim()
        .to_owned();
    if let Some(save) = save {
        let mut lines = header.lines().map(str::to_owned).collect::<Vec<_>>();
        if let Some(line) = lines.iter_mut().find(|line| line.starts_with(&field)) {
            *line = format!("{field}{save}");
        } else {
            lines.push(format!("{field}{save}"));
        }
        let result = format!("{}\n{tail}", lines.join("\n"));
        if result != original {
            let path = path.canonicalize()?;
            atomic(&path, result.as_bytes())?;
            if let Err(error) = command(&["makoctl", "reload"]) {
                if fs::read_to_string(&path)? == result {
                    atomic(&path, original.as_bytes())?;
                }
                return Err(error);
            }
        }
    }
    Ok(existing)
}
