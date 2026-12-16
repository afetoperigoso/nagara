"""System settings used by the Nagara settings window."""
from pathlib import Path
import fcntl
import json
import os
import re
import signal
import stat
import subprocess
import tempfile
import tomllib

from runtime import BAR_CONFIG, CLI, CONFIG, HOME
from theme import PALETTE


UMBRIEL = CONFIG / "umbriel/config.toml"
MAKO = CONFIG / "mako/config"
DESKTOP_STATE = PALETTE.parent.parent / "settings.json"
EOS_THEME = CLI


def run(*command, timeout=4):
    result = subprocess.run(command, capture_output=True, text=True, timeout=timeout)
    if result.returncode:
        message = result.stderr.strip() or result.stdout.strip() or f"{Path(command[0]).name} falhou"
        raise RuntimeError(message)
    return result.stdout.strip()


def theme_state():
    try:
        state = json.loads(DESKTOP_STATE.read_text())
        wallpaper = Path(state.get("wallpaper", "").replace("__HOME__", str(HOME)))
        return state.get("theme", "nagara"), wallpaper if wallpaper.is_file() else None
    except (OSError, ValueError):
        return "nagara", None


def replace_checked(path, original, content, validate=None):
    if original == content:
        return False
    with tempfile.NamedTemporaryFile(dir=path.parent, prefix=f".{path.name}.", delete=False) as staged:
        temporary = Path(staged.name)
        try:
            staged.write(content.encode())
            staged.flush()
            temporary.chmod(stat.S_IMODE(path.stat().st_mode))
            if validate:
                validate(temporary)
            if path.read_text() != original:
                raise RuntimeError("A configuração mudou. Abra a seção novamente e tente outra vez.")
            os.replace(temporary, path)
        finally:
            temporary.unlink(missing_ok=True)
    return True


def validate_umbriel(candidate):
    result = subprocess.run(("umbriel", "config", "validate", "--json", "-c", candidate),
                            capture_output=True, text=True, timeout=4)
    try:
        report = json.loads(result.stdout)
    except ValueError as error:
        raise RuntimeError(result.stderr.strip() or "Não foi possível validar a configuração.") from error
    if result.returncode or not report["valid"]:
        message = next((item["message"] for item in report.get("diagnostics", [])),
                       "O Umbriel rejeitou a configuração.")
        if "(bad chord)" in message:
            message = "O Umbriel não reconheceu essa combinação de teclas."
        raise RuntimeError(message)


def write_umbriel(path, original, lines):
    replace_checked(path, original, "".join(lines), validate_umbriel)


def section_bounds(lines, headers):
    start = next((i for i, item in enumerate(lines)
                  if item.split("#", 1)[0].strip() in headers), None)
    if start is None:
        return None, len(lines)
    end = next((i for i in range(start + 1, len(lines))
                if lines[i].lstrip().startswith("[")), len(lines))
    return start, end


def update_value(lines, section, key, value, aliases=()):
    start, end = section_bounds(lines, (f"[{section}]", *aliases))
    line = f"{key} = {json.dumps(value)}"
    if start is None:
        end = next((i for i, item in enumerate(lines)
                    if item.strip().startswith(f"[{section}.")), len(lines))
        lines[end:end] = [f"\n[{section}]\n", line + "\n"]
        return
    index = next((i for i in range(start + 1, end)
                  if re.match(rf"\s*{re.escape(key)}\s*=", lines[i])), None)
    if index is None:
        lines.insert(start + 1, line + "\n")
    else:
        trailing = re.search(r"\s+#.*$", lines[index].rstrip("\n"))
        lines[index] = line + (trailing[0] if trailing else "") + "\n"


def set_umbriel(section, key, value):
    path = UMBRIEL.resolve(strict=True)
    original = path.read_text()
    lines = original.splitlines(keepends=True)
    update_value(lines, section, key, value)
    write_umbriel(path, original, lines)


def window_options():
    try:
        return tomllib.loads(UMBRIEL.read_text())
    except (OSError, ValueError):
        return {}


def window_settings():
    config = window_options()
    return (config.get("appearance", {}).get("corner_radius", 5),
            config.get("layout", {}).get("gap", 8),
            config.get("animation", {}).get("enabled", True))


OPENING_MODES = {
    "layout": ("Seguir o layout", None),
    "floating": ("Janela flutuante", "default_floating"),
    "maximized": ("Maximizada com margens", "default_maximize"),
    "edges": ("Maximizada até as bordas", "default_maximize_to_edges"),
    "fullscreen": ("Tela cheia", "default_fullscreen"),
}
OPENING_RULE = re.compile(r"^# BEGIN NAGARA OPENING ([a-z]+)\n.*?^# END NAGARA OPENING\n\n",
                          re.MULTILINE | re.DOTALL)


def opening_mode():
    try:
        match = OPENING_RULE.search(UMBRIEL.read_text())
    except OSError:
        return "layout"
    return match[1] if match and match[1] in OPENING_MODES else "layout"


def set_opening_mode(mode):
    _, key = OPENING_MODES[mode]
    path = UMBRIEL.resolve(strict=True)
    original = path.read_text()
    text = OPENING_RULE.sub("", original)
    if key is not None:
        rules = [f"# BEGIN NAGARA OPENING {mode}", "[[window_rule]]",
                 "match.is_dialog = false", f"{key} = true"]
        if mode == "floating":
            rules.extend(("default_floating_size = { width = 0.70, height = 0.70 }",
                          'default_position = { x = 0, y = 0, anchor = "center" }'))
        placement = {option for _, option in OPENING_MODES.values() if option}
        placement.update(("default_floating_size_px", "default_position", "default_scratchpad",
                          "default_scrolling_extent", "default_scrolling_extent_px"))
        identities = {"app_id", "title", "xdg_tag", "content_type"}
        for existing in tomllib.loads(text).get("window_rule", []):
            selectors = existing.get("match", {})
            if identities.intersection(selectors) and placement.intersection(existing) and key not in existing:
                rules.extend(("", "[[window_rule]]"))
                rules.extend(f"match.{selector} = {json.dumps(value, ensure_ascii=False)}"
                             for selector, value in selectors.items())
                rules.append(f"{key} = false")
        rules.extend(("# END NAGARA OPENING", "", ""))
        first = re.search(r"^[ \t]*\[\[window_rule\]\]", text, re.MULTILINE)
        if first:
            text = text[:first.start()] + "\n".join(rules) + text[first.start():]
        else:
            text += "\n".join(rules)
    replace_checked(path, original, text, validate_umbriel)


BORDER_COLOR = CONFIG / "nagara-panel/border-color"


def border_color():
    try:
        value = BORDER_COLOR.read_text().strip()
    except OSError:
        return ""
    return value if re.fullmatch(r"#[0-9a-fA-F]{6}", value) else ""


def set_border_color(value):
    if value and not re.fullmatch(r"#[0-9a-fA-F]{6}", value):
        raise ValueError("Cor de borda inválida.")
    if value == border_color():
        return
    BORDER_COLOR.touch(exist_ok=True)
    original = BORDER_COLOR.read_text()
    updated = value.lower() + "\n"
    if replace_checked(BORDER_COLOR, original, updated):
        try:
            run(EOS_THEME, "theme", "refresh", timeout=15)
        except (OSError, RuntimeError, subprocess.SubprocessError):
            replace_checked(BORDER_COLOR, updated, original)
            raise


def connected_outputs():
    return {item["name"]: item for item in json.loads(run("umbriel", "outputs", "--json"))
            if item.get("enabled") and item.get("position") and item.get("logical_size")}


def output_positions(outputs):
    return {name: (output["position"]["x"], output["position"]["y"])
            for name, output in outputs.items()}


def check_layout(outputs, positions):
    names = list(positions)
    neighbors = {name: set() for name in names}
    for index, name in enumerate(names):
        x, y = positions[name]
        size = outputs[name]["logical_size"]
        for other in names[index + 1:]:
            ox, oy = positions[other]
            other_size = outputs[other]["logical_size"]
            horizontal = min(x + size["width"], ox + other_size["width"]) - max(x, ox)
            vertical = min(y + size["height"], oy + other_size["height"]) - max(y, oy)
            if horizontal > 0 and vertical > 0:
                raise RuntimeError("Os monitores estão sobrepostos. Alinhe uma borda de cada tela.")
            if (horizontal == 0 and vertical > 0) or (vertical == 0 and horizontal > 0):
                neighbors[name].add(other)
                neighbors[other].add(name)
    reached = set(names[:1])
    pending = list(reached)
    while pending:
        current = pending.pop()
        unseen = neighbors[current] - reached
        reached.update(unseen)
        pending.extend(unseen)
    if len(reached) != len(names):
        raise RuntimeError("Encoste as bordas dos monitores para o ponteiro poder atravessar.")


def save_outputs(before, positions):
    outputs = connected_outputs()
    if output_positions(outputs) != before:
        raise RuntimeError("A disposição mudou. Recarregue a lista de monitores e tente de novo.")
    check_layout(outputs, positions)
    path = UMBRIEL.resolve(strict=True)
    original = path.read_text()
    config = tomllib.loads(original).get("output", {})
    lines = original.splitlines(keepends=True)
    for name, (x, y) in positions.items():
        if positions[name] == before[name]:
            continue
        identity = outputs[name].get("config_name")
        section = next((candidate for candidate in (identity, name) if candidate in config), name)
        update_value(lines, f"output.{json.dumps(section)}", "position", [x, y],
                     (f"[output.{section}]", f"[output.'{section}']"))
    write_umbriel(path, original, lines)


def shortcut_bindings():
    return window_options().get("keybinds", {})


def normalize_shortcut(shortcut):
    parts = [part.strip() for part in shortcut.strip().split("+")]
    order = ("Mod", "Ctrl", "Alt", "Shift", "Super", "Logo", "Mod2", "Mod3", "Mod5")
    aliases = {part.casefold(): part for part in order}
    aliases.update(control="Ctrl", super="Mod", logo="Mod", meta="Mod")
    mods = [aliases.get(part.casefold()) for part in parts[:-1]]
    if (not re.fullmatch(r"[a-zA-Z0-9_]+", parts[-1]) or None in mods
            or len(mods) != len(set(mods))):
        raise ValueError("Use um formato como Super+Shift+J, Ctrl+F2 ou Print.")
    key = parts[-1]
    if len(key) == 1:
        key = key.upper()
    return "+".join([part for part in order if part in mods] + [key])


def shortcut_id(chord):
    prefix, separator, keys = chord.rpartition(",")
    return prefix + separator + normalize_shortcut(keys).casefold()


def shortcut_line(lines, start, end, chord):
    rule = re.compile(r"""\s*(?:"([^"]+)"|'([^']+)'|([A-Za-z0-9_-]+))\s*=(.*)""")
    for index in range(start + 1, end):
        match = rule.match(lines[index])
        if match and (match[1] or match[2] or match[3]) == chord:
            return index, match[4]
    raise RuntimeError("Não foi possível localizar a linha desse atalho.")


def save_shortcut(previous, combination, action, expected):
    path = UMBRIEL.resolve(strict=True)
    original = path.read_text()
    bindings = tomllib.loads(original).get("keybinds", {})
    if previous and bindings.get(previous) != expected:
        raise RuntimeError("O atalho mudou. Recarregue a lista e tente de novo.")
    prefix = previous.rsplit(",", 1)[0] + "," if previous and "," in previous else ""
    chord = prefix + normalize_shortcut(combination)
    equivalent = shortcut_id(chord)
    for current in bindings:
        if current == previous:
            continue
        try:
            duplicate = shortcut_id(current) == equivalent
        except ValueError:
            duplicate = current.casefold() == chord.casefold()
        if duplicate:
            raise RuntimeError(f"Essa combinação já está em uso por {current.replace('Mod+', 'Super+')}.")
    lines = original.splitlines(keepends=True)
    start, end = section_bounds(lines, ("[keybinds]",))
    if start is None:
        lines.extend(("\n[keybinds]\n", f"{json.dumps(chord)} = {json.dumps(action)}\n"))
    elif previous is None:
        lines.insert(end, f"{json.dumps(chord)} = {json.dumps(action)}\n")
    else:
        index, value = shortcut_line(lines, start, end, previous)
        lines[index] = f"{json.dumps(chord)} ={value}\n"
    write_umbriel(path, original, lines)


def delete_shortcut(chord, expected):
    path = UMBRIEL.resolve(strict=True)
    original = path.read_text()
    bindings = tomllib.loads(original).get("keybinds", {})
    if chord not in bindings or bindings[chord] != expected:
        raise RuntimeError("O atalho mudou. Recarregue a lista e tente de novo.")

    lines = original.splitlines(keepends=True)
    start, end = section_bounds(lines, ("[keybinds]",))
    if start is None:
        raise RuntimeError("Não foi possível localizar a seção de atalhos.")
    index, _value = shortcut_line(lines, start, end, chord)
    del lines[index]
    write_umbriel(path, original, lines)


def wireplumber_setting(key):
    output = run("wpctl", "settings", key)
    line = next((item for item in output.splitlines() if item.startswith("Value: ")), "")
    if not line:
        raise RuntimeError("O WirePlumber não informou esse ajuste.")
    return json.JSONDecoder().raw_decode(line.removeprefix("Value: ").lstrip())[0]


def set_wireplumber_setting(key, value):
    run("wpctl", "settings", "--save", key, json.dumps(value))


def audio_devices(kind):
    devices = json.loads(run("pactl", "-f", "json", "list", f"{kind}s"))
    return [device for device in devices if not device["name"].endswith(".monitor")]


def audio_streams():
    return json.loads(run("pactl", "-f", "json", "list", "sink-inputs"))


def audio_snapshot():
    return (audio_devices("sink"), audio_devices("source"), run("pactl", "get-default-sink"),
            run("pactl", "get-default-source"), audio_streams())


def audio_app(stream):
    properties = stream["properties"]
    name = properties.get("application.name")
    return (properties.get("application.id") or "", name) if name else None


def output_choices(app, devices):
    discord = any("discord" in identity.casefold() for identity in app)
    return [device for device in devices if device["name"] != "sunshine_game" or not discord]


def move_application(app, device):
    available = {item["name"]: item["index"] for item in output_choices(app, audio_devices("sink"))}
    if device not in available:
        raise RuntimeError("Essa saída não está disponível para o aplicativo.")
    active = [stream for stream in audio_streams() if audio_app(stream) == app]
    if not active:
        raise RuntimeError("O aplicativo parou de reproduzir áudio. Atualize a lista.")
    for stream in active:
        if stream["sink"] != available[device]:
            run("pactl", "move-sink-input", str(stream["index"]), device)


def change_audio_stream(index, serial, operation, value):
    streams = audio_streams()
    if not any(stream["index"] == index and stream["properties"].get("object.serial") == serial
               for stream in streams):
        raise RuntimeError("O aplicativo encerrou esse fluxo. Atualize a lista.")
    run("pactl", f"set-sink-input-{operation}", str(index), value)


def mako_option(name, default):
    try:
        header = MAKO.read_text().split("\n[", 1)[0]
    except OSError:
        return default
    match = re.search(rf"^{re.escape(name)}=([^\n]*)$", header, re.M)
    if not match:
        return default
    if isinstance(default, int):
        try:
            return int(match[1])
        except ValueError:
            return default
    return match[1].strip()


def notification_timeout():
    return round(mako_option("default-timeout", 30000) / 1000)


def reload_mako(original, updated):
    path = MAKO.resolve(strict=True)
    if replace_checked(path, original, updated):
        try:
            run("makoctl", "reload")
        except (OSError, RuntimeError, subprocess.SubprocessError):
            replace_checked(path, updated, original)
            raise


def set_mako_option(key, value):
    current = MAKO.read_text()
    header, section, criteria = current.partition("\n[")
    line = f"{key}={value}"
    header, count = re.subn(rf"^{re.escape(key)}=.*$", lambda _match: line, header, count=1, flags=re.M)
    if not count:
        header = header.rstrip("\n") + "\n" + line + "\n"
    reload_mako(current, header + section + criteria)


def set_notification_timeout(seconds):
    set_mako_option("default-timeout", seconds * 1000)


def set_quiet(enabled):
    mode = "nagara-quiet"
    if enabled:
        current = MAKO.read_text()
        header = f"[mode={mode}]"
        if header not in current.splitlines():
            reload_mako(current, current.rstrip("\n") + f"\n\n{header}\ninvisible=1\n")
    run("makoctl", "mode", "-a" if enabled else "-r", mode)
    return enabled


def is_quiet():
    return "nagara-quiet" in run("makoctl", "mode").splitlines()


def audio_level(target):
    data = run("wpctl", "get-volume", target)
    match = re.search(r"Volume: (\d+(?:\.\d+)?)", data)
    if not match:
        raise RuntimeError("PipeWire não informou o volume do dispositivo.")
    return round(float(match[1]) * 100), "[MUTED]" in data


LAUNCHER_CONFIG = CONFIG / "nagara-panel/launcher.json"
LAUNCHER_RANGES = {
    "icon_size": (36, 26, 46),
    "visible_apps": (7, 4, 9),
    "opacity": (76, 50, 100),
    "scroll_speed": (100, 50, 175),
    "animation_duration": (230, 0, 450),
}
LAUNCHER_SWITCHES = {"theme_opacity": True, "search_on_open": False}


def read_launcher_data():
    try:
        raw = json.loads(LAUNCHER_CONFIG.read_text())
    except (OSError, ValueError):
        return {}
    return raw if isinstance(raw, dict) else {}


def launcher_configuration():
    raw = read_launcher_data()
    settings = {}
    for key, (default, low, high) in LAUNCHER_RANGES.items():
        value = raw.get(key)
        settings[key] = min(high, max(low, value)) if type(value) is int else default
    for key, default in LAUNCHER_SWITCHES.items():
        value = raw.get(key)
        settings[key] = value if isinstance(value, bool) else default
    return settings


def set_launcher_value(key, value):
    if key in LAUNCHER_SWITCHES:
        valid = isinstance(value, bool)
    else:
        _, low, high = LAUNCHER_RANGES[key]
        valid = type(value) is int and low <= value <= high
    if not valid:
        raise ValueError("Valor fora do intervalo do lançador.")
    update_launcher_data(lambda settings: settings.update({key: value}))


def update_launcher_data(change):
    # Lock the directory so simultaneous saves read the latest complete settings.
    directory = LAUNCHER_CONFIG.parent
    descriptor = os.open(directory, os.O_RDONLY | os.O_DIRECTORY)
    try:
        fcntl.flock(descriptor, fcntl.LOCK_EX)
        settings = read_launcher_data()
        change(settings)
        with tempfile.NamedTemporaryFile(mode="w", dir=directory, prefix=".launcher-",
                                         delete=False) as staged:
            temporary = Path(staged.name)
        try:
            temporary.write_text(json.dumps(settings, indent=2, ensure_ascii=False) + "\n")
            os.replace(temporary, LAUNCHER_CONFIG)
        finally:
            temporary.unlink(missing_ok=True)
    finally:
        os.close(descriptor)


BAR_STYLE = CONFIG / "waybar/style.css"
BAR_VALUES = {
    "opacity": (rb"(?:window#waybar\s*>\s*box|\.modules-left,\s*\.modules-right)\s*\{[^}]*?background\s*:\s*alpha\(@background,\s*"
                rb"(0(?:\.\d+)?|1(?:\.0+)?)(?=\s*\))", 70),
    "icons": (rb"#custom-painel, #custom-bandeja, #pulseaudio, #custom-notificacoes\s*\{[^}]*\}\s*"
              rb"#custom-bandeja\s*\{[^}]*\}\s*"
              rb"#custom-painel, #pulseaudio, #custom-notificacoes\s*\{[^}]*?font-size:\s*(\d+)(?=px)", 23),
    "workspace_radius": (rb"#workspaces button\s*\{[^}]*?border-radius:\s*(\d+)(?=px)", 3),
}


def bar_value(name):
    pattern, default = BAR_VALUES[name]
    try:
        match = re.search(pattern, BAR_STYLE.read_bytes())
    except OSError:
        return default
    if not match:
        return default
    value = float(match[1])
    return round(value * 100) if name == "opacity" else int(value)


def set_bar_value(name, value):
    pattern, _default = BAR_VALUES[name]
    replacement = (f"{value / 100:.2f}" if name == "opacity" else str(value)).encode()
    set_bar_token(pattern, replacement)


def set_bar_token(pattern, replacement):
    # Waybar listens for a completed write to the watched CSS file.
    # Retain its inode and change only the numeric token.
    with BAR_STYLE.open("r+b", buffering=0) as css:
        fcntl.flock(css, fcntl.LOCK_EX)
        current = css.read()
        matches = list(re.finditer(pattern, current))
        if len(matches) != 1:
            raise RuntimeError("Não encontrei esse ajuste no CSS ativo da Waybar.")
        match = matches[0]
        if match[1] == replacement:
            return
        start, end = match.span(1)
        css.seek(start)
        css.write(replacement if len(replacement) == end - start else replacement + current[end:])
        css.truncate(len(current) - (end - start) + len(replacement))


BAR_MODULES = {
    "modules-left": ("clock",),
    "modules-right": ("group/aplicativos", "pulseaudio", "custom/notificacoes"),
}
BAR_CLOCKS = {
    "time": ("Só a hora", "%H:%M", 60),
    "seconds": ("Hora com segundos", "%H:%M:%S", 1),
    "date": ("Data e hora", "%d/%m · %H:%M", 60),
    "weekday": ("Dia da semana, data e hora", "%a, %d %b · %H:%M", 60),
}


def bar_config():
    return json.loads(BAR_CONFIG.read_text())


def bar_configuration():
    config = bar_config()
    clock_format = config.get("clock", {}).get("format")
    clock = next((key for key, (_, display, _interval) in BAR_CLOCKS.items()
                  if clock_format == "{:" + display + "}"), "time")
    modules = {name: name in config.get(group, []) for group, items in BAR_MODULES.items() for name in items}
    return {"height": config.get("height", 32), "clock": clock, "modules": modules,
            "tray_click": config.get("group/aplicativos", {}).get("drawer", {}).get("click-to-reveal", True)}


def reload_waybar(path):
    status = subprocess.run(("pgrep", "-x", "waybar"), text=True, capture_output=True, timeout=3)
    for pid in status.stdout.split():
        try:
            args = Path(f"/proc/{pid}/cmdline").read_bytes().decode().strip("\0").split("\0")
            index = next((index for index, arg in enumerate(args[:-1]) if arg in ("-c", "--config")), None)
            if index is not None and Path(args[index + 1]).resolve() == path:
                os.kill(int(pid), signal.SIGUSR2)
        except (FileNotFoundError, ProcessLookupError, PermissionError):
            continue


def change_waybar(update):
    path = BAR_CONFIG.resolve(strict=True)
    original = path.read_text()
    config = json.loads(original)
    update(config)
    replacement = json.dumps(config, ensure_ascii=False, indent=2) + "\n"
    if json.loads(original) != config and replace_checked(path, original, replacement):
        reload_waybar(path)


def set_bar_height(value):
    change_waybar(lambda config: config.update(height=value))


def set_bar_clock(key):
    _label, display, interval = BAR_CLOCKS[key]
    change_waybar(lambda config: config.setdefault("clock", {}).update(
        format="{:" + display + "}", interval=interval))


def set_bar_tray_click(enabled):
    change_waybar(lambda config: config["group/aplicativos"]["drawer"].update(
        {"click-to-reveal": enabled}))


def set_bar_module(name, enabled):
    group, order = next((key, items) for key, items in BAR_MODULES.items() if name in items)

    def update(config):
        modules = config[group]
        if enabled and name not in modules:
            successors = order[order.index(name) + 1:]
            position = next((modules.index(item) for item in successors if item in modules), len(modules))
            modules.insert(position, name)
        elif not enabled and name in modules:
            modules.remove(name)

    change_waybar(update)
