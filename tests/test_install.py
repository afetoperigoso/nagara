import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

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

    def test_existing_foreign_file_blocks_clean_install(self):
        directory = self.config / "mako"
        directory.mkdir(parents=True)
        config = directory / "config"
        config.write_text("default-timeout=9876\n")
        self.command(ROOT / "nagara", "install", success=False)
        self.assertEqual(config.read_text(), "default-timeout=9876\n")
        self.assertFalse((self.config / "nagara-panel/panel.py").exists())

    def test_adopt_keeps_existing_session_profile(self):
        legacy = self.home / "Work/umbriel-nagara/bar.json"
        legacy.parent.mkdir(parents=True)
        legacy.write_text('{"legacy":true}\n')
        panel = self.config / "nagara-panel"
        panel.mkdir(parents=True)
        preferences = panel / "launcher.json"
        preferences.write_text('{"visible_apps":5,"hidden_apps":["example.desktop"]}\n')
        (panel / "panel.py").write_text("# versão anterior\n")
        self.command(ROOT / "nagara", "adopt")
        self.assertEqual(legacy.read_text(), '{"legacy":true}\n')
        self.assertEqual(json.loads(preferences.read_text())["visible_apps"], 5)
        self.assertTrue((panel / "controls.css").is_file())
        self.assertFalse((self.config / "umbriel/config.toml").exists())
        (panel / "panel.py").write_text("# alteração local\n")
        self.command(ROOT / "nagara", "adopt", success=False)
        self.assertEqual((panel / "panel.py").read_text(), "# alteração local\n")


if __name__ == "__main__":
    unittest.main()
