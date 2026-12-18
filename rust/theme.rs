use crate::{Paths, Result};
use gtk::{CssProvider, gdk, prelude::*};
use std::{fs, path::Path};

fn read(path: &Path) -> toml::Table {
    fs::read_to_string(path)
        .ok()
        .and_then(|data| data.parse().ok())
        .unwrap_or_default()
}

pub fn provider(
    paths: &Paths,
    css: &str,
    selectors: &str,
    opacity: Option<i32>,
) -> Result<CssProvider> {
    let palette = read(&paths.state.join("endeavouros/current/colors.toml"));
    let color = |key: &str, fallback: &str| {
        palette
            .get(key)
            .and_then(toml::Value::as_str)
            .and_then(|value| gdk::RGBA::parse(value).ok())
            .map(|value| value.to_string())
            .unwrap_or_else(|| fallback.into())
    };
    let alpha = opacity
        .map(|percent| f64::from(percent) / 100.0)
        .or_else(|| {
            palette
                .get("panel_opacity")
                .and_then(|value| value.as_float().or_else(|| value.as_str()?.parse().ok()))
        })
        .filter(|value| value.is_finite())
        .unwrap_or(0.83)
        .clamp(0.0, 1.0);
    let border = read(&paths.config.join("umbriel/nagara-colors.toml"));
    let border = border
        .get("colors")
        .and_then(|entry| entry.get("border"))
        .and_then(|entry| entry.get("focused"))
        .and_then(toml::Value::as_str)
        .and_then(|value| {
            let hex = value.strip_prefix('#')?;
            if !hex.is_ascii() || !matches!(hex.len(), 6 | 8) {
                return None;
            }
            let channel = |idx| u8::from_str_radix(&hex[idx..idx + 2], 16).ok();
            let alpha = if hex.len() == 8 {
                f64::from(channel(6)?) / 255.0
            } else {
                1.0
            };
            Some(format!(
                "rgba({}, {}, {}, {alpha:.6})",
                channel(0)?,
                channel(2)?,
                channel(4)?
            ))
        })
        .unwrap_or_else(|| "alpha(@panel_accent, 0.27)".into());
    let config = read(&paths.config.join("umbriel/config.toml"));
    let geometry = |key, default, max| {
        config
            .get("appearance")
            .and_then(|entry| entry.get(key))
            .and_then(toml::Value::as_integer)
            .unwrap_or(default)
            .clamp(0, max)
    };
    let radius = geometry("corner_radius", 8, 24);
    let width = geometry("border_width", 1, 6);
    let bg = color("background", "#141719");
    let fg = color("foreground", "#e8ebef");
    let accent = color("accent", "#88b9d1");
    let secondary = color("secondary", "#e3b99e");
    let edge = color("panel_border", "#3b454c");
    let controls = fs::read_to_string(paths.panel().join("controls.css"))?;
    let stylesheet = fs::read_to_string(paths.panel().join(css))?;
    let css = format!(
        "
@define-color panel_bg {bg};
@define-color panel_fg {fg};
@define-color panel_accent {accent};
@define-color panel_secondary {secondary};
@define-color panel_edge {edge};
@define-color panel_window_border {border};
@define-color panel_glass alpha(@panel_bg, {alpha:.6});
@define-color panel_surface alpha(@panel_fg, 0.055);
@define-color panel_control alpha(@panel_fg, 0.075);
@define-color panel_divider alpha(@panel_fg, 0.12);
@define-color panel_hover alpha(@panel_accent, 0.18);
@define-color panel_selection mix(@panel_bg, @panel_accent, 0.28);
{controls}
{stylesheet}
{selectors} {{ border-width: {width}px; border-radius: {radius}px; }}"
    );
    let provider = CssProvider::new();
    provider.load_from_data(css.as_bytes())?;
    Ok(provider)
}
