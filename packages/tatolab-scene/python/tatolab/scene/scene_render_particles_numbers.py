# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""How many of a Particles node's particles, splashes and ripples are alive, and the numbers Scene
Render's shaders read of them."""

from __future__ import annotations

import math
import struct
import zlib
from dataclasses import dataclass

from .scene_render_particles_shaders import PARTICLES_OWN_FORMAT
from .scene_state import AddedParticles

#: The most Particles nodes a frame draws, as a pass list draws one kernel 16 times.
MOST_CLOUDS = 8
#: The most particles of one node, and the most splashes alive at once.
MOST_PARTICLES = 100_000
MOST_SPLASHES = 20_000
#: How long a splash lasts, in seconds.
SPLASH_SECONDS = 0.32
#: How long a ripple runs, in seconds, how many splashes wide it grows, and the share of the splashes
#: one runs from: more would run into each other and leave no ring to be seen.
RIPPLE_SECONDS = 0.8
_RIPPLES_WIDTH = 8.0
_SHARE_THAT_RIPPLES = 0.2
_UPRIGHT = (1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0)


@dataclass
class ParticlesOfAFrame:
    """The particles a frame draws, the time it is for, and whether Z is the scene's up."""

    added: "tuple[AddedParticles, ...]" = ()
    time_ns: int = 0
    z_up: bool = False


def splashes_alive(particles: AddedParticles, z_up: bool, seconds: float = SPLASH_SECONDS) -> int:
    """How many splashes of `particles` are alive at once, each lasting `seconds`."""
    wide, tall, deep = particles.area
    ground = wide * (tall if z_up else deep)
    return min(math.ceil(max(particles.splashes, 0.0) * ground * seconds), MOST_SPLASHES)


def ripples_alive(particles: AddedParticles, z_up: bool) -> int:
    """How many ripples of `particles` run at once."""
    return math.ceil(splashes_alive(particles, z_up, RIPPLE_SECONDS) * _SHARE_THAT_RIPPLES) if particles.ripples > 0 else 0


def falls_in_the_open(particles: AddedParticles, z_up: bool) -> bool:
    """Whether `particles` fall, over their lives, and are kept off what something stands over."""
    if not particles.stopped_by_roofs or particles.count <= 0 and particles.splashes <= 0:
        return False
    way = [speed + 0.5 * pull * particles.lifetime for speed, pull in zip(particles.velocity, particles.pull)]
    upward = (particles.placement or _UPRIGHT)[8:11] if z_up else (particles.placement or _UPRIGHT)[4:7]
    return sum(along * axis for along, axis in zip(way, upward)) < 0.0


def any_fall_in_the_open(added: "tuple[AddedParticles, ...]", z_up: bool) -> bool:
    """Whether any of `added` that a frame draws are kept off what something stands over."""
    return any(falls_in_the_open(each, z_up) for each in added[:MOST_CLOUDS])


def drawn_for(count: int) -> int:
    """How many are drawn for `count`, those past it nowhere: the next power of two, so a frame's program
    is declared again only as the count passes one."""
    return 1 << max(count - 1, 0).bit_length()


def _gone_by(time_ns: int, lasts: float) -> "tuple[int, float]":
    """How many spans of `lasts` seconds have gone by at `time_ns`, and the share of the one now."""
    span = max(int(lasts * 1e9), 1)
    return time_ns // span & 0xFFFFFFFF, time_ns % span / span


def numbers_of(particles: AddedParticles, time_ns: int, seen: bytes, density: float, z_up: bool, told_from: int = 0) -> bytes:
    """What the shaders read of `particles` at `time_ns` beside `seen`, `rays_view`'s numbers, the first
    of them told at the texel `told_from` whether something stands over it."""
    at = particles.placement or _UPRIGHT
    lifetime = max(particles.lifetime, 1e-3)
    lifetimes, share = _gone_by(time_ns, lifetime)
    splashed, share_of_a_splash = _gone_by(time_ns, SPLASH_SECONDS)
    rippled, share_of_a_ripple = _gone_by(time_ns, RIPPLE_SECONDS)
    # A `Transform` multiplies a column, so an axis of the box is one of its columns.
    columns = [number for column in range(4) for number in (at[column], at[4 + column], at[8 + column], 0.0)]
    return seen + struct.pack(
        PARTICLES_OWN_FORMAT,
        *columns,
        *particles.area, lifetime,
        *particles.velocity, particles.spread,
        *particles.pull, particles.swirl,
        particles.size, particles.size_at_end, particles.stretch, particles.softness,
        *particles.color, particles.opacity,
        particles.glow, min(max(particles.onward, 0.0), 0.95), density, particles.splashes,
        share, share_of_a_splash, particles.splash_size, SPLASH_SECONDS,
        share_of_a_ripple, particles.ripples, _RIPPLES_WIDTH * particles.splash_size, float(told_from),
        min(particles.count, MOST_PARTICLES), lifetimes, splashed, int(particles.around_the_camera),
        splashes_alive(particles, z_up), zlib.crc32(particles.name.encode()) & 0xFFFF, ripples_alive(particles, z_up), rippled,
    )  # fmt: skip
