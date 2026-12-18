import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
import tempfile
import unittest
import zlib

ROOT = Path(__file__).resolve().parents[1]


class ProfileTest(unittest.TestCase):
    def setUp(self):
        self.workspace = tempfile.TemporaryDirectory(prefix="nagara-test-")
        self.addCleanup(self.workspace.cleanup)
        self.home = Path(self.workspace.name)
        self.config = self.home / "config"
        self.state = self.home / "state"
        self.bin = self.home / "bin"
        self.env = {**os.environ, "HOME": str(self.home), "XDG_CONFIG_HOME": str(self.config),
                    "XDG_STATE_HOME": str(self.state), "XDG_DATA_HOME": str(self.home / "data"),
                    "NAGARA_BIN_DIR": str(self.bin),
                    "PYTHONDONTWRITEBYTECODE": "1"}

    def command(self, *args, success=True):
        result = subprocess.run(args, env=self.env, text=True, capture_output=True)
        self.assertEqual(result.returncode == 0, success, result.stderr)
        return result.stdout

    def test_install_and_update_preserve_edited_config(self):
        self.command(ROOT / "nagara", "install")
        self.assertTrue((self.bin / "nagara").is_file())
        profile = self.config / "umbriel/config.toml"
        config = json.loads((self.config / "waybar/nagara.json").read_text())
        for module in ("cffi/borda", "cffi/minimizadas"):
            self.assertTrue(Path(config[module]["module_path"]).is_file())
        if shutil.which("umbriel"):
            self.command("umbriel", "config", "validate", "-c", profile)
        before = profile.read_bytes()
        self.command(self.bin / "nagara", "install")
        self.assertEqual(profile.read_bytes(), before)
        self.assertFalse(list((self.state / "nagara-shell").glob("backup-*")))
        profile.write_bytes(before + b"\n# local\n")
        self.command(self.bin / "nagara", "install", success=False)
        self.assertTrue(profile.read_bytes().endswith(b"# local\n"))

    def test_theme_keeps_runtime_data_out_of_payload(self):
        self.command(ROOT / "nagara", "install")
        self.command(self.bin / "nagara", "theme", "render")
        colors = self.state / "endeavouros/current/colors.toml"
        self.assertTrue(colors.is_file())
        self.assertIn("background-color=", (self.config / "mako/nagara-colors").read_text())
        self.assertFalse((self.config / "gtk-3.0").exists())
        self.assertFalse((self.config / "nagara-panel/launcher.json").exists())
        options = json.loads(self.command(self.bin / "nagara", "theme", "palettes"))
        self.assertEqual(len(options), 9)
        self.assertEqual(options["tokyo-night"][2][0], "#16161e")
        self.command(self.bin / "nagara", "theme", "render", "--preset", "tokyo-night")
        self.assertIn('background = "#16161e"', colors.read_text())
        self.assertIn("background-color=#16161e", (self.config / "mako/nagara-colors").read_text())

    def test_waybar_contrast_tracks_wallpaper_without_rewriting_shared_theme(self):
        self.command(ROOT / "nagara", "install")
        cli = self.bin / "nagara"
        self.command(cli, "theme", "render", "--preset", "tokyo-night")
        shared = self.state / "endeavouros/current/colors.toml"
        old_theme = shared.read_bytes()
        state = self.state / "endeavouros/settings.json"
        wallpaper = self.home / "test.png"
        bar = self.config / "waybar/colors.css"
        awww = self.bin / "awww"
        awww.write_text("#!/bin/sh\nif [ \"$1\" = query ]; then echo ready; fi\n")
        awww.chmod(0o755)
        self.env["PATH"] = os.pathsep.join((str(self.bin), self.env["PATH"]))

        def chunk(kind, data):
            return (struct.pack(">I", len(data)) + kind + data
                    + struct.pack(">I", zlib.crc32(kind + data)))

        for brightness, expected in ((245, "#0c0c0c"), (28, "#c0caf5")):
            wallpaper.write_bytes(
                b"\x89PNG\r\n\x1a\n"
                + chunk(b"IHDR", struct.pack(">IIBBBBB", 1, 1, 8, 2, 0, 0, 0))
                + chunk(b"IDAT", zlib.compress(bytes([0, brightness, brightness, brightness])))
                + chunk(b"IEND", b"")
            )
            state.write_text(json.dumps({"theme": "tokyo-night", "wallpaper": str(wallpaper)}))
            self.command(cli, "theme", "bar")
            self.assertIn(f"@define-color foreground {expected};", bar.read_text())
            self.assertEqual(shared.read_bytes(), old_theme)
            bar.unlink()
            self.command(cli, "theme", "background")
            self.assertIn(f"@define-color foreground {expected};", bar.read_text())
            self.assertEqual(shared.read_bytes(), old_theme)

    def test_existing_foreign_file_blocks_clean_install(self):
        directory = self.config / "mako"
        directory.mkdir(parents=True)
        config = directory / "config"
        config.write_text("default-timeout=9876\n")
        self.command(ROOT / "nagara", "install", success=False)
        self.assertEqual(config.read_text(), "default-timeout=9876\n")
        self.assertFalse((self.config / "nagara-panel/style.css").exists())

    def test_adopt_keeps_existing_session_profile(self):
        legacy = self.home / "Work/umbriel-nagara/bar.json"
        legacy.parent.mkdir(parents=True)
        legacy.write_text('{"legacy":true}\n')
        panel = self.config / "nagara-panel"
        panel.mkdir(parents=True)
        preferences = panel / "launcher.json"
        preferences.write_text('{"visible_apps":5,"hidden_apps":["example.desktop"]}\n')
        (panel / "style.css").write_text("# versão anterior\n")
        self.command(ROOT / "nagara", "adopt")
        self.assertEqual(legacy.read_text(), '{"legacy":true}\n')
        self.assertEqual(json.loads(preferences.read_text())["visible_apps"], 5)
        self.assertTrue((panel / "controls.css").is_file())
        self.assertFalse((self.config / "umbriel/config.toml").exists())
        (panel / "style.css").write_text("# alteração local\n")
        self.command(ROOT / "nagara", "adopt", success=False)
        self.assertEqual((panel / "style.css").read_text(), "# alteração local\n")

    def test_adopt_repoints_only_recognized_legacy_shortcuts(self):
        legacy = self.home / "Work/umbriel-nagara/bar.json"
        legacy.parent.mkdir(parents=True)
        legacy.write_text("{}\n")
        settings = self.config / "umbriel/config.toml"
        settings.parent.mkdir(parents=True)
        destination = legacy.parent / "config.toml"
        settings.symlink_to(destination)
        old = self.home / ".local/bin/eos-theme"
        destination.write_text(
            f'[keybinds]\n"Mod+W" = "spawn {old} wallpaper" # galeria\n'
            '"Mod+Shift+W" = "spawn custom-picker"\n'
        )
        service = self.config / "systemd/user/nagara-wallpaper.service"
        service.parent.mkdir(parents=True)
        service.write_text("[Service]\nExecStart=/usr/bin/awww-daemon --no-cache\n"
                           "ExecStartPost=%h/.local/bin/eos-theme background\n")
        self.command(ROOT / "nagara", "adopt")
        self.assertTrue(settings.is_symlink())
        edited = settings.read_text()
        self.assertIn(f"spawn {self.bin}/nagara theme wallpaper", edited)
        self.assertIn("# galeria", edited)
        self.assertIn("spawn custom-picker", edited)
        self.assertIn(f'ExecStartPost="{self.bin}/nagara" theme background', service.read_text())
        self.command(ROOT / "nagara", "adopt")
        self.assertEqual(edited, settings.read_text())


if __name__ == "__main__":
    unittest.main()
