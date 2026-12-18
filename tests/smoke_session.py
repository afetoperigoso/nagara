"""Exercise the installed shell in an isolated Wayland session."""

import json
import os
import shutil
from pathlib import Path
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]


def until(callback, label):
    for _ in range(55):
        result = callback()
        if result:
            return result
        time.sleep(0.1)
    raise AssertionError(label)


def test_shell(home):
    config, runtime, state = (home / name for name in ("config", "run", "state"))
    runtime.mkdir(mode=0o700)
    env = {**os.environ, "HOME": str(home), "XDG_RUNTIME_DIR": str(runtime),
           "XDG_CONFIG_HOME": str(config), "XDG_STATE_HOME": str(state),
           "XDG_DATA_HOME": str(home / "data"),
           "XDG_DATA_DIRS": "/usr/share:/usr/local/share",
           "XDG_CACHE_HOME": str(home / "cache"),
           "PYTHONDONTWRITEBYTECODE": "1", "WLR_BACKENDS": "headless", "WLR_RENDERER": "pixman"}
    for key in ("UMBRIEL_SOCKET", "WAYLAND_DISPLAY", "DISPLAY", "NAGARA_BIN_DIR"):
        env.pop(key, None)
    children = []

    def run(*args):
        return subprocess.check_output(args, env=env, stderr=log, text=True)

    def spawn(*args):
        process = subprocess.Popen(args, env=env, stdout=log, stderr=log)
        children.append(process)
        return process

    def names():
        return {entry["namespace"] for entry in json.loads(run("umbriel", "layers", "--json"))}

    def action(app, name):
        return run("gdbus", "call", "--session", "--dest", app, "--object-path",
                   "/" + app.replace(".", "/"), "--method", "org.gtk.Actions.Activate",
                   name, "[]", "{}")

    with (home / "smoke.log").open("w+") as log:
        try:
            run(ROOT / "nagara", "install")
            cli = home / ".local/bin/nagara"
            run(cli, "theme", "render")
            profile = config / "umbriel/config.toml"
            # Exercise the panel transition with a tiled settings window beside it.
            lines = [line for line in profile.read_text().splitlines() if not line.startswith("autostart")]
            profile.write_text("\n".join(lines).replace("default_floating = true", "default_floating = false", 1) + "\n")
            spawn("umbriel", "-c", profile)
            socket = until(lambda: next(runtime.glob("umbriel-*.sock"), None), "socket Umbriel")
            env.update(UMBRIEL_SOCKET=str(socket), WAYLAND_DISPLAY=socket.stem.removeprefix("umbriel-"))
            bar = spawn("waybar", "-c", config / "waybar/nagara.json", "-s", config / "waybar/style.css")
            until(lambda: "waybar" in names(), "Waybar mapeada")
            assert bar.poll() is None
            maps = Path(f"/proc/{bar.pid}/maps").read_text()
            assert "borda.so.1" in maps and "minimizadas.so.2" in maps

            def settings_window():
                return next((window for window in json.loads(run("umbriel", "windows", "--json"))
                             if window["app_id"] == "local.nagara.Settings"), None)

            spawn(cli, "settings")
            settings = until(settings_window, "Configurações renderizadas com o ID da regra de blur")
            assert not settings["floating"]
            initial_width = settings["w"]

            panel = spawn(cli, "panel")
            until(lambda: "nagara-panel-dismiss" in names(), "menu lateral")

            def panel_zone():
                return next((layer["exclusive_zone"] for layer in json.loads(run("umbriel", "layers", "--json"))
                              if layer["pid"] == panel.pid and layer["namespace"] == "launcher"), None)

            until(lambda: panel_zone() == 296, "espaço reservado pelo painel")
            until(lambda: settings_window()["w"] < initial_width, "janela ajustada ao painel")
            run(cli, "panel")
            samples = [296]
            deadline = time.monotonic() + 2
            while time.monotonic() < deadline:
                zone = panel_zone()
                if zone is None:
                    break
                samples.append(zone)
                time.sleep(0.008)
            assert set(samples) == {296, 0}, samples
            assert samples == sorted(samples, reverse=True), samples
            until(lambda: "nagara-panel-dismiss" not in names(), "painel recolhido")
            until(lambda: settings_window()["w"] == initial_width, "largura original da janela restaurada")

            spawn(cli, "panel")
            until(lambda: "nagara-panel-dismiss" in names(), "menu lateral reaberto")
            spawn(cli, "launcher")
            until(lambda: "nagara-launcher-dismiss" in names(), "lançador")
            until(lambda: "nagara-panel-dismiss" not in names(), "fechamento do menu ao abrir o lançador")
            action("local.nagara.Launcher", "dismiss")
            until(lambda: "nagara-launcher-dismiss" not in names(), "fechamento do lançador")

            spawn("mako")
            until(lambda: "org.freedesktop.Notifications" in run("busctl", "--user", "--no-pager", "list"),
                  "servidor Mako")
            run("notify-send", "Teste Nagara", "Notificação na sessão isolada")
            until(lambda: "Teste Nagara" in run("makoctl", "list"), "notificação no Mako")
            spawn(cli, "notifications")
            until(lambda: "local.nagara.Notifications" in run("busctl", "--user", "--no-pager", "list"),
                  "histórico de notificações")
            until(lambda: "launcher" in names(), "histórico renderizado")
            spawn(cli, "clipboard")
            until(lambda: "local.nagara.Clipboard" in run("busctl", "--user", "--no-pager", "list"),
                  "área de transferência")
            action("local.nagara.Clipboard", "dismiss")

            for section in ("bar", "launcher", "windows", "displays", "shortcuts", "notifications",
                            "audio", "media", "capture", "network", "bluetooth", "system", "appearance"):
                run(cli, "settings", section)

            spawn(cli, "widgets")
            until(lambda: "Janelinha" in run("umbriel", "windows"), "Janelinha renderizada")

            wallpapers = home / "Pictures/Wallpapers"
            wallpapers.mkdir(parents=True)
            env["NAGARA_WALLPAPERS"] = str(wallpapers)
            shutil.copy(state / "endeavouros/default-wallpaper.png", wallpapers / "Prévia.png")
            gallery = spawn(cli, "theme", "wallpaper")
            until(lambda: "wallpaper-gallery" in names(), "galeria de wallpapers")
            assert gallery.poll() is None
            assert bar.poll() is None
            print("Sessão isolada: Waybar, painel, lançador, Mako, históricos, Configurações, Janelinha e galeria.")
        except Exception:
            log.seek(0)
            print(log.read()[-9000:])
            raise
        finally:
            for process in reversed(children):
                if process.poll() is None:
                    process.terminate()
            for process in reversed(children):
                try:
                    process.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="nagara-shell-session-") as tmp:
        test_shell(Path(tmp))
