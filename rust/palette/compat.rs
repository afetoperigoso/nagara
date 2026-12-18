use super::{Palette, blend, hex, hsv, rgb_to_hsv};
use crate::{Paths, Result, install, xdg};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

pub(super) fn write(
    palette: &Palette,
    paths: &Paths,
    wallpaper: &Path,
    hue: f64,
    live: bool,
) -> Result<()> {
    let [bg, fg, accent, _] = palette.colors;
    let surface = hex(blend(bg, fg, 0.09));
    let raised = hex(blend(bg, fg, 0.14));
    let color_bg = hex(bg);
    let color_fg = hex(fg);
    let color_accent = hex(accent);
    let selection = hex(palette.selection);
    let dim = hex(palette.dim);
    let variables = [
        ("theme_bg_color", &surface),
        ("theme_base_color", &color_bg),
        ("theme_fg_color", &color_fg),
        ("theme_text_color", &color_fg),
        ("theme_selected_bg_color", &color_accent),
        ("theme_selected_fg_color", &color_bg),
        ("accent_color", &color_accent),
        ("accent_bg_color", &color_accent),
        ("accent_fg_color", &color_bg),
        ("window_bg_color", &surface),
        ("window_fg_color", &color_fg),
        ("view_bg_color", &color_bg),
        ("view_fg_color", &color_fg),
        ("headerbar_bg_color", &raised),
        ("headerbar_fg_color", &color_fg),
        ("popover_bg_color", &raised),
        ("popover_fg_color", &color_fg),
        ("card_bg_color", &raised),
        ("card_fg_color", &color_fg),
        ("sidebar_bg_color", &surface),
        ("sidebar_fg_color", &color_fg),
        ("dialog_bg_color", &surface),
        ("dialog_fg_color", &color_fg),
    ];
    let definitions = variables
        .iter()
        .map(|(key, color)| format!("@define-color {key} {color};\n"))
        .collect::<String>();
    update_existing(&paths.config.join("gtk-3.0/nagara.css"), &definitions)?;
    let custom_properties = variables
        .iter()
        .filter(|(key, _)| !key.starts_with("theme_"))
        .map(|(key, color)| format!("  --{}: {color};\n", key.replace('_', "-")))
        .collect::<String>();
    update_existing(
        &paths.config.join("gtk-4.0/nagara.css"),
        &format!("{definitions}:root {{\n{custom_properties}}}\n"),
    )?;

    let shift = (hue - 0.07) * 0.055;
    let colors = [
        blend(bg, fg, 0.12),
        hsv(0.99 + shift, 0.65, 0.94),
        hsv(0.33 + shift, 0.57, 0.88),
        hsv(0.13 + shift, 0.62, 0.96),
        hsv(0.60 + shift, 0.58, 1.0),
        hsv(0.80 + shift, 0.55, 0.97),
        hsv(0.49 + shift, 0.60, 0.92),
        fg,
        palette.dim,
        palette.warning,
        hsv(0.33 + shift, 0.43, 1.0),
        hsv(0.13 + shift, 0.45, 1.0),
        hsv(0.60 + shift, 0.43, 1.0),
        hsv(0.80 + shift, 0.40, 1.0),
        hsv(0.49 + shift, 0.42, 1.0),
        [255; 3],
    ];
    let mut kitty = format!(
        "background {color_bg}\nforeground {color_fg}\ncursor {color_accent}\nselection_background {selection}\nselection_foreground {color_fg}\n"
    );
    for (idx, color) in colors.into_iter().enumerate() {
        kitty.push_str(&format!("color{idx} {}\n", hex(color)));
    }
    if update_existing(&paths.config.join("kitty/colors.conf"), &kitty)? && live {
        let _ = Command::new("pkill")
            .args([
                "-USR1",
                "-u",
                &unsafe { libc::getuid() }.to_string(),
                "-x",
                "kitty",
            ])
            .status();
    }

    let color = |sample| hex(sample).trim_start_matches('#').to_owned();
    let bg = color(bg);
    let fg = color(fg);
    let accent_code = color(accent);
    let dim_code = color(palette.dim);
    let selection_code = color(palette.selection);
    let border = color(palette.panel_border);
    let alpha = super::byte(palette.opacity);
    let fuzzel = paths.config.join("fuzzel/fuzzel.ini");
    let fuzzel = update_entries(
        &fuzzel,
        Some("colors"),
        &[
            ("background", &format!("{bg}{alpha:02x}")),
            ("text", &format!("{fg}ff")),
            ("prompt", &format!("{dim_code}ff")),
            ("input", &format!("{fg}ff")),
            ("match", &format!("{accent_code}ff")),
            ("selection", &format!("{selection_code}ff")),
            ("selection-text", &format!("{fg}ff")),
            ("border", &format!("{border}ff")),
        ],
    );
    fuzzel?;
    update_entries(
        &paths.config.join("swaylock/config"),
        None,
        &[
            ("image", &wallpaper.to_string_lossy()),
            ("color", &bg),
            ("inside-color", &bg),
            ("ring-color", &accent_code),
            ("key-hl-color", &accent_code),
            ("separator-color", &bg),
            ("text-color", &fg),
        ],
    )?;
    let prompt = paths.config.join("oh-my-posh/config.omp.json");
    if let Ok(source) = fs::read_to_string(&prompt) {
        if let Ok(mut value) = serde_json::from_str::<Value>(&source) {
            if let Some(blocks) = value.get_mut("blocks").and_then(Value::as_array_mut) {
                for segment in blocks
                    .iter_mut()
                    .filter_map(|block| block.get_mut("segments").and_then(Value::as_array_mut))
                    .flatten()
                {
                    match (segment["type"].as_str(), segment["style"].as_str()) {
                        (Some("session"), Some("diamond")) => {
                            segment["foreground"] = json!(color_bg);
                            segment["background"] = json!(color_accent);
                        }
                        (Some("path"), Some("powerline")) => {
                            segment["foreground"] = json!(color_fg);
                            segment["background"] = json!(selection);
                        }
                        _ => (),
                    }
                }
                update_existing(&prompt, &(serde_json::to_string_pretty(&value)? + "\n"))?;
            }
        }
    }
    let fastfetch = paths.config.join("fastfetch/config.jsonc");
    if let Ok(source) = fs::read_to_string(&fastfetch) {
        if let Ok(mut value) = serde_json::from_str::<Value>(&source) {
            if let Some(display) = value.get_mut("display").and_then(Value::as_object_mut) {
                display.insert(
                    "color".into(),
                    json!({"keys":color_accent,"title":color_accent,"separator":dim}),
                );
                update_existing(&fastfetch, &(serde_json::to_string_pretty(&value)? + "\n"))?;
            }
        }
    }
    if live {
        if let Err(error) = folder_icons(paths, palette.colors[2]) {
            eprintln!("Nagara ícones: {error}");
        }
    }
    Ok(())
}

fn update_existing(path: &Path, content: &str) -> Result<bool> {
    if !path.is_file() {
        return Ok(false);
    }
    install::write_text_if_changed(path, content)
}

fn update_entries(path: &Path, section: Option<&str>, changes: &[(&str, &str)]) -> Result<()> {
    let Ok(source) = fs::read_to_string(path) else {
        return Ok(());
    };
    let mut active = section.is_none();
    let mut output = String::with_capacity(source.len());
    for line in source.split_inclusive('\n') {
        let trimmed = line.trim();
        if let Some(title) = trimmed
            .strip_prefix('[')
            .and_then(|title| title.strip_suffix(']'))
        {
            active = Some(title) == section;
        }
        let change = active
            .then(|| {
                line.split_once('=').and_then(|(key, _)| {
                    changes
                        .iter()
                        .find(|(name, _)| key.trim() == *name)
                        .map(|(_, value)| (key, *value))
                })
            })
            .flatten();
        match change {
            Some((key, value)) => {
                output.push_str(&format!("{key}={value}"));
                if line.ends_with('\n') {
                    output.push('\n');
                }
            }
            None => output.push_str(line),
        }
    }
    install::write_text_if_changed(path, &output)?;
    Ok(())
}

fn folder_icons(paths: &Paths, accent: super::Color) -> Result<()> {
    let current = Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "icon-theme"])
        .output()?;
    if !current.status.success() {
        return Ok(());
    }
    let current = String::from_utf8(current.stdout)?;
    let current = current.trim().trim_matches('\'');
    let alternate = match current {
        "Nagara-Folders" => "Nagara-Folders-Alt",
        "Nagara-Folders-Alt" => "Nagara-Folders",
        _ => return Ok(()),
    };
    let data = xdg("XDG_DATA_HOME", paths.home.join(".local/share")).join("icons");
    let base = Path::new("/usr/share/icons/Adwaita/scalable");
    let (h, s, v) = rgb_to_hsv(accent);
    let lightness = v * (1.0 - s / 2.0);
    let low = v * (1.0 - s);
    let saturation = if lightness <= 0.0 || lightness >= 1.0 {
        0.0
    } else {
        (v - low) / (1.0 - (2.0 * lightness - 1.0).abs())
    };
    let shades = [
        ("#438de6", -0.18),
        ("#62a0ea", -0.08),
        ("#a4caee", 0.08),
        ("#afd4ff", 0.26),
        ("#c0d5ea", 0.19),
    ]
    .map(|(original, offset)| {
        let light = (lightness + offset).clamp(0.18, 0.94);
        let value = light + saturation * light.min(1.0 - light);
        let sat = if value == 0.0 {
            0.0
        } else {
            2.0 * (1.0 - light / value)
        };
        (original, hex(hsv(h, sat, value)))
    });
    let mut filenames: Vec<_> = fs::read_dir(base.join("places"))?
        .filter_map(|entry| {
            let name = entry.ok()?.file_name();
            let name = name.to_str()?;
            (name.starts_with("folder") && name.ends_with(".svg")).then(|| format!("places/{name}"))
        })
        .collect();
    filenames.extend(
        [
            "places/user-home.svg",
            "places/user-desktop.svg",
            "mimetypes/inode-directory.svg",
        ]
        .map(ToOwned::to_owned),
    );
    let mut updated = false;
    let mut icons = Vec::new();
    for name in filenames {
        let Ok(mut svg) = fs::read_to_string(base.join(&name)) else {
            continue;
        };
        for (from, to) in &shades {
            svg = svg.replace(from, to);
        }
        if fs::read_to_string(data.join(current).join("scalable").join(&name))
            .ok()
            .as_deref()
            != Some(&svg)
        {
            updated = true;
        }
        icons.push((name, svg));
    }
    if updated {
        let path = data.join(alternate);
        for (name, svg) in icons {
            install::write_text_if_changed(&path.join("scalable").join(name), &svg)?;
        }
        install::write_text_if_changed(
            &path.join("index.theme"),
            "[Icon Theme]\nName=Nagara Folders\nInherits=Adwaita\nDirectories=scalable/places,scalable/mimetypes\n\n[scalable/places]\nSize=48\nMinSize=8\nMaxSize=512\nType=Scalable\nContext=Places\n\n[scalable/mimetypes]\nSize=48\nMinSize=8\nMaxSize=512\nType=Scalable\nContext=MimeTypes\n",
        )?;
        let _ = Command::new("gsettings")
            .args([
                "set",
                "org.gnome.desktop.interface",
                "icon-theme",
                alternate,
            ])
            .status();
    }
    Ok(())
}
