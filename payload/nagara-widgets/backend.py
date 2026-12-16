"""Artwork discovery, monochrome ASCII conversion and saved Umbriel placement."""

from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
from functools import lru_cache
import fcntl
import hashlib
from html import unescape
from io import BytesIO
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
from urllib.parse import urlencode, urlparse
from urllib.request import Request, urlopen

from PIL import Image, ImageDraw, ImageFilter, ImageFont, ImageOps


DIRECTORY = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config") / "nagara-widgets"
RULES = DIRECTORY / "widgets.toml"
ART = DIRECTORY / "art"
APP_PREFIX = "local.nagara.AsciiCard.c"
MAX_IMAGE = 12 * 1024 * 1024
META = "# widgets: "
GLYPHS = ".,:;-=+*#%@"
KINDS = {
    "library_hero": "Banner",
    "library_header": "Cabeçalho",
    "library_capsule": "Capa",
    "header": "Banner",
    "banner": "Banner",
    "hero": "Banner",
    "cover": "Capa",
    "capsule": "Capa",
    "logo": "Logo",
    "icon": "Ícone",
}
RASTER = {".png", ".jpg", ".jpeg", ".webp", ".bmp", ".ico", ".gif"}


@dataclass(frozen=True)
class Application:
    name: str
    icon: str = ""
    steam: str = ""
    folder: str = ""
    desktop_id: str = ""

    def data(self):
        return {"name": self.name, "icon": self.icon, "steam": self.steam, "folder": self.folder, "desktop_id": self.desktop_id}


def run(*args, timeout=5):
    process = subprocess.run(args, capture_output=True, text=True, timeout=timeout)
    if process.returncode:
        raise RuntimeError(process.stderr.strip() or process.stdout.strip() or f"{args[0]} falhou")
    return process.stdout


def steam_roots():
    home = Path.home()
    main = next((folder for folder in (home / ".local/share/Steam", home / ".steam/steam")
                 if folder.is_dir()), None)
    if not main:
        return []
    folders = [main.resolve()]
    try:
        library = (main / "steamapps/libraryfolders.vdf").read_text(errors="replace")
    except OSError:
        return folders
    for value in re.findall(r'"path"\s+"([^"]+)"', library):
        path = Path(value)
        if path.is_absolute() and (path := path.resolve()) not in folders:
            folders.append(path)
    return folders


def steam_games():
    games = {}
    for library in steam_roots():
        for manifest in (library / "steamapps").glob("appmanifest_*.acf"):
            appid = manifest.stem.removeprefix("appmanifest_")
            if not appid.isdecimal() or appid in ("1070560", "228980"):
                continue
            try:
                content = manifest.read_text(errors="replace")
            except OSError:
                continue
            name = re.search(r'^\s*"name"\s+"([^"\n]+)"', content, re.M)
            game_folder = re.search(r'^\s*"installdir"\s+"([^"\n]+)"', content, re.M)
            if name and not name[1].startswith(("Proton", "Steam Linux Runtime")):
                folder = str(library / "steamapps/common" / game_folder[1]) if game_folder else ""
                games[appid] = Application(name[1], f"steam_icon_{appid}", appid, folder)
    return games


def image_from_bytes(data):
    if len(data) > MAX_IMAGE:
        raise ValueError("A imagem passa de 12 MB.")
    with Image.open(BytesIO(data)) as source:
        if source.width * source.height > 24_000_000:
            raise ValueError("A imagem é grande demais para o widget.")
        image = ImageOps.exif_transpose(source).convert("RGBA")
        image.thumbnail((960, 960), Image.Resampling.LANCZOS)
        if not image.getbbox(alpha_only=True):
            raise ValueError("A imagem está vazia.")
        return image


def open_image(path):
    with path.open("rb") as file:
        return image_from_bytes(file.read(MAX_IMAGE + 1))


def encode_image(image):
    buffer = BytesIO()
    image.save(buffer, format="PNG", compress_level=3)
    return buffer.getvalue()


def local_art(application):
    sources = []
    seen = set()

    def add(title, path):
        if path in seen or not path.is_file():
            return
        seen.add(path)
        try:
            sources.append((title, open_image(path)))
        except (OSError, ValueError, Image.DecompressionBombError):
            pass

    if application.icon.startswith("/"):
        add("Ícone do aplicativo", Path(application.icon))
    if application.steam.isdecimal():
        candidates = {}
        for root in steam_roots():
            cache = root / "appcache/librarycache"
            for path in (cache / application.steam).glob("*/*"):
                if path.suffix.lower() not in RASTER:
                    continue
                kind = path.stem
                if kind in KINDS:
                    candidates.setdefault(kind, path)
            for kind in ("library_hero", "library_header", "library_capsule", "logo"):
                old = cache / f"{application.steam}_{kind}.jpg"
                if old.is_file():
                    candidates.setdefault(kind, old)
        for kind in ("library_hero", "library_header", "library_capsule", "logo"):
            if kind in candidates:
                add(KINDS[kind], candidates[kind])
    if application.folder:
        root = Path(application.folder)
        if root.is_absolute():
            candidates = 0
            for directory in (root, root / "assets", root / "artwork", root / "launcher"):
                try:
                    paths = sorted(directory.iterdir(), key=lambda item: item.name)
                except OSError:
                    continue
                for path in paths:
                    if path.suffix.lower() in RASTER and path.stem.lower() in KINDS:
                        add(KINDS[path.stem.lower()], path)
                        candidates += 1
                        if candidates >= 8:
                            return sources
    return sources


def web_bytes(url, limit):
    request = Request(url, headers={"User-Agent": "NagaraAsciiWidget/1.0 (desktop artwork picker)"})
    with urlopen(request, timeout=4) as reply:
        content = reply.read(limit + 1)
    if len(content) > limit:
        raise ValueError("A resposta da busca é grande demais.")
    return content


def web_json(url, **parameters):
    return json.loads(web_bytes(url + "?" + urlencode(parameters), 2 * 1024 * 1024))


def web_art(urls, domains):
    def get(item):
        title, url = item
        parsed = urlparse(url)
        if parsed.scheme != "https" or not any(
                parsed.hostname == domain or parsed.hostname.endswith("." + domain)
                for domain in domains if parsed.hostname):
            return None
        try:
            return title, image_from_bytes(web_bytes(url, MAX_IMAGE))
        except (OSError, ValueError, Image.DecompressionBombError):
            return None

    with ThreadPoolExecutor(max_workers=4) as pool:
        return [item for item in pool.map(get, dict.fromkeys(urls)) if item]


def steam_search(text):
    result = web_json("https://store.steampowered.com/api/storesearch/", term=text, l="english", cc="US")
    return [(str(game["id"]), game["name"]) for game in result.get("items", [])
            if str(game.get("id", "")).isdecimal() and game.get("name")][:10]


def steam_art(appid):
    if not appid.isdecimal():
        return []
    assets = []
    try:
        result = web_json("https://store.steampowered.com/api/appdetails", appids=appid)
        data = result.get(appid, {}).get("data", {})
    except (OSError, ValueError):
        data = {}
    prefix = f"https://cdn.cloudflare.steamstatic.com/steam/apps/{appid}"
    assets.append(("Banner da Steam", data.get("header_image") or f"{prefix}/header.jpg"))
    assets.append(("Arte da biblioteca Steam", f"{prefix}/library_hero.jpg"))
    assets.append(("Capa da biblioteca Steam", f"{prefix}/library_600x900.jpg"))
    if data.get("capsule_image"):
        assets.append(("Cápsula da Steam", data["capsule_image"]))
    return web_art(assets, ("steamstatic.com", "steampowered.com"))


def playstation_art(url):
    html = web_bytes(url, 2 * 1024 * 1024).decode("utf-8")
    assets = []
    for image in re.findall(r"<img\b[^>]*>", html, re.I):
        if "gameBackgroundImage#heroImage#image-no-js" in image:
            match = re.search(r'\bsrc="([^"]+)"', image)
            if match:
                assets.append(("Banner da PlayStation Store", unescape(match[1])))
                break
    meta = re.search(r'<script[^>]+type="application/ld\+json"[^>]*>(.*?)</script>', html, re.S)
    if meta:
        data = json.loads(meta[1])
        if isinstance(data, dict) and isinstance(data.get("image"), str):
            assets.append(("Capa da PlayStation Store", data["image"]))
    return web_art(assets, ("image.api.playstation.com",))


def console_art(text):
    parsed = urlparse(text)
    standard_name = " ".join(re.sub(r"[^a-z0-9 ]", "", text.casefold()).split())
    official = None
    if standard_name in ("gravity rush", "gravity rush remastered"):
        official = "https://store.playstation.com/en-us/concept/226357/"
    elif (parsed.scheme == "https" and parsed.hostname == "store.playstation.com"
          and re.fullmatch(r"/(?:[a-z]{2}-[a-z]{2}/)?(?:concept|product)/[a-zA-Z0-9_-]+/?", parsed.path)):
        official = "https://store.playstation.com" + parsed.path
    if official:
        try:
            art = playstation_art(official)
            if art or parsed.hostname:
                return art
        except (OSError, ValueError):
            if parsed.hostname:
                raise
    if parsed.scheme or parsed.hostname:
        raise ValueError("Cole um link de jogo da PlayStation Store ou digite o título.")

    server = "https://en.wikipedia.org/w/api.php"
    parameters = dict(action="query", prop="pageimages", piprop="thumbnail", pithumbsize=640,
                      pilicense="any", format="json", formatversion=2)
    pages = web_json(server, **parameters, titles=text, redirects=1).get("query", {}).get("pages", [])
    if not any(page.get("thumbnail") for page in pages):
        result = web_json(server, **parameters, generator="search", gsrsearch=text + " video game", gsrlimit=5)
        pages = sorted(result.get("query", {}).get("pages", []), key=lambda page: page.get("index", 0))
    urls = [(page["title"] + " · Wikipédia", page["thumbnail"]["source"])
            for page in pages if page.get("thumbnail")]
    return web_art(urls, ("upload.wikimedia.org", "thumb.wikimedia.org"))


@lru_cache(maxsize=1)
def art_font():
    try:
        path = run("fc-match", "-f", "%{file}", "OpenMono", timeout=2).strip()
        return ImageFont.truetype(path, 12)
    except (OSError, RuntimeError, subprocess.SubprocessError):
        return ImageFont.load_default(size=12)


@lru_cache(maxsize=1)
def art_glyphs():
    font = art_font()
    width = max(1, round(font.getlength("M")))
    height = 11
    shapes = []
    for char in GLYPHS:
        glyph = Image.new("L", (width, height))
        ImageDraw.Draw(glyph).text((0, height - 2), char, font=font, fill=255, anchor="ls")
        shapes.append(glyph)
    return width, height, shapes


def ascii_art(image, width, height, scale_factor=1):
    """Supersample the glyph grid, then render it at the output scale."""
    width, height = min(1100, max(1, width)), min(800, max(1, height))
    cell_width, cell_height, shapes = art_glyphs()
    cols, rows = max(1, width * 2 // cell_width), max(1, height * 2 // cell_height)
    rgba = image.convert("RGBA")
    alpha = rgba.getchannel("A")
    crop = alpha.getbbox()
    output_size = width * min(2, scale_factor), height * min(2, scale_factor)
    if crop is None:
        return Image.new("RGBA", output_size)
    canvas = Image.new("RGBA", (width * 2, height * 2))
    rgba = rgba.crop(crop)
    alpha_histogram = rgba.getchannel("A").histogram()
    resample = Image.Resampling.LANCZOS
    if sum(alpha_histogram[:32]) > rgba.width * rgba.height * .08:
        # Leave the transparent space around the artwork's silhouette intact.
        scale = min(cols * cell_width / rgba.width, rows * cell_height / rgba.height)
        cols = max(1, round(rgba.width * scale / cell_width))
        rows = max(1, round(rgba.height * scale / cell_height))
        samples = rgba.resize((cols, rows), resample)
    else:
        fitted = ImageOps.fit(rgba, (cols * cell_width, rows * cell_height), resample)
        samples = fitted.resize((cols, rows), resample)

    alpha = samples.getchannel("A")
    samples = samples.convert("RGB").filter(ImageFilter.UnsharpMask(radius=.65, percent=40, threshold=5))
    samples.putalpha(alpha)
    start_x = (canvas.width - cols * cell_width) // 2
    start_y = (canvas.height - rows * cell_height) // 2
    for index, (red, green, blue, opacity) in enumerate(samples.get_flattened_data()):
        if opacity < 26:
            continue
        light = (red * .2126 + green * .7152 + blue * .0722) / 255
        density = min(len(GLYPHS) - 1, 2 + round(light ** .78 * (len(GLYPHS) - 3)))
        # Lift shadows to keep the glyphs legible over the glass.
        rgb = tuple(round(255 * (.18 + .82 * (value / 255) ** .82))
                    for value in (red, green, blue))
        ink = Image.new("RGBA", (cell_width, cell_height), (*rgb, 255))
        ink.putalpha(shapes[density])
        canvas.paste(ink, (start_x + index % cols * cell_width, start_y + index // cols * cell_height))
    if canvas.size != output_size:
        canvas = canvas.resize(output_size, resample)
    # Make the bodies of the strokes opaque while smoothing their edges.
    ink_alpha = canvas.getchannel("A").point(lambda coverage: min(255, round(coverage * 255 / 112)))
    canvas.putalpha(ink_alpha)
    return canvas


def application_id(card_id):
    if not re.fullmatch(r"[0-9a-f]{24}", card_id):
        raise ValueError("Identificador de widget inválido.")
    return APP_PREFIX + card_id


def snapshot(card_id):
    windows = json.loads(run("umbriel", "windows", "--json"))
    window = next((item for item in windows if item["app_id"] == application_id(card_id)), None)
    if not window or not window["floating"] or window["fullscreen"] or window["maximized"]:
        raise RuntimeError("Deixe o widget em uma janela flutuante antes de fixar.")
    outputs = json.loads(run("umbriel", "outputs", "--json"))
    output = next((item for item in outputs if item["name"] == window["output"] and item["enabled"]), None)
    workspaces = json.loads(run("umbriel", "workspaces", "--json"))
    workspace = next((item for item in workspaces if item["id"] == window["workspace"]), None)
    if not output or not workspace:
        raise RuntimeError("Não encontrei o monitor ou workspace do widget.")
    origin = output["position"]
    return {
        "output": output["name"], "workspace": workspace["name"] if workspace["named"] else workspace["index"],
        "x": window["x"] - origin["x"], "y": window["y"] - origin["y"],
        "width": window["w"], "height": window["h"],
    }


def saved_cards():
    try:
        with RULES.open() as file:
            for line in file:
                if line.startswith(META):
                    return json.loads(line[len(META):])
    except FileNotFoundError:
        pass
    return {}


def rules_text(cards):
    output = [
        "# Widgets ASCII do Nagara. Gerado pelo menu do widget.", META + json.dumps(cards),
        "", "[[window_rule]]",
        'match.app_id = "^local[.]nagara[.]AsciiCard[.]c[0-9a-f]{24}$"',
        "default_floating = true",
        "default_floating_size_px = { width = 334, height = 214 }",
        "opacity = 1.0", "blur = true", "corner_radius = 7",
    ]
    for card_id, card in cards.items():
        geometry = card["geometry"]
        pattern = "^" + application_id(card_id).replace(".", "[.]") + "$"
        output.extend((
            "", "[[window_rule]]", "match.app_id = " + json.dumps(pattern),
            "default_output = " + json.dumps(geometry["output"]),
            "default_workspace = " + json.dumps(geometry["workspace"], ensure_ascii=False),
            "default_focused = false", "default_floating = true",
            f'default_floating_size_px = {{ width = {geometry["width"]}, height = {geometry["height"]} }}',
            f'default_position = {{ x = {geometry["x"]}, y = {geometry["y"]}, anchor = "top_left" }}',
        ))
    return "\n".join(output) + "\n"


def atomic_write(path, payload, verify=None):
    with tempfile.NamedTemporaryFile(dir=path.parent, prefix="." + path.name, delete=False) as file:
        temporary = Path(file.name)
        try:
            file.write(payload)
            file.flush()
            if verify:
                verify(temporary)
            temporary.replace(path)
        finally:
            temporary.unlink(missing_ok=True)


def save_card(card_id, application=None, image=None, geometry=None, *, ascii_enabled=True):
    application_id(card_id)
    keep = application is not None or image is not None
    with (DIRECTORY / ".widgets.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        cards = saved_cards()
        before = cards.get(card_id)
        old_art = ART / before["art"] if before and before.get("art") else None
        staged = None
        created = False
        if not keep:
            if not before:
                return False
            cards.pop(card_id)
        else:
            if geometry is None:
                if not before:
                    raise RuntimeError("Fixe o widget antes de salvar uma nova arte.")
                geometry = before["geometry"]
            if image:
                payload = encode_image(image)
                hashpart = hashlib.sha256(payload).hexdigest()[:20]
                staged = ART / f"{card_id}-{hashpart}.png"
                if not staged.is_file():
                    ART.mkdir(mode=0o700, exist_ok=True)
                    atomic_write(staged, payload)
                    created = True
            cards[card_id] = {
                "application": application.data() if application else None,
                "geometry": geometry,
                "art": staged.name if staged else None,
                "ascii": ascii_enabled,
            }
        try:
            atomic_write(RULES, rules_text(cards).encode(),
                         lambda path: run("umbriel", "config", "validate", "-c", path))
        except BaseException:
            if created:
                staged.unlink(missing_ok=True)
            raise
        if old_art and old_art != staged and old_art.parent == ART and old_art.name.startswith(card_id + "-"):
            old_art.unlink(missing_ok=True)
    return keep
