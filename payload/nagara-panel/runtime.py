"""Shared shell locations and commands for installed and existing sessions."""

import os
from pathlib import Path
import shutil

HOME = Path.home()
CONFIG = Path(os.environ.get("XDG_CONFIG_HOME") or HOME / ".config")
STATE = Path(os.environ.get("XDG_STATE_HOME") or HOME / ".local/state") / "endeavouros"
CLI = os.environ.get("NAGARA_COMMAND") or shutil.which("nagara") or str(HOME / ".local/bin/nagara")
BAR_CONFIG = CONFIG / "waybar/nagara.json"
if not BAR_CONFIG.exists():
    BAR_CONFIG = HOME / "Work/umbriel-nagara/bar.json"


def command(action, *args):
    return (CLI, action, *args)


def register_dismiss(app, close):
    from gi.repository import Gio

    def dismiss(_action, _parameter):
        for window in app.get_windows():
            close(window)

    action = Gio.SimpleAction.new("dismiss", None)
    action.connect("activate", dismiss)
    app.add_action(action)
