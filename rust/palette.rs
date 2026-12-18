mod compat;

use crate::{Paths, Result, gallery, install, xdg};
use image::{ImageReader, Rgb, RgbImage, imageops::FilterType};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::Duration,
};

const PRESETS: [(&str, &str, &str); 9] = [
    ("nagara", "Do wallpaper", "Cor dominante"),
    ("mist", "Névoa", "Suave e dessaturada"),
    ("ink", "Tinta", "Escuro e saturado"),
    ("bicolor", "Duas cores", "Segundo tom em destaque"),
    ("analog", "Matizes", "Tons vizinhos"),
    ("contrast", "Contraste", "Acentos complementares"),
    ("monochrome", "Monocromática", "Um tom, várias intensidades"),
    ("matte-black", "Preto fosco", "Paleta fixa"),
    ("tokyo-night", "Tokyo Night", "Paleta fixa"),
];

type Color = [u8; 3];

struct Sample {
    count: u32,
    color: Color,
}

struct Palette {
    colors: [Color; 4],
    selection: Color,
    dim: Color,
    panel_accent: Color,
    panel_border: Color,
    warning: Color,
    focused: String,
    idle: String,
    opacity: f64,
}

struct Options {
    action: String,
    home: Option<PathBuf>,
    preset: Option<String>,
}

fn options(args: &[OsString]) -> Result<Options> {
    let mut action = None;
    let mut home = None;
    let mut preset = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--home") => home = Some(args.next().ok_or("--home exige um caminho")?.into()),
            Some("--preset") => {
                let name = args
                    .next()
                    .and_then(|arg| arg.to_str())
                    .ok_or("--preset exige um nome")?;
                if !PRESETS.iter().any(|preset| preset.0 == name) && name != "manuscrito" {
                    return Err(format!("Paleta desconhecida: {name}").into());
                }
                preset = Some(name.into());
            }
            Some(
                arg @ ("render" | "refresh" | "choose" | "wallpaper" | "background" | "palettes"
                | "bar" | "--help" | "-h"),
            ) if action.is_none() => action = Some(arg.to_owned()),
            _ => return Err(format!("Argumento de tema desconhecido: {arg:?}").into()),
        }
    }
    Ok(Options {
        action: action.unwrap_or_else(|| "refresh".into()),
        home,
        preset,
    })
}

pub fn run(paths: &Paths, args: &[OsString]) -> Result<i32> {
    let options = options(args)?;
    if matches!(options.action.as_str(), "--help" | "-h") {
        println!(
            "Uso: nagara theme [render|refresh|choose|wallpaper|background|palettes|bar] [--preset NOME] [--home CAMINHO]"
        );
        return Ok(0);
    }
    let alternate;
    let paths = if let Some(home) = options.home {
        alternate = Paths {
            config: xdg("XDG_CONFIG_HOME", home.join(".config")),
            state: xdg("XDG_STATE_HOME", home.join(".local/state")),
            root: paths.root.clone(),
            home,
        };
        &alternate
    } else {
        paths
    };
    let state_dir = paths.state.join("endeavouros");
    fs::create_dir_all(&state_dir)?;
    let document = state_dir.join("settings.json");
    let default = state_dir.join("default-wallpaper.png");
    let load_state = || -> Result<Value> {
        match fs::read(&document) {
            Ok(data) => {
                let state: Value = serde_json::from_slice(&data)?;
                if state.is_object() {
                    Ok(state)
                } else {
                    Err("Estado da paleta inválido".into())
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                Ok(json!({"theme": "nagara"}))
            }
            Err(err) => Err(err.into()),
        }
    };
    let mut state = load_state()?;
    let needs_default = |state: &Value| {
        state["wallpaper"]
            .as_str()
            .is_none_or(|path| !Path::new(path).is_file())
    };
    if needs_default(&state) && !default.is_file() {
        let temporary = tempfile::Builder::new()
            .prefix(".wallpaper-")
            .suffix(".png")
            .tempfile_in(&state_dir)?;
        RgbImage::from_pixel(1920, 1080, Rgb([34, 52, 72]))
            .save_with_format(temporary.path(), image::ImageFormat::Png)?;
        temporary.persist(&default)?;
    }

    let mut picked = None;
    let choice = match options.action.as_str() {
        "choose" => {
            let Some(choice) = choose_preset()? else {
                return Ok(0);
            };
            Some(choice)
        }
        "wallpaper" => {
            let root = xdg("NAGARA_WALLPAPERS", paths.home.join("Pictures/Wallpapers"));
            fs::create_dir_all(&root)?;
            let current = state["wallpaper"]
                .as_str()
                .map(PathBuf::from)
                .unwrap_or_else(|| default.clone());
            let Some(image) = gallery::choose(paths, &root, &current)? else {
                return Ok(0);
            };
            let real = image.canonicalize()?;
            if !real.starts_with(root.canonicalize()?) || !real.is_file() {
                return Err("Seleção inválida".into());
            }
            if options.preset.is_none() && current.canonicalize().ok().as_ref() == Some(&real) {
                return Ok(0);
            }
            picked = Some(real);
            None
        }
        _ => None,
    };

    let lock = fs::File::options()
        .create(true)
        .append(true)
        .open(state_dir.join("palette.lock"))?;
    lock.lock()?;
    state = load_state()?;
    let previous = state.clone();
    if let Some(image) = picked.as_ref() {
        state["wallpaper"] = image
            .to_str()
            .ok_or("Caminho do wallpaper inválido")?
            .into();
    } else if needs_default(&state) {
        state["wallpaper"] = default
            .to_str()
            .ok_or("Caminho do wallpaper inválido")?
            .into();
    }
    if let Some(name) = options.preset.or(choice) {
        state["theme"] = name.into();
    }
    let name = state["theme"].as_str().unwrap_or("nagara");
    let wallpaper = Path::new(
        state["wallpaper"]
            .as_str()
            .ok_or("Wallpaper indisponível")?,
    );
    let restore_palette = if options.action == "background" {
        for _ in 0..60 {
            if Command::new("awww")
                .arg("query")
                .output()
                .is_ok_and(|result| result.status.success() && !result.stdout.is_empty())
            {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        set_background(wallpaper, "none")?;
        // Restore the Waybar contrast without rewriting an existing desktop palette.
        state == previous
            && state_dir.join("current/colors.toml").is_file()
            && [
                "mako/nagara-colors",
                "umbriel/nagara-colors.toml",
            ]
            .iter()
            .all(|relative| paths.config.join(relative).is_file())
    } else {
        false
    };
    let (samples, light_bar) = samples(wallpaper)?;
    let (dominant, other) = dominant_colors(&samples);
    if options.action == "palettes" {
        let values = PRESETS
            .into_iter()
            .map(|(key, title, description)| {
                let colors = preset(key, dominant, other).map(hex);
                (key.to_owned(), json!([title, description, colors]))
            })
            .collect::<serde_json::Map<_, _>>();
        println!("{}", Value::Object(values));
        return Ok(0);
    }
    if picked.is_some() {
        set_background(wallpaper, "fade")?;
    }
    let mut palette = Palette::new(paths, name, dominant, other, &samples);
    if options.action == "bar" || restore_palette {
        if let Ok(source) = fs::read_to_string(state_dir.join("current/colors.toml"))
            && let Ok(saved) = source.parse::<toml::Table>()
        {
            for (index, key) in ["background", "foreground", "accent"]
                .into_iter()
                .enumerate()
            {
                if let Some(color) = saved
                    .get(key)
                    .and_then(toml::Value::as_str)
                    .and_then(rgb_hex)
                {
                    palette.colors[index] = color;
                }
            }
            let [bg, fg, accent, _] = palette.colors;
            palette.dim = blend(bg, fg, 0.53);
            palette.selection = blend(bg, accent, 0.25);
        }
        palette.write_bar(paths, light_bar)?;
        return Ok(0);
    }
    let live = options.action != "render"
        && Some(paths.home.as_os_str()) == std::env::var_os("HOME").as_deref();
    palette.write_bar(paths, light_bar)?;
    let mako_changed = palette.write_base(paths)?;
    if !paths.bar().is_file() && paths.legacy().join("bar.json").is_file() {
        compat::write(&palette, paths, wallpaper, dominant.0, live)?;
    }
    let umbriel = paths.config.join("umbriel/nagara-colors.toml");
    let compositor_colors = palette.umbriel();
    if fs::read_to_string(&umbriel).ok().as_deref() != Some(&compositor_colors) {
        if live && std::env::var_os("UMBRIEL_SOCKET").is_some() {
            wait_for_overview();
            if load_state()? != previous {
                return Ok(0);
            }
        }
        install::write_text_if_changed(&umbriel, &compositor_colors)?;
    }
    install::write_text_if_changed(&document, &(serde_json::to_string_pretty(&state)? + "\n"))?;
    if live && mako_changed {
        let _ = Command::new("makoctl").arg("reload").status();
    }
    Ok(0)
}

fn choose_preset() -> Result<Option<String>> {
    let mut menu = Command::new("fuzzel")
        .arg("--dmenu")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let labels = PRESETS.map(|(key, _, _)| key).join("\n");
    if let Some(mut input) = menu.stdin.take() {
        if let Err(error) = input.write_all(labels.as_bytes()) {
            if error.kind() != std::io::ErrorKind::BrokenPipe {
                return Err(error.into());
            }
        }
    }
    let output = menu.wait_with_output()?;
    let choice = String::from_utf8(output.stdout)?;
    Ok(
        (output.status.success() && PRESETS.iter().any(|item| item.0 == choice.trim()))
            .then(|| choice.trim().into()),
    )
}

fn set_background(file: &Path, transition: &str) -> Result<()> {
    if Command::new("awww")
        .args([
            "img",
            "--transition-type",
            transition,
            "--transition-duration",
            "0.6",
        ])
        .arg(file)
        .status()?
        .success()
    {
        Ok(())
    } else {
        Err("Não foi possível aplicar o wallpaper.".into())
    }
}

fn wait_for_overview() {
    for _ in 0..60 {
        let result = Command::new("timeout")
            .args(["0.25s", "umbriel", "subscribe", "overview"])
            .stderr(Stdio::null())
            .output();
        let Ok(result) = result else { return };
        let open = String::from_utf8_lossy(&result.stdout)
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter_map(|value| value["data"]["open"].as_bool())
            .last();
        if open != Some(true) {
            return;
        }
        thread::sleep(Duration::from_millis(100));
    }
}

fn luminance(color: Color) -> f64 {
    let [red, green, blue] = color.map(|channel| {
        let value = f64::from(channel) / 255.0;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * red + 0.7152 * green + 0.0722 * blue
}

fn light_wallpaper(image: &RgbImage) -> bool {
    // Give the upper band more weight because this is where the bar is drawn.
    let top = (image.height() / 5).max(1);
    let mut total = 0.0;
    let mut weight = 0_u32;
    for (_, y, pixel) in image.enumerate_pixels() {
        let importance = if y < top { 4 } else { 1 };
        total += luminance(pixel.0) * f64::from(importance);
        weight += importance;
    }
    weight != 0 && total / f64::from(weight) >= 0.40
}

fn samples(file: &Path) -> Result<(Vec<Sample>, bool)> {
    let mut reader = ImageReader::open(file)?.with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    reader.limits(limits);
    let photo = reader
        .decode()?
        .resize(180, 180, FilterType::Triangle)
        .to_rgb8();
    let mut counts = BTreeMap::<Color, u32>::new();
    for pixel in photo.pixels() {
        *counts.entry(pixel.0).or_default() += 1;
    }
    let mut groups = vec![
        counts
            .into_iter()
            .map(|(color, count)| Sample { count, color })
            .collect::<Vec<_>>(),
    ];
    while groups.len() < 24 {
        let best = groups
            .iter()
            .enumerate()
            .filter(|(_, group)| group.len() > 1)
            .map(|(index, group)| {
                let (axis, spread) = (0..3)
                    .map(|axis| {
                        let bounds = group
                            .iter()
                            .map(|sample| sample.color[axis])
                            .fold((255, 0), |(lo, hi), n| (lo.min(n), hi.max(n)));
                        (axis, u32::from(bounds.1 - bounds.0))
                    })
                    .max_by_key(|(_, spread)| *spread)
                    .unwrap_or_default();
                let count = group.iter().map(|sample| sample.count).sum::<u32>();
                (index, axis, spread * count, count)
            })
            .max_by_key(|(_, _, score, _)| *score);
        let Some((index, axis, _, count)) = best else {
            break;
        };
        let group = &mut groups[index];
        group.sort_by_key(|sample| sample.color[axis]);
        let mut visited = 0;
        let middle = group
            .iter()
            .position(|sample| {
                visited += sample.count;
                visited >= count / 2
            })
            .map_or(1, |index| index + 1)
            .min(group.len() - 1);
        let tail = group.split_off(middle);
        groups.push(tail);
    }
    Ok((
        groups
            .into_iter()
            .filter_map(|group| {
                let count = group.iter().map(|sample| sample.count).sum::<u32>();
                (count > 0).then(|| Sample {
                    count,
                    color: std::array::from_fn(|axis| {
                        ((group
                            .iter()
                            .map(|sample| u32::from(sample.color[axis]) * sample.count)
                            .sum::<u32>()
                            + count / 2)
                            / count) as u8
                    }),
                })
            })
            .collect(),
        light_wallpaper(&photo),
    ))
}

fn rgb_to_hsv(color: Color) -> (f64, f64, f64) {
    let [r, g, b] = color.map(|value| f64::from(value) / 255.0);
    let high = r.max(g).max(b);
    let low = r.min(g).min(b);
    let spread = high - low;
    if spread == 0.0 {
        return (0.0, 0.0, high);
    }
    let position = if high == r {
        (g - b) / spread
    } else if high == g {
        (b - r) / spread + 2.0
    } else {
        (r - g) / spread + 4.0
    };
    ((position / 6.0).rem_euclid(1.0), spread / high, high)
}

fn byte(x: f64) -> u8 {
    (x.clamp(0.0, 1.0) * 255.0).round_ties_even() as u8
}

fn hsv(h: f64, s: f64, v: f64) -> Color {
    let h = h.rem_euclid(1.0) * 6.0;
    let region = h.floor();
    let fraction = h - region;
    let p = v * (1.0 - s);
    let q = v * (1.0 - s * fraction);
    let t = v * (1.0 - s * (1.0 - fraction));
    match region as u8 {
        0 => [v, t, p],
        1 => [q, v, p],
        2 => [p, v, t],
        3 => [p, q, v],
        4 => [t, p, v],
        _ => [v, p, q],
    }
    .map(byte)
}

fn hex([r, g, b]: Color) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn blend(a: Color, b: Color, weight: f64) -> Color {
    std::array::from_fn(|axis| {
        (f64::from(a[axis]) * (1.0 - weight) + f64::from(b[axis]) * weight).round_ties_even() as u8
    })
}

fn ranking(samples: &[Sample], panel: bool) -> Vec<(f64, f64, f64, f64)> {
    let mut colors: Vec<_> = samples
        .iter()
        .filter_map(|sample| {
            let (h, s, v) = rgb_to_hsv(sample.color);
            let include = if panel {
                s >= 0.12 && v >= 0.12
            } else {
                s > 0.18 && v > 0.12 && v < 0.99
            };
            include.then_some((f64::from(sample.count) * (0.25 + s) * (0.35 + v), h, s, v))
        })
        .collect();
    colors.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
    colors
}

fn dominant_colors(samples: &[Sample]) -> ((f64, f64, f64), f64) {
    let ranked = ranking(samples, false);
    let (_, hue, saturation, value) = ranked.first().copied().unwrap_or((1.0, 0.10, 0.3, 0.6));
    let other = ranked
        .iter()
        .skip(1)
        .find(|(_, candidate, _, _)| {
            let distance = (candidate - hue).abs();
            distance.min(1.0 - distance) > 0.13
        })
        .map(|(_, candidate, _, _)| *candidate)
        .unwrap_or((hue + 0.16).rem_euclid(1.0));
    ((hue, saturation, value), other)
}

fn preset(name: &str, (h, saturation, _): (f64, f64, f64), other: f64) -> [Color; 4] {
    let (base, bg_s, bg_v, key, key_s, key_v, support, support_s) = match name {
        "mist" => (h, 0.14, 0.11, h, 0.25, 0.92, other, 0.23),
        "ink" => (h, 0.47, 0.067, h, 0.77, 0.98, other, 0.69),
        "bicolor" => (other, 0.25, 0.075, other, 0.55, 0.96, h, 0.58),
        "analog" => (h, 0.28, 0.077, h - 0.062, 0.49, 0.97, h + 0.085, 0.56),
        "contrast" => (h, 0.27, 0.070, h, 0.60, 0.97, h + 0.5, 0.62),
        "monochrome" => (h, 0.30, 0.085, h, 0.34, 0.96, h, 0.70),
        _ => (
            h,
            0.18,
            0.045,
            h,
            saturation.clamp(0.4, 0.70),
            0.94,
            other,
            0.50,
        ),
    };
    let second = hsv(
        support,
        support_s,
        if name == "monochrome" { 0.74 } else { 0.91 },
    );
    match name {
        "matte-black" => [[9; 3], [221; 3], [197; 3], second],
        "tokyo-night" => [
            [22, 22, 30],
            [192, 202, 245],
            [122, 162, 247],
            [187, 154, 247],
        ],
        _ => [
            hsv(base, bg_s, bg_v),
            hsv(base, 0.10, 0.90),
            hsv(key, key_s, key_v),
            second,
        ],
    }
}

fn rgb_hex(value: &str) -> Option<Color> {
    let value = value.strip_prefix('#')?;
    if !value.is_ascii() || value.len() != 6 {
        return None;
    }
    let channel = |range| u8::from_str_radix(&value[range], 16).ok();
    Some([channel(0..2)?, channel(2..4)?, channel(4..6)?])
}

impl Palette {
    fn new(
        paths: &Paths,
        name: &str,
        dominant: (f64, f64, f64),
        other: f64,
        samples: &[Sample],
    ) -> Self {
        let colors = preset(name, dominant, other);
        let [bg, fg, accent, _] = colors;
        let fixed = matches!(name, "matte-black" | "tokyo-night");
        let panel_accent =
            if fixed || name == "nagara" || !PRESETS.iter().any(|preset| preset.0 == name) {
                ranking(samples, true)
                    .first()
                    .map(|(_, h, s, v)| hsv(*h, s.min(0.8), v.max(0.75)))
                    .unwrap_or([189; 3])
            } else {
                accent
            };
        let opacity = fs::read_to_string(paths.config.join("kitty/kitty.conf"))
            .ok()
            .and_then(|conf| {
                conf.lines()
                    .filter_map(|line| {
                        let fields: Vec<_> = line.split('#').next()?.split_whitespace().collect();
                        match fields.as_slice() {
                            ["background_opacity", value] => value.parse::<f64>().ok(),
                            _ => None,
                        }
                    })
                    .filter(|value| value.is_finite())
                    .last()
            })
            .unwrap_or(0.83)
            .clamp(0.0, 1.0);
        let custom = fs::read_to_string(paths.panel().join("border-color"))
            .ok()
            .and_then(|s| rgb_hex(s.trim()));
        let panel_border = custom.unwrap_or_else(|| blend(bg, fg, 0.24));
        let border_accent = if fixed {
            preset("nagara", dominant, other)[2]
        } else {
            accent
        };
        let focused = custom
            .map(|color| hex(color) + "aa")
            .unwrap_or_else(|| hex(blend(fg, border_accent, 0.30)) + "44");
        let idle = custom
            .map(|color| hex(color) + "66")
            .unwrap_or_else(|| hex(blend(fg, border_accent, 0.12)) + "2e");
        Self {
            colors,
            selection: blend(bg, accent, 0.25),
            dim: blend(bg, fg, 0.53),
            panel_accent,
            panel_border,
            warning: hsv(0.99 + (dominant.0 - 0.07) * 0.055, 0.48, 1.0),
            focused,
            idle,
            opacity,
        }
    }

    fn umbriel(&self) -> String {
        format!(
            "[colors.tab_bar]\nactive = \"{}\"\nbackground = \"{}\"\n[colors.border]\nfocused = \"{}\"\nunfocused = \"{}\"\n",
            hex(self.colors[2]),
            hex(self.selection),
            self.focused,
            self.idle
        )
    }

    fn write_base(&self, paths: &Paths) -> Result<bool> {
        let [bg, fg, accent, second] = self.colors;
        let bg = hex(bg);
        let fg = hex(fg);
        let accent = hex(accent);
        let second = hex(second);
        let panel_border = hex(self.panel_border);
        let selection = hex(self.selection);
        let dim = hex(self.dim);
        let state = format!(
            "panel_opacity = \"{}\"\npanel_border = \"{panel_border}\"\nbackground = \"{bg}\"\nforeground = \"{fg}\"\naccent = \"{accent}\"\nsecondary = \"{second}\"\nselection = \"{selection}\"\nmuted = \"{dim}\"\n",
            self.opacity
        );
        install::write_text_if_changed(
            &paths.state.join("endeavouros/current/colors.toml"),
            &state,
        )?;
        let mako = format!(
            "font=OpenMono 11\nbackground-color={bg}{:02x}\ntext-color={fg}\nborder-color={}\nprogress-color=over {selection}\n",
            byte(self.opacity),
            self.focused
        );
        Ok(install::write_text_if_changed(
            &paths.config.join("mako/nagara-colors"),
            &mako,
        )?)
    }
    fn write_bar(&self, paths: &Paths, light: bool) -> Result<()> {
        let [bg, fg, accent, _] = self.colors;
        let (bg, fg, highlight, warning) = if light {
            let (hue, saturation, value) = rgb_to_hsv(self.panel_accent);
            (
                [246; 3],
                [12; 3],
                hsv(hue, saturation, value.min(0.43)),
                [151, 27, 52],
            )
        } else {
            (bg, fg, self.panel_accent, self.warning)
        };
        let dim = if light { blend(bg, fg, 0.68) } else { self.dim };
        let selection = if light {
            blend(bg, highlight, 0.25)
        } else {
            self.selection
        };
        let definitions = [
            ("background", bg),
            ("foreground", fg),
            ("accent", if light { highlight } else { accent }),
            ("dim", dim),
            ("selected", highlight),
            ("selection", selection),
            ("warning", warning),
            ("wallpaper_accent", highlight),
            ("wallpaper_hover", blend(bg, highlight, 0.38)),
        ]
        .map(|(key, value)| format!("@define-color {key} {};\n", hex(value)))
        .concat();
        install::write_text_if_changed(&paths.config.join("waybar/colors.css"), &definitions)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_light_and_dark_wallpapers() {
        assert!(light_wallpaper(&RgbImage::from_pixel(
            10,
            10,
            Rgb([240; 3])
        )));
        assert!(!light_wallpaper(&RgbImage::from_pixel(
            10,
            10,
            Rgb([32; 3])
        )));
        let image = RgbImage::from_fn(10, 10, |x, y| {
            if x == 0 && y == 0 {
                Rgb([255; 3])
            } else {
                Rgb([40; 3])
            }
        });
        assert!(!light_wallpaper(&image));
    }

    #[test]
    fn fixed_palettes_and_primary_colors() {
        assert_eq!(
            preset("tokyo-night", (0.0, 0.0, 0.0), 0.0).map(hex),
            ["#16161e", "#c0caf5", "#7aa2f7", "#bb9af7"]
        );
        for rgb in [[12, 28, 80], [180, 54, 9], [9, 18, 0], [103, 103, 103]] {
            let (h, s, v) = rgb_to_hsv(rgb);
            assert_eq!(hsv(h, s, v), rgb);
        }
    }
}
