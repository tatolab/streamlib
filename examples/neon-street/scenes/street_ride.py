# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""How the motorbike goes down the street, at each second of the shot: it slows for the people who cross,
then pulls away. Its rider and the camera go by it."""

from __future__ import annotations

import math

import numpy as np
from street_weight import BUMPS, GRAVITY, SECONDS, Sprung, eased_over, followed, paces, summed, wandering
from street_weight import STEP as _STEP
from street_weight import TIMES as _TIMES

START = 2.3
#: How fast it goes, meters a second, at these seconds: it brakes for who crosses, creeps, then pulls away.
PACE = ((0.0, 2.3), (1.9, 2.4), (3.1, 0.7), (6.3, 0.65), (7.0, 0.85), (8.9, 3.3), (11.0, 3.6), (13.4, 3.6), (14.7, 2.4), (16.4, 2.4), (18.2, 3.5), (25.0, 3.4))
#: Where its rider looks, degrees to the left and up, at these seconds: at who crosses, up at the signs, at the shops.
LOOKS = ((0.0, 0, 0), (1.4, 0, 0), (2.3, -30, 2), (3.6, -26, 0), (4.5, 24, 0), (5.7, 20, -2), (6.8, 0, 0), (9.6, 0, 0), (10.8, 40, 14), (12.6, 36, 18), (13.9, 0, 2),
         (16.2, 0, 0), (17.3, -36, 6), (19.0, -32, 3), (20.2, 4, 0), (22.0, 14, 8), (23.6, 0, 0), (25.0, 0, 0))  # fmt: skip

#: How far ahead of its rear axle its front one is, and how far behind its own middle the rear one, in meters.
WHEELBASE, REAR = 1.49, 0.746

_PACES = paces(PACE, 0.45)

# Its rear tire draws a line on the road that weaves over the meters, not the seconds, and more where it goes at
# walking pace, as someone keeping their balance does. It never slips: the motorbike points along that line, and its
# front wheel is steered by how much the line bends.
_GONE = summed(_PACES)
_AROUND = 2 * np.pi * _GONE / _GONE[-1]
_X = -0.35 + 0.42 * np.sin(2 * _AROUND) + 0.09 * np.sin(5 * _AROUND + 0.6) + 0.03 * np.sin(2.3 * _GONE) * np.exp(-(((_GONE - 6.6) / 2.2) ** 2))
_HEADING = -np.arctan(np.gradient(_X, _GONE))
_ROLLED = summed(_PACES / np.cos(_HEADING))
_BEND = np.gradient(_HEADING, _ROLLED)
_STEER = np.arctan(WHEELBASE * _BEND)
_FRONT_ROLLED = summed(np.gradient(_ROLLED, _STEP) / np.cos(_STEER))
# It leans as far as holds it up in each bend, and into its steering while it is slow. It is heavy: it starts to
# lean before it turns, and takes its time to come up again.
_HELD_UP = np.degrees(np.arctan(_PACES**2 * _BEND / GRAVITY)) + 0.2 * np.degrees(_STEER) * np.clip(1 - _PACES / 2.6, 0, 1)
_LEAN = np.interp(_TIMES + 0.16, _TIMES, eased_over(_HELD_UP, 0.5)) + 0.35 * wandering(3, 0.1, 0.6) * np.clip(1.6 - _PACES / 2.6, 0.2, 1)
_MIDDLE = START - _GONE
_SPRUNG = Sprung(_X, _MIDDLE, -1, _PACES, 0 * _BEND, WHEELBASE, 0.1, 0.62, 1.7, 0.34)
# What its rider's back feels of it: late, and a little too much.
_FELT = followed(eased_over(np.gradient(_PACES, _STEP), 0.15), 1.0, 0.32)
_JOLT = followed(_SPRUNG.height, 2.6, 0.25) - _SPRUNG.height
#: When its front wheel hits what is uneven in the road, in seconds.
KNOCKS = tuple(sorted(float(np.interp(START - REAR - z, _GONE, _TIMES)) for z, _, _ in BUMPS if 0 < START - REAR - z < _GONE[-1]))


def eased(t, keys):
    """The value of `keys`, rows of a time and values, at `t`, each eased into and out of."""
    keys = np.asarray(keys, "f8")
    i = int(np.clip(np.searchsorted(keys[:, 0], t, "right") - 1, 0, len(keys) - 2))
    s = np.clip((t - keys[i, 0]) / (keys[i + 1, 0] - keys[i, 0]), 0, 1)
    return keys[i, 1:] + (keys[i + 1, 1:] - keys[i, 1:]) * s * s * (3 - 2 * s)


def gone(t):
    """How far it has come, in meters."""
    return float(np.interp(t, _TIMES, _GONE))


def paces_ridden():
    """How fast it goes at each of `street_weight.TIMES`, in meters a second."""
    return _PACES


def pace(t):
    return float(np.interp(t, _TIMES, _PACES))


def rolled(t, front=False):
    """How far its rear wheel has rolled, or its `front` one, which goes the longer way round each bend."""
    return float(np.interp(t, _TIMES, _FRONT_ROLLED if front else _ROLLED))


def heading(t):
    """The degrees it is turned to its left."""
    return math.degrees(np.interp(t, _TIMES, _HEADING))


def steered(t):
    """The degrees its front wheel and its bars are turned to its left."""
    return math.degrees(np.interp(t, _TIMES, _STEER))


def lean(t):
    """The degrees it leans to its left."""
    return float(np.interp(t, _TIMES, _LEAN))


def place(t):
    """Where its middle is on the road, between its wheels."""
    ahead = REAR * np.array([math.sin(np.interp(t, _TIMES, _HEADING)), math.cos(np.interp(t, _TIMES, _HEADING))])
    return float(np.interp(t, _TIMES, _X) - ahead[0]), float(START + REAR - gone(t) - ahead[1])


def stands(t):
    """How far its springs hold it above where it rests, over its rear axle, and the degrees its nose is up."""
    return float(np.interp(t, _TIMES, _SPRUNG.rear)), float(np.interp(t, _TIMES, _SPRUNG.nose_up))


def felt(t):
    """What throws its rider about: how it speeds up, meters a second each second, and how far they are off their
    seat's own height, in meters."""
    return float(np.interp(t, _TIMES, _FELT)), float(np.interp(t, _TIMES, _JOLT))


#: Where the camera is as it follows the motorbike, at these seconds: the degrees round it from behind, to its right
#: above 0; how far off and how high; how far ahead of it and how high it looks; and how far ahead of the
#: rider it is focused.
SHOT = (
    (0.0, 22, 3.3, 0.85, 0.9, 0.95, 0.0), (2.6, 34, 3.1, 0.62, 2.2, 1.05, 0.0), (3.6, 40, 3.0, 0.58, 2.4, 1.05, 3.2), (5.4, 58, 2.7, 0.52, 1.6, 0.95, 3.2),
    (6.6, 66, 2.45, 0.48, 0.5, 0.8, 0.0), (8.8, 30, 2.9, 0.55, 1.0, 0.85, 0.0), (10.6, 9, 3.6, 0.95, 1.6, 1.05, 0.0), (13.0, -4, 4.6, 2.5, 2.2, 1.35, 0.0),
    (14.6, -14, 4.4, 2.4, 2.4, 1.4, 5.0), (16.6, -34, 3.4, 1.5, 1.3, 1.1, 0.0), (18.8, -66, 2.35, 1.12, 0.2, 1.08, 0.0), (21.0, -44, 2.6, 0.6, 0.8, 0.9, 0.0),
    (23.2, -8, 3.2, 0.75, 1.2, 0.95, 0.0), (25.0, 22, 3.3, 0.85, 0.9, 0.95, 0.0),
)  # fmt: skip


def _shot():
    """The camera's way: someone carries it, heavy on their shoulder, after the motorbike. They see it move before they
    do, step after it, and come to rest a little late; they turn it by hand, a little past what they aim at."""
    keys = np.asarray(SHOT)
    slopes = np.gradient(keys[:, 1:], keys[:, 0], axis=0)
    i = np.clip(np.searchsorted(keys[:, 0], _TIMES, "right") - 1, 0, len(keys) - 2)
    long = (keys[i + 1, 0] - keys[i, 0])[:, None]
    s = (_TIMES - keys[i, 0])[:, None] / long
    ways = (2 * s**3 - 3 * s**2 + 1) * keys[i, 1:] + (s**3 - 2 * s**2 + s) * long * slopes[i] + (3 * s**2 - 2 * s**3) * keys[i + 1, 1:] + (s**3 - s**2) * long * slopes[i + 1]
    around, off, high, ahead, aim, focus = ways.T
    a = np.radians(around)
    x, z = _X + REAR * np.sin(_HEADING), START - _GONE
    # Where they want to be: they know its pace, so they are late only as it changes.
    late = 0.35 * eased_over(np.gradient(_PACES, _STEP), 0.3)
    want = np.stack([0.8 * x + off * np.sin(a) + 0.05 * wandering(11, 0.05, 0.5), high + 0.03 * wandering(12, 0.05, 0.6), z + 0.1 + off * np.cos(a) + late + 0.06 * wandering(13, 0.05, 0.5)], 1)
    at = followed(want, 0.55, 0.62)
    # They step after it, longer and harder the faster they go: down on each foot, over to it, and forward off it.
    going = np.hypot(np.gradient(at[:, 0], _STEP), np.gradient(at[:, 2], _STEP))
    beat = 2 * np.pi * summed(1.15 + 0.28 * going) + 0.5 * wandering(14, 0.1, 0.8)
    hard = np.clip(going / 2.6, 0.12, 1.25) * (1 + 0.25 * wandering(15, 0.1, 0.9))
    at[:, 1] += followed(0.008 * hard * (np.cos(beat) + 0.35 * np.cos(2 * beat + 0.7)), 4.0, 0.5)
    at[:, 0] += 0.012 * hard * np.sin(beat / 2)
    to = np.stack([0.9 * x, aim, z - ahead], 1) - at
    level = np.hypot(to[:, 0], to[:, 2])
    turned = np.degrees(np.stack([np.arctan2(to[:, 1], level), np.unwrap(np.arctan2(-to[:, 0], -to[:, 2]))], 1))
    turned = followed(turned, 1.0, 0.58) + np.stack([0.32 * wandering(16, 0.1, 1.6), 0.45 * wandering(17, 0.08, 1.4)], 1)
    turned[:, 0] += 0.16 * hard * np.sin(beat + 0.9) + 0.05 * wandering(18, 2.0, 7.0, 0.5)
    turned[:, 1] += 0.13 * hard * np.sin(beat / 2 + 0.6) + 0.04 * wandering(19, 2.0, 7.0, 0.5)
    # Its weight tips it into where it is swung.
    tipped = followed(-0.02 * around - 0.05 * np.gradient(turned[:, 1], _STEP), 0.8, 0.5) + 0.45 * wandering(20, 0.06, 0.8) + 0.14 * hard * np.sin(beat / 2)
    away = np.sqrt((at[:, 0] - x) ** 2 + (at[:, 1] - 1.0) ** 2 + (at[:, 2] - z + 0.1 + np.maximum(focus, 0)) ** 2)
    return at, np.column_stack([turned, tipped]), followed(away, 0.9, 0.7)


_AT, _TURNED, _FOCUSED = _shot()


def shot(t):
    """Where the camera is, its degrees up, to the left and rolled, and how far off what it is focused on is."""
    i = min(round(t / _STEP), len(_TIMES) - 1)
    return _AT[i], _TURNED[i], float(_FOCUSED[i])
