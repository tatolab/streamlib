# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What makes things on the street heavy: masses on springs, stepped through the shot. Whatever pushes one, the
road under a wheel, its brakes or the hand that holds it, it is late to follow, goes too far and settles."""

from __future__ import annotations

import math

import numpy as np

SECONDS = 25.0
TIMES = np.linspace(0, SECONDS, 3001)
STEP = float(TIMES[1])
GRAVITY = 9.81


def followed(target, hertz, damping):
    """Where a mass is that a spring pulls to `target`, a row for each of `TIMES`. It swings `hertz` times a second
    if let go; at a `damping` of 1 it only just does not swing."""
    target = np.asarray(target, "f8")
    stiff, drag = (2 * math.pi * hertz) ** 2, 4 * math.pi * hertz * damping
    out, at, going = np.empty_like(target), target[0] * 1.0, (target[1] - target[0]) / STEP
    for i, wanted in enumerate(target):
        out[i] = at
        going = going + (stiff * (wanted - at) - drag * going) * STEP
        at = at + going * STEP
    return out


def summed(x):
    return np.concatenate([[0], np.cumsum((x[1:] + x[:-1]) / 2 * STEP)])


def eased_over(x, seconds):
    """`x` with its corners rounded off over this many `seconds`, no sooner and no later."""
    n = 2 * round(seconds / STEP / 2) + 1
    by = np.hanning(n + 2)[1:-1]
    return np.convolve(np.pad(x, n // 2, "edge"), by / by.sum(), "valid")


def paces(keys, seconds=0.5):
    """The speed at each of `TIMES` through `keys`, seconds and meters a second."""
    return eased_over(np.interp(TIMES, *np.transpose(keys)), seconds)


def wandering(seed, slowest, fastest, steep=1.0):
    """What nobody holds still: about 1 high, of no beat, slower waves the larger, between two hertz."""
    rng = np.random.default_rng(seed)
    n = len(TIMES)
    hertz = np.fft.rfftfreq(n, STEP)
    share = np.where((hertz >= slowest) & (hertz <= fastest), 1 / np.maximum(hertz, 1e-3) ** steep, 0)
    out = np.fft.irfft(share * np.exp(2j * math.pi * rng.random(len(hertz))), n)
    return out / out.std()


#: The road's dips and humps: how far down the street, how high in meters, and how long.
BUMPS = tuple((z, high, long) for z, high, long in zip(
    np.cumsum(np.random.default_rng(5).uniform(3.0, 7.5, 40)) - 130, np.random.default_rng(6).choice([-0.030, -0.022, 0.018, 0.024], 40), np.random.default_rng(7).uniform(0.35, 0.9, 40)))  # fmt: skip


def road(x, z):
    """How high the road is under a wheel at `x`, `z`: patched, worn into ruts and never quite flat. It is too little
    to see on the road itself, and all there is to feel."""
    x, z = np.asarray(x, "f8"), np.asarray(z, "f8")
    high = 0.007 * np.sin(1.31 * z + 0.8 * x) + 0.005 * np.sin(2.17 * z - 1.1 * x + 1) + 0.0022 * np.sin(6.3 * z + 2.9 * x) + 0.0012 * np.sin(13.7 * z - 5 * x)
    for at, up, long in BUMPS:
        high = high + up * (0.75 + 0.25 * np.sin(2.1 * x + at)) * np.exp(-(((z - at) / long) ** 2) * 4)
    return high


class Sprung:
    """What stands on wheels, `base` apart along it and `track` across, its weight `high` above the road. Each end of
    it is a mass on its own springs, which the road pushes, and which its brakes and its bends load."""

    def __init__(self, x, z, ahead, pace, bend, base, track, high, hertz, damping):
        """`x`, `z`: its middle's way; `ahead`: -1 or 1, which way along the street it goes; `bend`: how much its way
        bends to its left, in radians a meter."""
        speeding = np.gradient(pace, STEP)
        spring = (2 * math.pi * hertz) ** 2
        # Speeding up lifts its front and presses its rear; a bend to its left presses its right.
        pitched = speeding * high / (base / 2) / spring
        rolled = pace**2 * bend * high / (track / 2) / spring
        sides = [followed(road(x + side * track / 2, z + end * ahead * base / 2) + end * pitched, hertz * (1.0 if end > 0 else 1.12), damping) for end in (1, -1) for side in (-1, 1)]
        front, rear = (sides[0] + sides[1]) / 2, (sides[2] + sides[3]) / 2
        self.front, self.rear = front, rear
        self.height = (front + rear) / 2
        self.nose_up = np.degrees(np.arctan((front - rear) / base))
        # The side at +x is its right as it goes away, its left as it comes.
        self.right_up = np.degrees(np.arctan((sides[1] - sides[0] + sides[3] - sides[2]) / 2 / track)) * -ahead - np.degrees(followed(rolled, hertz * 1.1, damping) / (track / 2))
