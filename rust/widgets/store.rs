use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Command,
};

use gtk::glib;
use serde::{Deserialize, Serialize};
use serde_json::Value;

const PREFIX: &str = "local.nagara.AsciiCard.c";
const META: &str = "# widgets: ";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Application {
    pub name: String,
    pub icon: String,
    pub steam: String,
    pub folder: String,
    pub desktop_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub(super) enum WorkspaceId {
    Number(i64),
    Name(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Geometry {
    pub output: String,
    pub workspace: WorkspaceId,
    pub x: i64,
    pub y: i64,
    pub width: i64,
    pub height: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Record {
    pub application: Option<Application>,
    pub geometry: Geometry,
    pub art: Option<String>,
    #[serde(default = "default_ascii", rename = "ascii")]
    pub ascii_enabled: bool,
}

fn default_ascii() -> bool {
    true
}

type Cards = BTreeMap<String, Record>;
pub(super) type Outcome<T> = std::result::Result<T, String>;

#[derive(Clone)]
pub(super) struct Store {
    root: PathBuf,
}

pub(super) fn app_id(card: &str) -> Outcome<String> {
    if card.len() == 24
        && card
            .bytes()
            .all(|ch| matches!(ch, b'0'..=b'9' | b'a'..=b'f'))
    {
        Ok(format!("{PREFIX}{card}"))
    } else {
        Err("Identificador de widget inválido.".into())
    }
}

pub(super) fn random_id() -> Outcome<String> {
    let mut bytes = [0; 12];
    File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(&mut bytes))
        .map_err(message)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

pub(super) fn message(error: impl std::fmt::Display) -> String {
    error.to_string()
}

impl Store {
    pub fn new(config: &Path) -> Self {
        Self {
            root: config.join("nagara-widgets"),
        }
    }

    pub fn saved(&self) -> Outcome<Cards> {
        let text = match fs::read_to_string(self.root.join("widgets.toml")) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Cards::new()),
            Err(error) => return Err(message(error)),
        };
        let Some(value) = text.lines().find_map(|line| line.strip_prefix(META)) else {
            return Ok(Cards::new());
        };
        serde_json::from_str(value).map_err(message)
    }

    pub fn art_path(&self, file: &str) -> Option<PathBuf> {
        let path = Path::new(file);
        (path.file_name().and_then(|name| name.to_str()) == Some(file))
            .then(|| self.root.join("art").join(path))
    }

    pub fn save(
        &self,
        card: &str,
        app: Option<Application>,
        png: Option<&[u8]>,
        geometry: Option<Geometry>,
        ascii_enabled: bool,
    ) -> Outcome<bool> {
        app_id(card)?;
        let keep = app.is_some() || png.is_some();
        fs::create_dir_all(&self.root).map_err(message)?;
        let lock = OpenOptions::new()
            .append(true)
            .create(true)
            .open(self.root.join(".widgets.lock"))
            .map_err(message)?;
        lock.lock().map_err(message)?;
        let mut cards = self.saved()?;
        let before = cards.get(card);
        let old_art = before.and_then(|rec| rec.art.clone());
        if !keep && before.is_none() {
            return Ok(false);
        }
        let mut created = None;
        let mut new_art = None;
        if keep {
            let geometry = geometry
                .or_else(|| before.map(|record| record.geometry.clone()))
                .ok_or("Fixe o widget antes de salvar uma nova arte.")?;
            if let Some(bytes) = png {
                let sha = glib::compute_checksum_for_data(glib::ChecksumType::Sha256, bytes)
                    .ok_or("Não foi possível calcular o identificador da arte.")?;
                let filename = format!("{card}-{}.png", &sha[..20]);
                let path = self.root.join("art").join(&filename);
                if !path.is_file() {
                    fs::create_dir_all(self.root.join("art")).map_err(message)?;
                    atomic(&path, bytes, |_| Ok(()))?;
                    created = Some(path);
                }
                new_art = Some(filename);
            }
            cards.insert(
                card.into(),
                Record {
                    application: app,
                    geometry,
                    art: new_art.clone(),
                    ascii_enabled,
                },
            );
        } else {
            cards.remove(card);
        }

        let result = rules(&cards).and_then(|text| {
            atomic(&self.root.join("widgets.toml"), text.as_bytes(), |path| {
                let status = Command::new("umbriel")
                    .args(["config", "validate", "-c"])
                    .arg(path)
                    .output()
                    .map_err(message)?;
                if status.status.success() {
                    Ok(())
                } else {
                    let error = String::from_utf8_lossy(&status.stderr).trim().to_owned();
                    Err(if error.is_empty() {
                        "Regras do widget inválidas.".into()
                    } else {
                        error
                    })
                }
            })
        });
        if let Err(error) = result {
            if let Some(path) = created {
                let _ = fs::remove_file(path);
            }
            return Err(error);
        }
        if let Some(name) = old_art {
            if Some(&name) != new_art.as_ref() && name.starts_with(&format!("{card}-")) {
                if let Some(path) = self.art_path(&name) {
                    let _ = fs::remove_file(path);
                }
            }
        }
        Ok(keep)
    }
}

fn atomic(path: &Path, bytes: &[u8], verify: impl FnOnce(&Path) -> Outcome<()>) -> Outcome<()> {
    let parent = path.parent().ok_or("Destino inválido.")?;
    let mut file = tempfile::Builder::new()
        .prefix(".nagara-widget-")
        .tempfile_in(parent)
        .map_err(message)?;
    file.write_all(bytes).map_err(message)?;
    file.as_file().sync_all().map_err(message)?;
    verify(file.path())?;
    file.persist(path).map_err(message)?;
    Ok(())
}

fn quoted(value: &str) -> Outcome<String> {
    if value.contains(char::from(0)) {
        return Err("Nome de monitor ou workspace inválido.".into());
    }
    serde_json::to_string(value).map_err(message)
}

fn rules(cards: &Cards) -> Outcome<String> {
    let metadata = serde_json::to_string(cards).map_err(message)?;
    let mut rules = format!(
        "# Widgets ASCII do Nagara. Gerado pelo menu do widget.\n{META}{metadata}\n\n\
         [[window_rule]]\nmatch.app_id = \"^local[.]nagara[.]AsciiCard[.]c[0-9a-f]{{24}}$\"\n\
         default_floating = true\ndefault_floating_size_px = {{ width = 334, height = 214 }}\n\
         opacity = 1.0\nblur = true\ncorner_radius = 7\n"
    );
    for (card, record) in cards {
        let g = &record.geometry;
        let pattern = format!("^{}$", app_id(card)?.replace('.', "[.]"));
        let workspace = match &g.workspace {
            WorkspaceId::Number(n) => n.to_string(),
            WorkspaceId::Name(s) => quoted(s)?,
        };
        rules.push_str(&format!(
            "\n[[window_rule]]\nmatch.app_id = {}\ndefault_output = {}\ndefault_workspace = {workspace}\n\
             default_focused = false\ndefault_floating = true\n\
             default_floating_size_px = {{ width = {}, height = {} }}\n\
             default_position = {{ x = {}, y = {}, anchor = \"top_left\" }}\n",
            quoted(&pattern)?, quoted(&g.output)?, g.width, g.height, g.x, g.y
        ));
    }
    Ok(rules)
}

fn query(command: &str) -> Outcome<Vec<Value>> {
    let process = Command::new("timeout")
        .args(["5s", "umbriel", command, "--json"])
        .output()
        .map_err(message)?;
    if !process.status.success() {
        return Err(format!("O Umbriel não informou {command}."));
    }
    serde_json::from_slice(&process.stdout).map_err(message)
}

pub(super) fn snapshot(card: &str) -> Outcome<Geometry> {
    let identity = app_id(card)?;
    let windows = query("windows")?;
    let window = windows
        .iter()
        .find(|item| {
            item["app_id"].as_str() == Some(&identity)
                && item["floating"].as_bool() == Some(true)
                && item["fullscreen"].as_bool() != Some(true)
                && item["maximized"].as_bool() != Some(true)
        })
        .ok_or("Deixe o widget em uma janela flutuante antes de fixar.")?;
    let outputs = query("outputs")?;
    let output = outputs
        .iter()
        .find(|item| item["name"] == window["output"] && item["enabled"].as_bool() == Some(true))
        .ok_or("Não encontrei o monitor do widget.")?;
    let workspaces = query("workspaces")?;
    let workspace = workspaces
        .iter()
        .find(|item| item["id"] == window["workspace"])
        .ok_or("Não encontrei o workspace do widget.")?;
    let workspace_value = if workspace["named"].as_bool() == Some(true) {
        &workspace["name"]
    } else {
        &workspace["index"]
    };
    let get_int = |object: &Value, field: &str| {
        object[field]
            .as_i64()
            .ok_or_else(|| format!("O Umbriel não informou a posição {field}."))
    };
    Ok(Geometry {
        output: output["name"].as_str().ok_or("Monitor sem nome.")?.into(),
        workspace: serde_json::from_value(workspace_value.clone()).map_err(message)?,
        x: get_int(window, "x")? - get_int(&output["position"], "x")?,
        y: get_int(window, "y")? - get_int(&output["position"], "y")?,
        width: get_int(window, "w")?,
        height: get_int(window, "h")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_existing_python_widget_format_and_preserves_toml_types() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(temp.path());
        fs::create_dir(&store.root).unwrap();
        let card = "123456abcdef123456abcdef";
        let initial = "# widgets: {\"123456abcdef123456abcdef\": {\"application\": {\"name\":\"Jogo\"}, \"geometry\": {\"output\":\"HDMI-A-1\",\"workspace\":3,\"x\":-8,\"y\":14,\"width\":334,\"height\":214}, \"art\":\"teste.png\"}}\n";
        fs::write(store.root.join("widgets.toml"), initial).unwrap();
        let records = store.saved().unwrap();
        assert!(records[card].ascii_enabled);
        assert_eq!(records[card].geometry.workspace, WorkspaceId::Number(3));
        let output = rules(&records).unwrap();
        let table: toml::Table = output.parse().unwrap();
        let rule = &table["window_rule"].as_array().unwrap()[1];
        assert_eq!(rule["default_workspace"].as_integer(), Some(3));
        assert_eq!(rule["default_position"]["x"].as_integer(), Some(-8));
        assert!(store.art_path("../teste.png").is_none());
    }
}
