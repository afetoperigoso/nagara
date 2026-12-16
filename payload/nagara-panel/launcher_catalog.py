"""Installed and user-defined entries in the Nagara launcher."""

from dataclasses import dataclass
import os
from pathlib import Path
import re
import shlex
import stat
from uuid import uuid4

import gi

gi.require_version("GioUnix", "2.0")
from gi.repository import Gio, GioUnix, GLib

import preferences as prefs
from settings_widgets import folded


KINDS = {
    "file": "Arquivo",
    "flatpak": "Flatpak",
    "command": "Comando",
}


@dataclass
class Entry:
    id: str
    name: str
    icon: Gio.Icon
    detail: str
    desktop: GioUnix.DesktopAppInfo | None = None
    shortcut: dict | None = None
    hidden: bool = False

    @property
    def terms(self):
        desktop = self.desktop
        metadata = (desktop.get_generic_name(), desktop.get_description(),
                    desktop.get_executable(), *(desktop.get_keywords() or ())) if desktop else ()
        return folded(" ".join(filter(None, (self.name, self.id, self.detail, *metadata))))

    def launch(self, context):
        if self.desktop:
            launch_desktop(self.desktop, context)
            return
        target = self.shortcut["target"]
        kind = self.shortcut["kind"]
        directory = None
        if kind == "flatpak":
            argv = ["flatpak", "run", target]
        elif kind == "command":
            argv = shlex.split(target)
        else:
            path = Path(target)
            if not path.is_file():
                raise ValueError("O arquivo do atalho foi movido ou removido.")
            if path.suffix.lower() == ".desktop":
                desktop = desktop_entry(str(path), from_path=True)
                if not desktop:
                    raise ValueError("Não foi possível ler esse arquivo .desktop.")
                launch_desktop(desktop, context)
                return
            argv = ["wine", target] if path.suffix.lower() == ".exe" else [target]
            directory = path.parent
        launcher = Gio.SubprocessLauncher.new(Gio.SubprocessFlags.NONE)
        if directory:
            launcher.set_cwd(str(directory))
        launcher.spawnv(argv)


def desktop_entry(target, from_path=False):
    constructor = GioUnix.DesktopAppInfo.new_from_filename if from_path else GioUnix.DesktopAppInfo.new
    try:
        return constructor(target)
    except TypeError:
        # PyGObject raises when the desktop entry constructor returns NULL.
        return None


def launch_desktop(app, context):
    if app.get_boolean("Terminal") and not GLib.find_program_in_path("xdg-terminal-exec"):
        desktop = GLib.KeyFile()
        desktop.load_from_file(app.get_filename(), GLib.KeyFileFlags.KEEP_TRANSLATIONS)
        desktop.set_boolean("Desktop Entry", "Terminal", False)
        desktop.set_boolean("Desktop Entry", "DBusActivatable", False)
        desktop.set_string("Desktop Entry", "Exec", "kitty -- " + app.get_string("Exec"))
        app = GioUnix.DesktopAppInfo.new_from_keyfile(desktop)
    if not app or not app.launch([], context):
        raise ValueError("O sistema não conseguiu iniciar esse aplicativo.")


def shortcuts(data):
    values = data.get("shortcuts", [])
    if not isinstance(values, list):
        return []
    return [item for item in values if isinstance(item, dict)
            and all(isinstance(item.get(key), str) and item[key] for key in ("id", "name", "target"))
            and isinstance(item.get("kind"), str) and item["kind"] in KINDS]


def hidden_apps(data):
    values = data.get("hidden_apps", [])
    return {value for value in values if isinstance(value, str)} if isinstance(values, list) else set()


def catalog(include_hidden=False):
    data = prefs.read_launcher_data()
    hidden = hidden_apps(data)
    entries = []
    for app in Gio.AppInfo.get_all():
        if not isinstance(app, GioUnix.DesktopAppInfo) or not app.should_show() or not app.get_id():
            continue
        app_id = app.get_id()
        if app_id not in hidden or include_hidden:
            entries.append(Entry(app_id, app.get_display_name(),
                                 app.get_icon() or Gio.ThemedIcon.new("application-x-executable"),
                                 "Flatpak" if app.get_string("X-Flatpak") else "Instalado no sistema",
                                 desktop=app, hidden=app_id in hidden))
    for item in shortcuts(data):
        icon_path = item.get("icon")
        if isinstance(icon_path, str) and Path(icon_path).is_file():
            icon = Gio.FileIcon.new(Gio.File.new_for_path(icon_path))
        else:
            desktop = None
            if item["kind"] == "file" and item["target"].lower().endswith(".desktop"):
                desktop = desktop_entry(item["target"], from_path=True)
            elif item["kind"] == "flatpak":
                desktop = desktop_entry(item["target"] + ".desktop")
            icon = desktop.get_icon() if desktop else None
            if not icon:
                theme = [item["target"]] if item["kind"] == "flatpak" else []
                icon = Gio.ThemedIcon.new_from_names([*theme, "application-x-executable"])
        entries.append(Entry(item["id"], item["name"], icon, item["target"], shortcut=item))
    return sorted(entries, key=lambda item: (folded(item.name), item.id))


def set_hidden(app_id, hidden):
    def change(data):
        current = hidden_apps(data)
        (current.add if hidden else current.discard)(app_id)
        data["hidden_apps"] = sorted(current)
    prefs.update_launcher_data(change)


def remove_shortcut(shortcut_id):
    def change(data):
        data["shortcuts"] = [item for item in shortcuts(data) if item["id"] != shortcut_id]
    prefs.update_launcher_data(change)


def add_shortcut(kind, name, target, icon_path=None, allow_execute=False):
    name, target = name.strip(), target.strip()
    if kind not in KINDS or not target:
        raise ValueError("Informe o destino do atalho.")
    if kind == "file":
        path = Path(target).expanduser().absolute()
        if not path.is_file():
            raise ValueError("Escolha um arquivo existente.")
        target = str(path)
        suffix = path.suffix.lower()
        if suffix == ".desktop":
            desktop = desktop_entry(target, from_path=True)
            if not desktop:
                raise ValueError("Esse arquivo .desktop não pôde ser lido.")
            name = name or desktop.get_display_name()
        elif suffix == ".exe":
            if not GLib.find_program_in_path("wine"):
                raise ValueError("Esse arquivo .exe precisa do Wine.")
        elif not os.access(path, os.X_OK):
            if not allow_execute:
                raise ValueError("Marque a opção para permitir a execução desse arquivo.")
            path.chmod(stat.S_IMODE(path.stat().st_mode) | stat.S_IXUSR)
            if not os.access(path, os.X_OK):
                raise ValueError("Esse local não permite executar o arquivo.")
        name = name or path.stem
    elif kind == "flatpak":
        if not re.fullmatch(r"[A-Za-z_][\w-]*(?:\.[A-Za-z_][\w-]*){2,}", target, flags=re.ASCII):
            raise ValueError("Informe o ID do Flatpak, como org.mozilla.firefox.")
        if not GLib.find_program_in_path("flatpak"):
            raise ValueError("O Flatpak não está disponível nesta sessão.")
        try:
            ref = prefs.run("flatpak", "info", "--show-ref", target)
        except RuntimeError as error:
            raise ValueError("Esse Flatpak não está instalado.") from error
        if not ref.startswith("app/"):
            raise ValueError("Esse ID não é de um aplicativo Flatpak.")
        desktop = desktop_entry(target + ".desktop")
        if not name and not icon_path and desktop and desktop.should_show():
            app_id = desktop.get_id()
            if app_id in hidden_apps(prefs.read_launcher_data()):
                set_hidden(app_id, False)
            return app_id
        name = name or target.rsplit(".", 1)[-1]
    else:
        argv = shlex.split(target)
        if not argv or not GLib.find_program_in_path(argv[0]):
            raise ValueError("O comando precisa começar com um programa executável.")
        name = name or Path(argv[0]).name
    item = {"id": "custom-" + uuid4().hex, "kind": kind, "name": name, "target": target}
    if icon_path:
        item["icon"] = icon_path

    def change(data):
        data["shortcuts"] = [*shortcuts(data), item]
    prefs.update_launcher_data(change)
    return item["id"]
