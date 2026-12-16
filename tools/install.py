"""Install the user profile or update an existing Nagara desktop."""

import argparse
import fcntl
import hashlib
import json
import os
from pathlib import Path
import shlex
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parent.parent
PAYLOAD = ROOT / "payload"
HOME = Path.home()
CONFIG = Path(os.environ.get("XDG_CONFIG_HOME") or HOME / ".config")
STATE = Path(os.environ.get("XDG_STATE_HOME") or HOME / ".local/state") / "nagara-shell"
BIN = Path(os.environ.get("NAGARA_BIN_DIR") or HOME / ".local/bin")
DATA = Path(os.environ.get("XDG_DATA_HOME") or HOME / ".local/share")
MANIFEST = STATE / "manifest.json"


def digest(data):
    return hashlib.sha256(data).hexdigest()


def atomic_write(path, data, mode=0o644):
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as stream:
        temporary = Path(stream.name)
        try:
            stream.write(data)
            stream.flush()
            temporary.chmod(mode)
            temporary.replace(path)
        finally:
            temporary.unlink(missing_ok=True)


def rendered_payload(adopting, cli):
    actions = {name: json.dumps(f"spawn {shlex.quote(str(cli))} {name.lower()}") for name in
               ("LAUNCHER", "PANEL", "SETTINGS", "CLIPBOARD")}
    tokens = {"@CONFIG@": str(CONFIG), "@COMMAND@": shlex.quote(str(cli)),
              "@SESSION@": json.dumps(f"{shlex.quote(str(cli))} session"),
              "@COLORS@": json.dumps(str(CONFIG / "umbriel/nagara-colors.toml")),
              "@WIDGETS@": json.dumps(str(CONFIG / "nagara-widgets/widgets.toml")),
              "@ANIMATION@": json.dumps(str(CONFIG / "umbriel/notification-slide/effect.toml")),
              "@WALLPAPER@": json.dumps(f"spawn {shlex.quote(str(cli))} theme wallpaper"),
              **{f"@{name}@": value for name, value in actions.items()}}
    items = {}
    for source in sorted(PAYLOAD.rglob("*")):
        if not source.is_file() or "__pycache__" in source.parts or source.suffix == ".c":
            continue
        relative = source.relative_to(PAYLOAD)
        if adopting and relative.parts[0] not in ("nagara-panel", "nagara-widgets"):
            continue
        data = source.read_text()
        if relative == Path("waybar/nagara.json"):
            bar = json.loads(data)
            bar["clock"]["on-click"] = tokens["@COMMAND@"] + " panel"
            bar["custom/notificacoes"]["on-click"] = tokens["@COMMAND@"] + " notifications"
            for key in ("cffi/borda", "cffi/minimizadas"):
                bar[key]["module_path"] = bar[key]["module_path"].replace("@CONFIG@", str(CONFIG))
            data = json.dumps(bar, ensure_ascii=False, indent=2) + "\n"
        else:
            for token, value in tokens.items():
                data = data.replace(token, value)
        items[CONFIG / relative] = (data.encode(), 0o644)
    if not adopting:
        for name in ("borda.so.1", "minimizadas.so.2"):
            path = ROOT / "build" / name
            if not path.is_file():
                subprocess.run(["make", "-C", ROOT], check=True)
            items[CONFIG / "waybar" / name] = (path.read_bytes(), 0o755)
    return items


def activate(items, adopt):
    previous = json.loads(MANIFEST.read_text()) if MANIFEST.is_file() else {}
    changed = {}
    for path, (data, mode) in items.items():
        if path.is_symlink() or (path.exists() and not path.is_file()):
            raise ValueError(f"Destino fora do perfil gerenciado: {path}")
        original = path.read_bytes() if path.is_file() else None
        if original == data:
            continue
        component = path.parent in (CONFIG / "nagara-panel", CONFIG / "nagara-widgets")
        first_adoption = adopt and component and str(path) not in previous
        if original is not None and previous.get(str(path)) != digest(original) and not first_adoption:
            raise ValueError(f"Conflito com configuração local: {path}")
        changed[path] = (data, mode, original, path.stat().st_mode & 0o777 if original is not None else mode)
    if not changed:
        return 0
    backup = Path(tempfile.mkdtemp(prefix="backup-", dir=STATE))
    index = {}
    for n, (path, (_, _, original, mode)) in enumerate(changed.items()):
        if original is not None:
            (backup / str(n)).write_bytes(original)
        index[str(path)] = {"backup": str(n) if original is not None else None, "mode": mode}
    (backup / "index.json").write_text(json.dumps(index, indent=2) + "\n")
    applied = []
    try:
        for path, (data, mode, _, _) in changed.items():
            atomic_write(path, data, mode)
            applied.append(path)
        current = {**previous, **{str(path): digest(data) for path, (data, _) in items.items()}}
        atomic_write(MANIFEST, (json.dumps(current, indent=2) + "\n").encode(), 0o600)
    except OSError:
        for path in reversed(applied):
            _, _, original, mode = changed[path]
            if original is None:
                path.unlink()
            else:
                atomic_write(path, original, mode)
        raise
    print(f"Arquivos atualizados: {len(changed)}. Backup: {backup}")
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=("install", "adopt"))
    args = parser.parse_args()
    adopt = args.mode == "adopt"
    if adopt and not (HOME / "Work/umbriel-nagara/bar.json").is_file():
        raise ValueError("O perfil Nagara existente não foi encontrado.")
    STATE.mkdir(parents=True, exist_ok=True, mode=0o700)
    cli = BIN / "nagara"
    # Pacman owns the system command. Source installations use a user wrapper.
    packaged = ROOT == Path("/usr/share/nagara")
    if packaged:
        cli = Path("/usr/bin/nagara")
    with (STATE / "install.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        items = rendered_payload(adopt, cli)
        if not packaged:
            wrapper = f"#!/bin/sh\nexec {shlex.quote(str(ROOT / 'nagara'))} \"$@\"\n"
            items[cli] = (wrapper.encode(), 0o755)
        if not adopt:
            command = json.dumps(str(cli).replace("%", "%%"))
            entry = ("[Desktop Entry]\nType=Application\nName=Configurações do Nagara\n"
                     f"Exec={command} settings\nIcon=preferences-system\n"
                     "Categories=Settings;DesktopSettings;\n")
            items[DATA / "applications/local.nagara.Settings.desktop"] = (entry.encode(), 0o644)
            for relative in ("umbriel/nagara-colors.toml", "nagara-widgets/widgets.toml", "mako/nagara-colors", "waybar/colors.css"):
                path = CONFIG / relative
                if not path.exists():
                    items[path] = ((ROOT / "defaults" / relative).read_bytes(), 0o644)
        return activate(items, adopt)


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        print(error, file=sys.stderr)
        raise SystemExit(1)
