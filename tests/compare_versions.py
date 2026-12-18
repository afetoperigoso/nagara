"""Compare Python and Rust entry points in one disposable Umbriel session."""

import argparse
from contextlib import contextmanager
import json
import os
from pathlib import Path
from statistics import median
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
COMPONENTS = (
    ("launcher", "Launcher", "nagara-launcher-dismiss"),
    ("notifications", "Notifications", "launcher"),
    ("clipboard", "Clipboard", "launcher"),
    ("panel", "Dashboard", "nagara-panel-dismiss"),
    ("settings", None, "Configurações"),
    ("widgets", None, "Janelinha"),
)


def until(condition, label):
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        if value := condition():
            return value
        time.sleep(0.005)
    raise RuntimeError(label)


def memory(pid):
    for line in Path(f"/proc/{pid}/smaps_rollup").read_text().splitlines():
        if line.startswith("Pss:"):
            return int(line.split()[1]) / 1024
    raise RuntimeError(f"PSS indisponível para {pid}")


@contextmanager
def running(command, env, log):
    process = subprocess.Popen(command, env=env, stdout=log, stderr=log)
    try:
        yield process
    finally:
        if process.poll() is None:
            process.terminate()
        try:
            process.wait(timeout=3)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()


def compare(baseline, samples):
    with tempfile.TemporaryDirectory(prefix="nagara-compare-") as temp:
        home = Path(temp)
        config, runtime = home / "config", home / "runtime"
        runtime.mkdir(mode=0o700)
        env = {
            **os.environ,
            "HOME": temp,
            "XDG_CONFIG_HOME": str(config),
            "XDG_RUNTIME_DIR": str(runtime),
            "XDG_STATE_HOME": str(home / "state"),
            "XDG_DATA_HOME": str(home / "data"),
            "XDG_CACHE_HOME": str(home / "cache"),
            "XDG_DATA_DIRS": "/usr/local/share:/usr/share",
            "WLR_BACKENDS": "headless",
            "WLR_RENDERER": "pixman",
            "GIO_USE_VFS": "local",
            "NO_AT_BRIDGE": "1",
            "PYTHONDONTWRITEBYTECODE": "1",
        }
        for key in ("WAYLAND_DISPLAY", "DISPLAY", "UMBRIEL_SOCKET", "NAGARA_BIN_DIR"):
            env.pop(key, None)

        with (home / "compare.log").open("w+") as log:
            def run(*args, input=None):
                return subprocess.check_output(args, input=input, env=env, stderr=log, text=True)

            def layers():
                return {layer["namespace"] for layer in json.loads(run("umbriel", "layers", "--json"))}

            def dismiss(application):
                name = f"local.nagara.{application}"
                run("gdbus", "call", "--session", "--dest", name, "--object-path",
                    "/" + name.replace(".", "/"), "--method", "org.gtk.Actions.Activate",
                    "dismiss", "[]", "{}")

            try:
                # The Python checkout installs the scripts it needs. The Rust
                # updater leaves those files available in this disposable profile.
                run(baseline, "install")
                run(ROOT / "nagara", "install")
                run(ROOT / "nagara", "theme", "render")
                profile = config / "umbriel/config.toml"
                profile.write_text("\n".join(line for line in profile.read_text().splitlines()
                                             if not line.startswith("autostart")) + "\n")
                with running(["umbriel", "-c", profile], env, log):
                    socket = until(lambda: next(runtime.glob("umbriel-*.sock"), None), "socket do Umbriel")
                    env.update(UMBRIEL_SOCKET=str(socket), WAYLAND_DISPLAY=socket.stem.removeprefix("umbriel-"))
                    with running(["mako"], env, log):
                        until(lambda: "org.freedesktop.Notifications" in run("busctl", "--user", "--no-pager", "list"),
                              "Mako indisponível")
                        run("notify-send", "Teste", "Notificação de comparação")
                        for index in range(100):
                            run("cliphist", "store", input=f"Item de comparação {index}")
                        versions = {"Python": baseline, "Rust": ROOT / "nagara"}
                        for component, application, namespace in COMPONENTS:
                            measurements = {version: [] for version in versions}
                            for sample in range(samples + 1):
                                order = list(versions) if sample % 2 == 0 else list(reversed(versions))
                                for version in order:
                                    start = time.monotonic()
                                    with running([versions[version], component], env, log) as process:
                                        def opened():
                                            if application:
                                                surfaces = layers()
                                                return namespace in surfaces and (
                                                    component != "launcher" or "launcher" in surfaces
                                                )
                                            return namespace in run("umbriel", "windows")

                                        until(opened, f"{component} {version} não abriu")
                                        elapsed = (time.monotonic() - start) * 1000
                                        time.sleep(0.40)
                                        pss = memory(process.pid)
                                        if application:
                                            dismiss(application)
                                        else:
                                            process.terminate()
                                        process.wait(timeout=3)
                                        until(lambda: not opened(), f"{component} {version} não fechou")
                                    if sample > 0:
                                        measurements[version].append((elapsed, pss))
                            for version, values in measurements.items():
                                elapsed, pss = zip(*values)
                                print(f"{component:14} {version:6} {median(elapsed):6.1f} ms {median(pss):5.1f} MiB PSS", flush=True)
            except Exception:
                log.seek(0)
                print(log.read()[-6000:])
                raise


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path, help="Executável nagara da versão Python")
    parser.add_argument("--samples", type=int, default=5)
    args = parser.parse_args()
    if args.samples < 1:
        parser.error("--samples deve ser maior que zero")
    compare(args.baseline.resolve(), args.samples)
