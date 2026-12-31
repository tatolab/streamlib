# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Writes the street's three film looks, each a `.cube` table for Color Grade's `look`: `python film_looks.py`.

They take and give a picture as a display shows it, in sRGB. Each is made here, and copies no film stock's."""

from __future__ import annotations

from pathlib import Path

import numpy as np

SIDE = 33


def light_of(rgb):
    return rgb @ np.array([0.2126, 0.7152, 0.0722])


def saturated(rgb, amount):
    gray = light_of(rgb)[..., None]
    return gray + (rgb - gray) * np.asarray(amount)[..., None]


def around_hue(rgb, hue, wide):
    """How much of a color is of `hue`, in degrees with red at 0, falling off over `wide`, none for a gray."""
    across, up = rgb @ np.array([1, -0.5, -0.5]), rgb @ np.array([0, 0.866, -0.866])
    apart = (np.degrees(np.arctan2(up, across)) - hue + 180) % 360 - 180
    return np.exp(-((apart / wide) ** 2)) * np.clip(np.hypot(across, up) * 3, 0, 1)


def curved(rgb, contrast, middle=0.38, shoulder=0.0):
    """An S around `middle` that keeps black and white, its top pressed down by `shoulder`."""
    x = np.clip(rgb, 0, 1)
    low, high = middle * (x / middle) ** contrast, 1 - (1 - middle) * ((1 - x) / (1 - middle)) ** contrast
    x = np.where(x < middle, low, high)
    return x - shoulder * np.clip(x - 0.55, 0, 1) ** 2


def toned(rgb, dark, bright, how_much=1.0):
    """Adds the color `dark` to what is dark and `bright` to what is bright, black left alone."""
    light = np.clip(light_of(rgb), 0, 1)[..., None]
    low, high = (1 - light) ** 2 * np.clip(light * 14, 0, 1), light**1.5
    return rgb + how_much * (low * np.array(dark) + high * np.array(bright))


def neon_noir(rgb):
    red = around_hue(rgb, -15, 48)
    green = around_hue(rgb, 105, 45)
    cyan = around_hue(rgb, 188, 36)
    # Skin, leather and lamplight keep their warmth where the dark turns to teal.
    warm = around_hue(rgb, 28, 30)[..., None]
    rgb = saturated(rgb, 0.80 + 0.62 * red + 0.40 * cyan - 0.60 * green)
    rgb = rgb + green[..., None] * np.array([-0.05, -0.02, 0.06])
    return toned(curved(rgb, 1.10, 0.30, 0.12), np.array([-0.050, 0.034, 0.066]) * (1 - 0.8 * warm), (0.056, -0.056, 0.038))


def tungsten_night(rgb):
    red = around_hue(rgb, 8, 40)
    blue = around_hue(rgb, 225, 50)
    rgb = saturated(rgb, 0.86 + 0.30 * red + 0.16 * blue)
    rgb = rgb * np.array([0.93, 0.99, 1.09]) + red[..., None] * np.array([0.09, 0.022, -0.05])
    # The film's own base never prints wholly black.
    return toned(curved(rgb, 1.12, 0.42, 0.34), (-0.030, 0.012, 0.110), (0.110, 0.030, -0.110)) * 0.94 + np.array([0.020, 0.026, 0.050])


def future_print(rgb):
    warm = around_hue(rgb, 25, 48)
    light = np.clip(light_of(rgb), 0, 1)[..., None]
    # Most of each color gives way to smoke: from brown black, through amber, to a pale yellow.
    smoke = light ** np.array([0.72, 1.06, 1.75]) * np.array([1.0, 0.93, 0.74])
    rgb = curved(smoke + (saturated(rgb, 0.62 + 0.5 * warm) - smoke) * (0.34 + 0.34 * warm[..., None]), 1.30, 0.34, 0.08)
    return rgb


LOOKS = {"neon_noir": neon_noir, "tungsten_night": tungsten_night, "future_print": future_print}

if __name__ == "__main__":
    steps = np.linspace(0, 1, SIDE)
    blue, green, red = np.meshgrid(steps, steps, steps, indexing="ij")
    for name, look in LOOKS.items():
        rows = np.clip(look(np.stack([red, green, blue], -1)), 0, 1).reshape(-1, 3)
        lines = [f'TITLE "{name}"', f"LUT_3D_SIZE {SIDE}", *(" ".join(f"{v:.5f}" for v in row) for row in rows)]
        Path(__file__).with_name(f"{name}.cube").write_text("\n".join(lines) + "\n")
