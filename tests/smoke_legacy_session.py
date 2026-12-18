"""Exercise the native session with a disposable legacy profile and Waybar."""

import json
import os
from pathlib import Path
import shlex
import subprocess
import tempfile

from smoke_session import ROOT, until


def children_of(process):
    children = Path(f"/proc/{process.pid}/task/{process.pid}/children").read_text().split()
    names = {}
    for pid in children:
        try:
            names[int(pid)] = Path(f"/proc/{pid}/comm").read_text().strip()
        except FileNotFoundError:
            continue
    return names


def test_legacy_session(home):
    config = home / "config"
    runtime = home / "run"
    runtime.mkdir(mode=0o700)
    stub = home / "bin"
    stub.mkdir()
    systemctl = stub / "systemctl"
    systemctl.write_text("#!/bin/sh\n"
                         'printf "%s\\n" "$*" >> "$HOME/systemctl.log"\n'
                         'if [ "$2" = is-active ]; then exit 3; fi\n')
    systemctl.chmod(0o755)
    env = {**os.environ, "HOME": str(home), "XDG_CONFIG_HOME": str(config),
           "XDG_RUNTIME_DIR": str(runtime), "XDG_STATE_HOME": str(home / "state"),
           "XDG_DATA_HOME": str(home / "data"), "XDG_CACHE_HOME": str(home / "cache"),
           "WLR_BACKENDS": "headless", "WLR_RENDERER": "pixman",
           "GIO_USE_VFS": "local", "NO_AT_BRIDGE": "1",
           "PATH": f"{stub}:{os.environ['PATH']}"}
    for key in ("UMBRIEL_SOCKET", "WAYLAND_DISPLAY", "DISPLAY", "NAGARA_BIN_DIR", "LOCPATH"):
        env.pop(key, None)

    with (home / "legacy.log").open("w+") as log:
        processes = []

        def run(*args):
            return subprocess.check_output(args, env=env, stderr=log, text=True)

        def start(*args):
            process = subprocess.Popen(args, env=env, stdout=log, stderr=log)
            processes.append(process)
            return process

        def layers():
            return json.loads(run("umbriel", "layers", "--json"))

        def bar_layer():
            return next((layer for layer in layers() if layer["namespace"] == "waybar"), None)

        cli = ROOT / "nagara"
        try:
            run(cli, "install")
            run(cli, "theme", "render")
            profile = config / "umbriel/config.toml"
            source = profile.read_text().splitlines(keepends=True)
            profile.write_text("".join(line for line in source if not line.startswith("autostart")))
            portable = config / "waybar/nagara.json"
            legacy = home / "Work/umbriel-nagara/bar.json"
            legacy.parent.mkdir(parents=True)
            bar = json.loads(portable.read_text())
            portable.unlink()
            routes = {"clock": "panel", "custom/painel": "panel",
                      "custom/notificacoes": "notifications", "custom/galeria": "theme wallpaper"}
            libraries = {"cffi/borda": "borda.so.1", "cffi/minimizadas": "minimizadas.so.2"}
            for key in routes:
                bar.setdefault(key, {})["on-click"] = "old-python-command"
            for key in libraries:
                bar[key]["module_path"] = "/legacy/module.so"
            bar["height"] = 40
            legacy.write_text(json.dumps(bar))

            start("umbriel", "-c", profile)
            socket = until(lambda: next(runtime.glob("umbriel-*.sock"), None), "socket Umbriel")
            env.update(UMBRIEL_SOCKET=str(socket), WAYLAND_DISPLAY=socket.stem.removeprefix("umbriel-"))
            session = start(cli, "session")
            effective = until(lambda: next(runtime.glob("nagara-waybar-*.json"), None),
                              "perfil temporário da Waybar")
            until(bar_layer, "Waybar mapeada")
            derived = json.loads(effective.read_text())
            for key, action in routes.items():
                assert shlex.split(derived[key]["on-click"]) == [str(cli), *action.split()]
            waybar = next(pid for pid, name in children_of(session).items() if name == "waybar")
            maps = Path(f"/proc/{waybar}/maps").read_text()
            for key, library in libraries.items():
                path = str(ROOT / "build" / library)
                assert derived[key]["module_path"] == path and path in maps
            assert bar == json.loads(legacy.read_text())

            bar["height"] = 48
            replacement = legacy.with_suffix(".tmp")
            replacement.write_text(json.dumps(bar))
            replacement.replace(legacy)
            until(lambda: json.loads(effective.read_text())["height"] == 48,
                  "perfil regenerado depois da edição")
            def resized():
                records = (home / "legacy.log").read_text()
                return any("Bar configured" in line and "height: 48)" in line
                           for line in records.splitlines())

            until(resized, "Waybar recarregada com a nova altura")
            until(bar_layer, "Waybar mapeada após a recarga")
            assert Path(f"/proc/{waybar}").exists()
            assert bar == json.loads(legacy.read_text())

            children = children_of(session)
            assert {"awww-daemon", "wl-paste", "waybar"} <= set(children.values())
            session.terminate()
            assert session.wait(timeout=5) == 0
            assert all(not Path(f"/proc/{pid}").exists() for pid in children)
            assert not effective.exists()
            calls = (home / "systemctl.log").read_text()
            assert "--user start --no-block mako.service" in calls
            print("Perfil legado derivado, módulos Rust carregados, recarga e encerramento verificados.")
        except Exception:
            log.seek(0)
            print(log.read()[-9000:])
            raise
        finally:
            for process in reversed(processes):
                if process.poll() is None:
                    process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="nagara-legacy-session-") as tmp:
        test_legacy_session(Path(tmp))
