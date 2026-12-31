# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Draws the particles a scene's Particles nodes add over a frame's finished light, and the splashes they
make, each lit where it is by the scene's lights.

They are drawn after the anti-aliasing, which finds a moving thing by where the surfaces went and would
smear them, and over the haze they stand in, which takes its part of their light. The kernels are asked
for with the first particles, so a scene without any builds and draws nothing of them.
"""

from __future__ import annotations

import math
import struct
import zlib
from dataclasses import dataclass
from typing import Any

from tatolab.sdk import log

from .scene_render_frame_passes import HDR_COLOR_FORMAT, NORMALS, NORMALS_FORMAT, FramePass, ProgramTargets
from .scene_render_frame_program import ExtentOf, PerFrame
from .scene_render_particles_shaders import (
    PARTICLES_BINDING,
    PARTICLES_FRAGMENT_SLANG,
    PARTICLES_NEARNESS_BINDING,
    PARTICLES_NORMALS_BINDING,
    PARTICLES_OWN_FORMAT,
    PARTICLES_VERTEX_SLANG,
    RIPPLES_FRAGMENT_SLANG,
    RIPPLES_VERTEX_SLANG,
    SPLASHES_FRAGMENT_SLANG,
    SPLASHES_VERTEX_SLANG,
)
from .scene_render_shaders import SCENE_RENDER_PUSH_CONSTANT_SIZE
from .scene_render_shadows import SHADOW_ATLAS_BINDING, SHADOW_ATLAS_SAMPLER
from .scene_render_targets import COLOR_BLEND
from .scene_render_traced_surfaces import rays_view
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
#: Adds what a ripple leans the water by to the surface's normal, and leaves the roughness beside it.
_ADDED_TO_THE_NORMALS = {
    "src_color_factor": "one",
    "dst_color_factor": "one",
    "src_alpha_factor": "zero",
    "dst_alpha_factor": "one",
}
_CORNERS_OF_A_PARTICLE, _CORNERS_OF_A_SPLASH = 6, 12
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


def drawn_for(count: int) -> int:
    """How many are drawn for `count`, those past it nowhere: the next power of two, so a frame's program
    is declared again only as the count passes one."""
    return 1 << max(count - 1, 0).bit_length()


def _gone_by(time_ns: int, lasts: float) -> "tuple[int, float]":
    """How many spans of `lasts` seconds have gone by at `time_ns`, and the share of the one now."""
    span = max(int(lasts * 1e9), 1)
    return time_ns // span & 0xFFFFFFFF, time_ns % span / span


def numbers_of(particles: AddedParticles, time_ns: int, seen: bytes, density: float, z_up: bool) -> bytes:
    """What the shaders read of `particles` at `time_ns` beside `seen`, `rays_view`'s numbers."""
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
        share_of_a_ripple, particles.ripples, _RIPPLES_WIDTH * particles.splash_size, 0.0,
        min(particles.count, MOST_PARTICLES), lifetimes, splashed, int(particles.around_the_camera),
        splashes_alive(particles, z_up), zlib.crc32(particles.name.encode()) & 0xFFFF, ripples_alive(particles, z_up), rippled,
    )  # fmt: skip


def _read_by(kernel: Any, bindings: "dict[str, Any]") -> "dict[str, Any]":
    """Those of `bindings` that `kernel` reads."""
    read = set(kernel.binding_names)
    return {name: bound for name, bound in bindings.items() if name in read}


class ParticlesDrawn:
    """The particles' kernels, asked for with the first ones, and the passes drawing a frame's."""

    PART = "particles"

    def __init__(self) -> None:
        self._requests: "dict[str, Any]" = {}
        self._refused = False
        self._left_out = 0

    def _kernel(
        self, gpu: Any, label: str, vertex: str, fragment: str, drawn_in: str = HDR_COLOR_FORMAT, blend: "dict[str, str]" = COLOR_BLEND, lit: bool = True
    ) -> Any:
        """The kernel `label` once it is built; `None` until then, or where the engine refused it."""
        if label not in self._requests:
            self._requests[label] = gpu.request_graphics_kernel(
                color_attachment_formats=[drawn_in],
                color_blend=blend,
                vertex_source=vertex,
                fragment_source=fragment,
                samplers={SHADOW_ATLAS_BINDING: SHADOW_ATLAS_SAMPLER} if lit else {},
                label=label,
                push_constant_size=SCENE_RENDER_PUSH_CONSTANT_SIZE,
            )
        request = self._requests[label]
        if request.state == "refused" and not self._refused:
            self._refused = True
            log.warning(f"Scene Render draws without its particles: {request.refusal}")
        return request.kernel() if request.state == "ready" else None

    def ripple_passes(
        self, gpu: Any, frame: ParticlesOfAFrame, targets: ProgramTargets, nearness: Any, extent: "tuple[int, int]", whole: Any, view: Any,
        scene_bindings: "dict[str, Any]", constants: Any,
    ) -> "list[FramePass]":
        """The passes leaning the normals of the water the splashes of `frame`'s particles fall on, drawn
        `extent` pixels as the surfaces are, before the reflections are found by them."""
        drawn = []
        for each in frame.added[:MOST_CLOUDS]:
            ripples = ripples_alive(each, frame.z_up)
            kernel = self._kernel(gpu, "scene-render-ripples", RIPPLES_VERTEX_SLANG, RIPPLES_FRAGMENT_SLANG, NORMALS_FORMAT, _ADDED_TO_THE_NORMALS, lit=False) if ripples else None
            if kernel is None:
                continue
            numbers = PerFrame(numbers_of(each, frame.time_ns, rays_view(view, extent, 1, 0), 0.0, frame.z_up))
            drawn.append(
                FramePass(
                    self.PART,
                    kernel,
                    {
                        "bindings": _read_by(kernel, {**scene_bindings, PARTICLES_BINDING: numbers, PARTICLES_NEARNESS_BINDING: nearness}),
                        "color_targets": [targets[NORMALS]],
                        "extent": whole,
                        "vertex_count": drawn_for(ripples) * _CORNERS_OF_A_PARTICLE,
                        "push_constants": constants,
                        "keep": [targets[NORMALS]],
                    },
                )
            )
        return drawn

    def passes(
        self,
        gpu: Any,
        frame: ParticlesOfAFrame,
        targets: ProgramTargets,
        light: Any,
        nearness: Any,
        extent: "tuple[int, int]",
        view: Any,
        density: float,
        scene_bindings: "dict[str, Any]",
        constants: Any,
    ) -> "list[FramePass]":
        """The passes drawing `frame`'s particles into `light`, a picture `extent` pixels seen through
        `view` that shows surfaces as near as `nearness`, in haze `density` thick; `scene_bindings` is
        what the surfaces read of the scene and its lights, and `constants` the block they read."""
        shown = [each for each in frame.added if each.count > 0 or each.splashes > 0]
        if len(shown) > MOST_CLOUDS and len(shown) != self._left_out:
            log.warning(f"Scene Render draws the particles of {MOST_CLOUDS} nodes, and leaves out {len(shown) - MOST_CLOUDS}")
        self._left_out = len(shown)
        if not shown:
            return []
        seen = rays_view(view, extent, 1, 0)
        drawn = []
        for each in shown[:MOST_CLOUDS]:
            splashes = splashes_alive(each, frame.z_up)
            numbers = PerFrame(numbers_of(each, frame.time_ns, seen, density, frame.z_up))
            for label, vertex, fragment, corners in (
                ("scene-render-splashes", SPLASHES_VERTEX_SLANG, SPLASHES_FRAGMENT_SLANG, drawn_for(splashes) * _CORNERS_OF_A_SPLASH if splashes else 0),
                ("scene-render-particles", PARTICLES_VERTEX_SLANG, PARTICLES_FRAGMENT_SLANG, drawn_for(min(each.count, MOST_PARTICLES)) * _CORNERS_OF_A_PARTICLE if each.count > 0 else 0),
            ):
                kernel = self._kernel(gpu, label, vertex, fragment) if corners else None
                if kernel is None:
                    continue
                bindings = {**scene_bindings, PARTICLES_BINDING: numbers, PARTICLES_NEARNESS_BINDING: nearness, PARTICLES_NORMALS_BINDING: targets[NORMALS]}
                drawn.append(
                    FramePass(
                        self.PART,
                        kernel,
                        {
                            "bindings": _read_by(kernel, bindings),
                            "color_targets": [light],
                            "extent": ExtentOf(of_the_picture=True),
                            "vertex_count": corners,
                            "push_constants": constants,
                            "keep": [light],
                        },
                    )
                )
        return drawn
