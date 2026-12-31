# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""How the motorbike goes down the street, at each second of the shot: it slows for the people who cross,
then pulls away. Its rider and the camera go by it."""

from __future__ import annotations

import math

import numpy as np

SECONDS = 25.0
START = 2.3
#: How fast it goes, meters a second, at these seconds.
PACE = ((0.0, 2.0), (1.8, 1.9), (4.2, 0.75), (6.0, 0.7), (9.0, 2.6), (25.0, 2.6))
#: Where its rider looks, degrees to the left and up, at these seconds: at who crosses, up at the signs, at the shops.
LOOKS = ((0.0, 0, 0), (1.4, 0, 0), (2.3, -30, 2), (3.6, -26, 0), (4.5, 24, 0), (5.7, 20, -2), (6.8, 0, 0), (9.6, 0, 0), (10.8, 40, 14), (12.6, 36, 18), (13.9, 0, 2),
         (16.2, 0, 0), (17.3, -36, 6), (19.0, -32, 3), (20.2, 4, 0), (22.0, 14, 8), (23.6, 0, 0), (25.0, 0, 0))  # fmt: skip

_TIMES = np.linspace(0, SECONDS, 3001)
_PACES = np.interp(_TIMES, *np.transpose(PACE))
_GONE = np.concatenate([[0], np.cumsum((_PACES[1:] + _PACES[:-1]) / 2 * np.diff(_TIMES))])


def eased(t, keys):
    """The value of `keys`, rows of a time and values, at `t`, each eased into and out of."""
    keys = np.asarray(keys, "f8")
    i = int(np.clip(np.searchsorted(keys[:, 0], t, "right") - 1, 0, len(keys) - 2))
    s = np.clip((t - keys[i, 0]) / (keys[i + 1, 0] - keys[i, 0]), 0, 1)
    return keys[i, 1:] + (keys[i + 1, 1:] - keys[i, 1:]) * s * s * (3 - 2 * s)


def gone(t):
    """How far it has come, in meters."""
    return float(np.interp(t, _TIMES, _GONE))


def pace(t):
    return float(np.interp(t, _TIMES, _PACES))


def place(t):
    """Where it stands on the road: a little to and fro, as someone at walking pace keeps their balance."""
    return -0.35 + 0.42 * math.sin(2 * math.pi * 2 * t / SECONDS) + 0.1 * math.sin(2 * math.pi * 5 * t / SECONDS + 0.6), START - gone(t)


def heading(t):
    """The degrees it is turned to its left."""
    (x0, z0), (x1, z1) = place(max(t - 0.05, 0)), place(min(t + 0.05, SECONDS))
    return math.degrees(math.atan2(x0 - x1, z0 - z1))


def lean(t):
    """The degrees it leans to its left: into its turns, further the faster it goes."""
    turning = (heading(min(t + 0.25, SECONDS)) - heading(max(t - 0.25, 0))) / 0.5
    return float(np.clip(0.75 * turning * (0.5 + 0.5 * pace(t)), -9, 9))


#: Where the camera is as it follows the motorbike, at these seconds: the degrees round it from behind, to its right
#: above 0; how far off and how high; how far ahead of it and how high it looks; and how far ahead of the
#: rider it is focused.
SHOT = (
    (0.0, 22, 3.3, 0.85, 0.9, 0.95, 0.0), (2.6, 34, 3.1, 0.62, 2.2, 1.05, 0.0), (3.6, 40, 3.0, 0.58, 2.4, 1.05, 3.2), (5.4, 58, 2.7, 0.52, 1.6, 0.95, 3.2),
    (6.6, 66, 2.45, 0.48, 0.5, 0.8, 0.0), (8.8, 30, 2.9, 0.55, 1.0, 0.85, 0.0), (10.6, 9, 3.6, 0.95, 1.6, 1.05, 0.0), (13.0, -4, 4.6, 2.5, 2.2, 1.35, 0.0),
    (14.6, -14, 4.4, 2.4, 2.4, 1.4, 5.0), (16.6, -34, 3.4, 1.5, 1.3, 1.1, 0.0), (18.8, -66, 2.35, 1.12, 0.2, 1.08, 0.0), (21.0, -44, 2.6, 0.6, 0.8, 0.9, 0.0),
    (23.2, -8, 3.2, 0.75, 1.2, 0.95, 0.0), (25.0, 22, 3.3, 0.85, 0.9, 0.95, 0.0),
)  # fmt: skip


def shot(t):
    """Where the camera is, its degrees up, to the left and rolled, and how far off what it is focused on is."""
    # A smooth way through what it is given, not one that stops at each.
    keys = np.asarray(SHOT)
    slopes = np.gradient(keys[:, 1:], keys[:, 0], axis=0)
    slopes[0] = slopes[-1] = (slopes[0] + slopes[-1]) / 2
    i = int(np.clip(np.searchsorted(keys[:, 0], t, "right") - 1, 0, len(keys) - 2))
    long = keys[i + 1, 0] - keys[i, 0]
    s = (t - keys[i, 0]) / long
    around, off, high, ahead, aim, focus = (
        (2 * s**3 - 3 * s**2 + 1) * keys[i, 1:] + (s**3 - 2 * s**2 + s) * long * slopes[i] + (3 * s**2 - 2 * s**3) * keys[i + 1, 1:] + (s**3 - s**2) * long * slopes[i + 1]
    )
    # Someone holds it: each wave comes round whole in the shot, which starts over.
    held = lambda *waves: sum(a * math.sin(2 * math.pi * round(hertz * SECONDS) / SECONDS * t + p) for a, hertz, p in waves)
    x, z = place(t)
    x *= 0.8  # It follows the bike's own weaving a little late.
    a = math.radians(around)
    at = np.array([x + off * math.sin(a) + held((0.03, 0.17, 0), (0.008, 0.9, 1)), high + held((0.02, 0.23, 2), (0.007, 1.5, 0)), z + 0.1 + off * math.cos(a) + held((0.03, 0.13, 1))])
    to = np.array([x * 0.9, aim, z - ahead]) - at
    level = math.hypot(to[0], to[2])
    up = math.degrees(math.atan2(to[1], level)) + held((0.22, 0.37, 1), (0.09, 1.1, 0), (0.04, 2.3, 1))
    left = math.degrees(math.atan2(-to[0], -to[2])) + held((0.35, 0.21, 0), (0.1, 0.83, 2), (0.05, 1.9, 0))
    rolled = -0.03 * around + held((0.4, 0.16, 1), (0.08, 0.7, 0))
    focused = math.dist(at, (x, 1.0, z - 0.1 - max(focus, 0.0)))
    return at, (up, left, rolled), focused
