"""CSS from the wallpaper palette used by the Nagara panels."""

import re
import tomllib
from pathlib import Path

from runtime import CONFIG, STATE

PALETTE = STATE / "current/colors.toml"
CONTROLS = Path(__file__).with_name("controls.css")


WINDOW_CONFIG = CONFIG / "umbriel/config.toml"
WINDOW_COLORS = WINDOW_CONFIG.with_name("nagara-colors.toml")

SYSTEM_SURFACES = (
    "#nagara-panel .card", "#nagara-launcher .launcher-dock", "#nagara-launcher entry",
    "#nagara-history .history-frame", "#nagara-ascii-widget",
    "#nagara-settings .launcher-preview-surface",
)


def window_geometry():
    try:
        appearance = tomllib.loads(WINDOW_CONFIG.read_text()).get("appearance", {})
    except (OSError, ValueError):
        appearance = {}
    radius = appearance.get("corner_radius", 8)
    width = appearance.get("border_width", 1)
    radius = radius if type(radius) is int else 8
    width = width if type(width) is int else 1
    return min(24, max(0, radius)), min(6, max(0, width))



def window_border_color():
    try:
        color = tomllib.loads(WINDOW_COLORS.read_text())["colors"]["border"]["focused"]
    except (OSError, ValueError, KeyError, TypeError):
        return "alpha(@panel_accent, 0.27)"
    if not isinstance(color, str) or not re.fullmatch(r"#[0-9a-fA-F]{6}(?:[0-9a-fA-F]{2})?", color):
        return "alpha(@panel_accent, 0.27)"
    channels = bytes.fromhex(color[1:])
    red, green, blue = channels[:3]
    opacity = channels[3] / 255 if len(channels) == 4 else 1
    return f"rgba({red}, {green}, {blue}, {opacity:.6f})"


def load_style(provider, stylesheet):
    palette = {
        "background": "#141719", "foreground": "#e8ebef", "accent": "#88b9d1",
        "secondary": "#e3b99e", "panel_border": "#3b454c", "panel_opacity": "0.83",
    }
    try:
        palette.update(tomllib.loads(PALETTE.read_text()))
    except (OSError, ValueError):
        pass
    definitions = (
        f"@define-color panel_bg {palette['background']};\n"
        f"@define-color panel_fg {palette['foreground']};\n"
        f"@define-color panel_accent {palette['accent']};\n"
        f"@define-color panel_secondary {palette['secondary']};\n"
        f"@define-color panel_edge {palette['panel_border']};\n"
        f"@define-color panel_window_border {window_border_color()};\n"
        f"@define-color panel_glass alpha(@panel_bg, {float(palette['panel_opacity'])});\n"
        "@define-color panel_surface alpha(@panel_fg, 0.055);\n"
        "@define-color panel_control alpha(@panel_fg, 0.075);\n"
        "@define-color panel_divider alpha(@panel_fg, 0.12);\n"
        "@define-color panel_hover alpha(@panel_accent, 0.18);\n"
        "@define-color panel_selection mix(@panel_bg, @panel_accent, 0.28);\n"
    )
    radius, width = window_geometry()
    geometry = (
        f"{', '.join(SYSTEM_SURFACES)} {{ border-width: {width}px; border-radius: {radius}px; }}"
    )
    provider.load_from_data((definitions + CONTROLS.read_text()
                             + stylesheet.read_text() + geometry).encode())
