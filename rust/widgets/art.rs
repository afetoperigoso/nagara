use super::store::{Application, Outcome, message};
use gtk::cairo;
use image::{
    DynamicImage, ImageDecoder, ImageFormat, ImageReader, Rgba, RgbaImage,
    imageops::{self, FilterType::Lanczos3},
};
use regex::Regex;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{Cursor, Read},
    path::{Path, PathBuf},
    process::Command,
    sync::LazyLock,
};
use url::Url;

const MAX_IMAGE: usize = 12 * 1024 * 1024;
const MAX_RESPONSE: usize = 2 * 1024 * 1024;
const GLYPHS: &str = ".,:;-=+*#%@";
const STEAM_CDN: &str = "https://cdn.cloudflare.steamstatic.com/steam/apps";
pub(super) const RASTER: [&str; 8] = ["png", "jpg", "jpeg", "webp", "bmp", "ico", "gif", "jpe"];
pub(super) type Choice = (String, RgbaImage);

pub(super) fn open(path: &Path) -> Outcome<RgbaImage> {
    let mut buffer = Vec::new();
    File::open(path)
        .map_err(message)?
        .take(MAX_IMAGE as u64 + 1)
        .read_to_end(&mut buffer)
        .map_err(message)?;
    decode(&buffer)
}

pub(super) fn decode(bytes: &[u8]) -> Outcome<RgbaImage> {
    if bytes.len() > MAX_IMAGE {
        return Err("A imagem passa de 12 MB.".into());
    }
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(message)?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(120 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(message)?;
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) > 24_000_000 {
        return Err("A imagem é grande demais para o widget.".into());
    }
    let orientation = decoder.orientation().map_err(message)?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(message)?;
    image.apply_orientation(orientation);
    let image = if image.width().max(image.height()) > 960 {
        image.resize(960, 960, Lanczos3)
    } else {
        image
    };
    let rgba = image.into_rgba8();
    if rgba.pixels().all(|pixel| pixel.0[3] == 0) {
        return Err("A imagem está vazia.".into());
    }
    Ok(rgba)
}

pub(super) fn encode(image: &RgbaImage) -> Outcome<Vec<u8>> {
    let mut output = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image.clone())
        .write_to(&mut output, ImageFormat::Png)
        .map_err(message)?;
    Ok(output.into_inner())
}

struct Glyphs {
    width: u32,
    height: u32,
    masks: Vec<Vec<u8>>,
}

fn glyphs() -> Outcome<Glyphs> {
    let font = "OpenMono";
    let shape = cairo::ImageSurface::create(cairo::Format::A8, 12, 11).map_err(message)?;
    let context = cairo::Context::new(&shape).map_err(message)?;
    context.select_font_face(font, cairo::FontSlant::Normal, cairo::FontWeight::Normal);
    context.set_font_size(12.0);
    let width = context
        .text_extents("M")
        .map_err(message)?
        .x_advance()
        .round()
        .clamp(4.0, 12.0) as u32;
    let height = 11;
    let mut masks = Vec::new();
    for char in GLYPHS.chars() {
        let mut surface =
            cairo::ImageSurface::create(cairo::Format::A8, width as i32, height as i32)
                .map_err(message)?;
        {
            let draw = cairo::Context::new(&surface).map_err(message)?;
            draw.select_font_face(font, cairo::FontSlant::Normal, cairo::FontWeight::Normal);
            draw.set_font_size(12.0);
            draw.set_source_rgba(1.0, 1.0, 1.0, 1.0);
            draw.move_to(0.0, f64::from(height - 2));
            draw.show_text(&char.to_string()).map_err(message)?;
        }
        surface.flush();
        let stride = surface.stride() as usize;
        let pixels = surface.data().map_err(message)?;
        masks.push(
            pixels
                .chunks_exact(stride)
                .flat_map(|line| line[..width as usize].iter().copied())
                .collect(),
        );
    }
    Ok(Glyphs {
        width,
        height,
        masks,
    })
}

fn alpha_bounds(image: &RgbaImage) -> Option<(u32, u32, u32, u32)> {
    let (mut left, mut top, mut right, mut bottom) = (image.width(), image.height(), 0, 0);
    for (x, y, _) in image
        .enumerate_pixels()
        .filter(|(_, _, pixel)| pixel.0[3] != 0)
    {
        left = left.min(x);
        top = top.min(y);
        right = right.max(x + 1);
        bottom = bottom.max(y + 1);
    }
    (left < right && top < bottom).then(|| (left, top, right - left, bottom - top))
}

pub(super) fn ascii(image: &RgbaImage, width: u32, height: u32, scale: u32) -> Outcome<RgbaImage> {
    static GLYPH_CACHE: LazyLock<Outcome<Glyphs>> = LazyLock::new(glyphs);
    let glyphs = GLYPH_CACHE.as_ref().map_err(Clone::clone)?;
    let (width, height, scale) = (
        width.clamp(1, 1100),
        height.clamp(1, 800),
        scale.clamp(1, 2),
    );
    let (w, h) = (glyphs.width, glyphs.height);
    let (mut cols, mut rows) = ((width * 2 / w).max(1), (height * 2 / h).max(1));
    let out_size = (width * scale, height * scale);
    let Some((left, top, sw, sh)) = alpha_bounds(image) else {
        return Ok(RgbaImage::new(out_size.0, out_size.1));
    };
    let cropped = imageops::crop_imm(image, left, top, sw, sh).to_image();
    let transparent = cropped.pixels().filter(|px| px.0[3] < 32).count();
    let samples = if transparent as f64 > f64::from(sw) * f64::from(sh) * 0.08 {
        let fit = f64::from(cols * w) / f64::from(sw);
        let fit = fit.min(f64::from(rows * h) / f64::from(sh));
        cols = (f64::from(sw) * fit / f64::from(w)).round().max(1.0) as u32;
        rows = (f64::from(sh) * fit / f64::from(h)).round().max(1.0) as u32;
        imageops::resize(&cropped, cols, rows, Lanczos3)
    } else {
        let fit = (f64::from(cols * w) / f64::from(sw)).max(f64::from(rows * h) / f64::from(sh));
        // Center-crop in source coordinates to avoid allocating a giant intermediate.
        let cw = (f64::from(cols * w) / fit)
            .round()
            .clamp(1.0, f64::from(sw)) as u32;
        let ch = (f64::from(rows * h) / fit)
            .round()
            .clamp(1.0, f64::from(sh)) as u32;
        let centered =
            imageops::crop_imm(&cropped, (sw - cw) / 2, (sh - ch) / 2, cw, ch).to_image();
        imageops::resize(&centered, cols, rows, Lanczos3)
    };
    let sharpened_rgb = DynamicImage::ImageRgba8(samples.clone()).into_rgb8();
    let sharpened = imageops::unsharpen(&sharpened_rgb, 0.65, 5);
    let mut canvas = RgbaImage::new(width * 2, height * 2);
    let (start_x, start_y) = (
        (i64::from(width * 2) - i64::from(cols * w)).div_euclid(2),
        (i64::from(height * 2) - i64::from(rows * h)).div_euclid(2),
    );
    for (x, y, pixel) in samples.enumerate_pixels() {
        if pixel.0[3] < 26 {
            continue;
        }
        let rgb = sharpened.get_pixel(x, y).0;
        let light =
            (f64::from(rgb[0]) * 0.2126 + f64::from(rgb[1]) * 0.7152 + f64::from(rgb[2]) * 0.0722)
                / 255.0;
        let density = (2 + (light.powf(0.78) * (glyphs.masks.len() - 3) as f64).round() as usize)
            .min(glyphs.masks.len() - 1);
        let rgb = rgb
            .map(|ch| (255.0 * (0.18 + 0.82 * (f64::from(ch) / 255.0).powf(0.82))).round() as u8);
        for (offset, alpha) in glyphs.masks[density].iter().copied().enumerate() {
            if alpha == 0 {
                continue;
            }
            let (gx, gy) = (offset as u32 % w, offset as u32 / w);
            let (px, py) = (
                start_x + i64::from(x * w + gx),
                start_y + i64::from(y * h + gy),
            );
            if let (Ok(px), Ok(py)) = (u32::try_from(px), u32::try_from(py)) {
                if px < canvas.width() && py < canvas.height() {
                    canvas.put_pixel(px, py, Rgba([rgb[0], rgb[1], rgb[2], alpha]));
                }
            }
        }
    }
    let mut output = if canvas.dimensions() == out_size {
        canvas
    } else {
        imageops::resize(&canvas, out_size.0, out_size.1, Lanczos3)
    };
    for pixel in output.pixels_mut() {
        pixel.0[3] = (f64::from(pixel.0[3]) * 255.0 / 112.0).round().min(255.0) as u8;
    }
    Ok(output)
}

fn paths(directory: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<_> = fs::read_dir(directory)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    paths.sort();
    paths
}

pub(super) fn steam_roots(home: &Path) -> Vec<PathBuf> {
    static LIBRARY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#""path"\s+"([^"]+)""#).unwrap());
    let Some(main) = [home.join(".local/share/Steam"), home.join(".steam/steam")]
        .into_iter()
        .find(|folder| folder.is_dir())
    else {
        return Vec::new();
    };
    let mut roots = vec![main.canonicalize().unwrap_or_else(|_| main.clone())];
    if let Ok(entries) = fs::read_to_string(main.join("steamapps/libraryfolders.vdf")) {
        for cap in LIBRARY.captures_iter(&entries) {
            let raw = cap[1].replace(r"\\", r"\");
            let path = Path::new(&raw);
            if path.is_absolute() {
                let resolved = path.canonicalize().unwrap_or_else(|_| path.into());
                if !roots.contains(&resolved) {
                    roots.push(resolved);
                }
            }
        }
    }
    roots
}

pub(super) fn valid_steam(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|ch| ch.is_ascii_digit())
}

pub(super) fn steam_games(home: &Path) -> BTreeMap<String, Application> {
    static NAME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?m)^\s*"name"\s+"([^"\n]+)""#).unwrap());
    static FOLDER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?m)^\s*"installdir"\s+"([^"\n]+)""#).unwrap());
    let mut games = BTreeMap::new();
    for root in steam_roots(home) {
        for path in paths(&root.join("steamapps")) {
            let Some(id) = path
                .file_name()
                .and_then(|file| file.to_str())
                .and_then(|file| file.strip_prefix("appmanifest_"))
                .and_then(|file| file.strip_suffix(".acf"))
            else {
                continue;
            };
            if !valid_steam(id) || matches!(id, "1070560" | "228980") {
                continue;
            }
            let Ok(text) = fs::read_to_string(path.clone()) else {
                continue;
            };
            let Some(name) = NAME.captures(&text).and_then(|cap| cap.get(1)) else {
                continue;
            };
            let name = name.as_str();
            if name.starts_with("Proton") || name.starts_with("Steam Linux Runtime") {
                continue;
            }
            let folder = FOLDER
                .captures(&text)
                .and_then(|cap| cap.get(1))
                .map(|dir| {
                    root.join("steamapps/common")
                        .join(dir.as_str())
                        .to_string_lossy()
                        .into_owned()
                })
                .unwrap_or_default();
            games.insert(
                id.to_owned(),
                Application {
                    name: name.into(),
                    icon: format!("steam_icon_{id}"),
                    steam: id.into(),
                    folder,
                    ..Application::default()
                },
            );
        }
    }
    games
}

fn kind(key: &str) -> Option<&'static str> {
    match key {
        "library_hero" | "header" | "banner" | "hero" => Some("Banner"),
        "library_header" => Some("Cabeçalho"),
        "library_capsule" | "cover" | "capsule" => Some("Capa"),
        "logo" => Some("Logo"),
        "icon" => Some("Ícone"),
        _ => None,
    }
}

fn raster(path: &Path) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .is_some_and(|ext| RASTER.contains(&ext.to_ascii_lowercase().as_str()))
}

pub(super) fn local_art(home: &Path, app: &Application) -> Vec<Choice> {
    let mut result = Vec::new();
    let mut seen = BTreeSet::new();
    let mut add = |label: &str, path: PathBuf| {
        if path.is_file() && seen.insert(path.clone()) {
            if let Ok(image) = open(&path) {
                result.push((label.into(), image));
            }
        }
    };
    if Path::new(&app.icon).is_absolute() {
        add("Ícone do aplicativo", app.icon.clone().into());
    }
    if valid_steam(&app.steam) {
        let order = ["library_hero", "library_header", "library_capsule", "logo"];
        let mut found = BTreeMap::new();
        for root in steam_roots(home) {
            let cache = root.join("appcache/librarycache");
            for directory in paths(&cache.join(&app.steam)) {
                for art in paths(&directory) {
                    if let Some(stem) = art.file_stem().and_then(|value| value.to_str()) {
                        if raster(&art) && order.contains(&stem) {
                            found.entry(stem.to_owned()).or_insert(art);
                        }
                    }
                }
            }
            for key in order {
                let old = cache.join(format!("{}_{key}.jpg", app.steam));
                if old.is_file() {
                    found.entry(key.into()).or_insert(old);
                }
            }
        }
        for key in order {
            if let Some(path) = found.remove(key) {
                add(kind(key).unwrap_or(key), path);
            }
        }
    }
    let root = Path::new(&app.folder);
    if root.is_absolute() {
        let mut remaining = 8;
        for sub in ["", "assets", "artwork", "launcher"] {
            for path in paths(&root.join(sub)) {
                if let Some(label) = path
                    .file_stem()
                    .and_then(|value| value.to_str())
                    .and_then(|stem| kind(&stem.to_ascii_lowercase()))
                    .filter(|_| raster(&path))
                {
                    add(label, path);
                    remaining -= 1;
                    if remaining == 0 {
                        return result;
                    }
                }
            }
        }
    }
    result
}

fn fetch(url: &Url, limit: usize) -> Outcome<Vec<u8>> {
    let bytes = Command::new("curl")
        .args([
            "--disable",
            "--fail",
            "--silent",
            "--show-error",
            "--max-time",
            "4",
            "--proto",
            "=https",
            "--user-agent",
            "NagaraAsciiWidget/1.0 (desktop artwork picker)",
            "--max-filesize",
            &limit.to_string(),
            "--",
            url.as_str(),
        ])
        .output()
        .map_err(message)?;
    if !bytes.status.success() || bytes.stdout.len() > limit {
        return Err("Não foi possível carregar a arte on-line.".into());
    }
    Ok(bytes.stdout)
}

fn query(url: &str, pairs: &[(&str, &str)]) -> Outcome<Value> {
    let url = Url::parse_with_params(url, pairs.iter().copied()).map_err(message)?;
    serde_json::from_slice(&fetch(&url, MAX_RESPONSE)?).map_err(message)
}

fn allowed_url(raw: &str, domains: &[&str]) -> Option<Url> {
    let url = Url::parse(raw).ok()?;
    let host = url.host_str()?;
    let accepted = domains.iter().any(|domain| {
        host == *domain
            || host
                .strip_suffix(domain)
                .is_some_and(|part| part.ends_with('.'))
    });
    (url.scheme() == "https"
        && accepted
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none())
    .then_some(url)
}

fn remote_art(urls: Vec<(String, String)>, domains: &[&str]) -> Vec<Choice> {
    let mut seen = BTreeSet::new();
    let entries: Vec<_> = urls
        .into_iter()
        .filter_map(|(title, raw)| {
            let url = allowed_url(&raw, domains)?;
            seen.insert(url.clone()).then_some((title, url))
        })
        .take(8)
        .collect();
    let mut result = Vec::new();
    for group in entries.chunks(4) {
        std::thread::scope(|scope| {
            let jobs: Vec<_> = group
                .iter()
                .map(|(title, url)| {
                    scope.spawn(move || {
                        fetch(url, MAX_IMAGE)
                            .and_then(|bytes| decode(&bytes))
                            .ok()
                            .map(|image| (title.clone(), image))
                    })
                })
                .collect();
            result.extend(jobs.into_iter().filter_map(|job| job.join().ok().flatten()));
        });
    }
    result
}

pub(super) fn steam_search(title: &str) -> Outcome<Vec<(String, String)>> {
    let data = query(
        "https://store.steampowered.com/api/storesearch/",
        &[("term", title), ("l", "english"), ("cc", "US")],
    )?;
    Ok(data["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|game| {
            let id = game["id"].as_u64()?.to_string();
            Some((id, game["name"].as_str()?.into()))
        })
        .take(10)
        .collect())
}

pub(super) fn steam_art(id: &str) -> Vec<Choice> {
    if !valid_steam(id) {
        return Vec::new();
    }
    let data = query(
        "https://store.steampowered.com/api/appdetails",
        &[("appids", id)],
    )
    .unwrap_or_default();
    let info = &data[id]["data"];
    let assets = [
        (
            "Banner da Steam",
            info["header_image"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| format!("{STEAM_CDN}/{id}/header.jpg")),
        ),
        (
            "Arte da biblioteca Steam",
            format!("{STEAM_CDN}/{id}/library_hero.jpg"),
        ),
        (
            "Capa da biblioteca Steam",
            format!("{STEAM_CDN}/{id}/library_600x900.jpg"),
        ),
        (
            "Cápsula da Steam",
            info["capsule_image"].as_str().unwrap_or_default().into(),
        ),
    ];
    remote_art(
        assets
            .into_iter()
            .map(|(title, url)| (title.into(), url))
            .collect(),
        &["steamstatic.com", "steampowered.com"],
    )
}

fn playstation_art(url: &Url) -> Outcome<Vec<Choice>> {
    static IMAGES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<img\b[^>]*>").unwrap());
    static SOURCE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"\bsrc="([^"]+)""#).unwrap());
    static META: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?s)<script[^>]+type="application/ld\+json"[^>]*>(.*?)</script>"#).unwrap()
    });
    let html = fetch(url, MAX_RESPONSE)?;
    let html = String::from_utf8_lossy(&html);
    let mut urls = Vec::new();
    if let Some(img) = IMAGES.find_iter(&html).find(|img| {
        img.as_str()
            .contains("gameBackgroundImage#heroImage#image-no-js")
    }) {
        if let Some(source) = SOURCE.captures(img.as_str()) {
            urls.push((
                "Banner da PlayStation Store".into(),
                html_escape::decode_html_entities(&source[1]).into_owned(),
            ));
        }
    }
    if let Some(source) = META.captures(&html) {
        if let Ok(data) = serde_json::from_str::<Value>(&source[1]) {
            if let Some(img) = data["image"].as_str() {
                urls.push(("Capa da PlayStation Store".into(), img.into()));
            }
        }
    }
    Ok(remote_art(urls, &["image.api.playstation.com"]))
}

pub(super) fn console_art(title: &str) -> Outcome<Vec<Choice>> {
    static STORE_PATH: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^/(?:[a-z]{2}-[a-z]{2}/)?(?:concept|product)/[a-zA-Z0-9_-]+/?$").unwrap()
    });
    if let Ok(url) = Url::parse(title) {
        return if allowed_url(title, &["store.playstation.com"]).is_some()
            && url.host_str() == Some("store.playstation.com")
            && STORE_PATH.is_match(url.path())
        {
            playstation_art(&url)
        } else {
            Err("Cole um link de jogo da PlayStation Store ou digite o título.".into())
        };
    }
    if matches!(
        title.to_ascii_lowercase().trim(),
        "gravity rush" | "gravity rush remastered"
    ) {
        let url = Url::parse("https://store.playstation.com/en-us/concept/226357/").unwrap();
        if let Ok(images) = playstation_art(&url) {
            if !images.is_empty() {
                return Ok(images);
            }
        }
    }
    let server = "https://en.wikipedia.org/w/api.php";
    let common = [
        ("action", "query"),
        ("prop", "pageimages"),
        ("piprop", "thumbnail"),
        ("pithumbsize", "640"),
        ("pilicense", "any"),
        ("format", "json"),
        ("formatversion", "2"),
    ];
    let mut params = common.to_vec();
    params.extend([("titles", title), ("redirects", "1")]);
    let mut data = query(server, &params)?;
    if !data["query"]["pages"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|p| p["thumbnail"]["source"].is_string())
    {
        let entry = format!("{title} video game");
        let mut params = common.to_vec();
        params.extend([
            ("generator", "search"),
            ("gsrsearch", &entry),
            ("gsrlimit", "5"),
        ]);
        data = query(server, &params)?;
    }
    let mut pages: Vec<_> = data["query"]["pages"]
        .as_array()
        .into_iter()
        .flatten()
        .collect();
    pages.sort_by_key(|page| page["index"].as_i64().unwrap_or_default());
    let urls = pages
        .into_iter()
        .filter_map(|page| {
            Some((
                format!("{} · Wikipédia", page["title"].as_str()?),
                page["thumbnail"]["source"].as_str()?.into(),
            ))
        })
        .collect();
    Ok(remote_art(
        urls,
        &["upload.wikimedia.org", "thumb.wikimedia.org"],
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_round_trips_and_ascii_respects_scale() {
        let source = RgbaImage::from_pixel(6, 4, Rgba([155, 75, 50, 255]));
        assert_eq!(decode(&encode(&source).unwrap()).unwrap(), source);
        let rendered = ascii(&source, 36, 32, 2).unwrap();
        assert_eq!(rendered.dimensions(), (72, 64));
        assert!(rendered.pixels().any(|pixel| pixel.0[3] != 0));
    }

    #[test]
    fn remote_art_accepts_only_approved_https_domains() {
        assert!(
            allowed_url("https://cdn.steamstatic.com/game.jpg", &["steamstatic.com"]).is_some()
        );
        assert!(
            allowed_url(
                "https://steamstatic.com.evil.example/game.jpg",
                &["steamstatic.com"]
            )
            .is_none()
        );
        assert!(allowed_url("http://steamstatic.com/game.jpg", &["steamstatic.com"]).is_none());
    }
}
