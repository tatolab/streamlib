# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Draws the particles a scene's Particles nodes add over a frame's finished light, and the splashes they
make, each lit where it is by the scene's lights.

They are drawn after the anti-aliasing, which finds a moving thing by where the surfaces went and would
smear them, and over the haze they stand in, which takes its part of their light. The kernels are asked
for with the first particles, so a scene without any builds and draws nothing of them.

On a GPU that traces rays, those that fall are first asked whether something stands over them, and the
covered are not drawn: no rain falls through a roof.
"""

from __future__ import annotations

from typing import Any

from tatolab.sdk import log

from .scene_render_frame_passes import HDR_COLOR_FORMAT, NORMALS, NORMALS_FORMAT, FramePass, ProgramTargets
from .scene_render_frame_program import ExtentOf, PerFrame
from .scene_render_particles_covered import CoveredParticles
from .scene_render_particles_numbers import MOST_CLOUDS, MOST_PARTICLES, ParticlesOfAFrame, drawn_for, numbers_of, ripples_alive, splashes_alive
from .scene_render_particles_shaders import (
    PARTICLES_BINDING,
    PARTICLES_COVERED_BINDING,
    PARTICLES_FRAGMENT_SLANG,
    PARTICLES_NEARNESS_BINDING,
    PARTICLES_NORMALS_BINDING,
    PARTICLES_VERTEX_SLANG,
    RIPPLES_FRAGMENT_SLANG,
    RIPPLES_VERTEX_SLANG,
    SPLASHES_FRAGMENT_SLANG,
    SPLASHES_VERTEX_SLANG,
    leaving_out_the_covered,
)
from .scene_render_pass_names import RIPPLES_PASS
from .scene_render_shaders import SCENE_RENDER_PUSH_CONSTANT_SIZE
from .scene_render_shadows import SHADOW_ATLAS_BINDING, SHADOW_ATLAS_SAMPLER
from .scene_render_targets import COLOR_BLEND
from .scene_render_traced_surfaces import rays_view

#: Adds what a ripple leans the water by to the surface's normal, and leaves the roughness beside it.
_ADDED_TO_THE_NORMALS = {
    "src_color_factor": "one",
    "dst_color_factor": "one",
    "src_alpha_factor": "zero",
    "dst_alpha_factor": "one",
}
_CORNERS_OF_A_PARTICLE, _CORNERS_OF_A_SPLASH = 6, 12


def _read_by(kernel: Any, bindings: "dict[str, Any]") -> "dict[str, Any]":
    """Those of `bindings` that `kernel` reads."""
    read = set(kernel.binding_names)
    return {name: bound for name, bound in bindings.items() if name in read}


class ParticlesDrawn:
    """The particles' kernels, asked for with the first ones, and the passes drawing a frame's."""

    PART = CoveredParticles.PART

    def __init__(self) -> None:
        self._requests: "dict[tuple[str, bool], Any]" = {}
        self._refused = False
        self._left_out = 0
        #: What finds those something stands over.
        self.covered = CoveredParticles()

    def _kernel(
        self, gpu: Any, label: str, vertex: str, fragment: str, drawn_in: str = HDR_COLOR_FORMAT, blend: "dict[str, str]" = COLOR_BLEND, lit: bool = True,
        told: bool = False,
    ) -> Any:
        """The kernel `label` once it is built, one leaving out the covered where they are `told`; `None`
        until then, or where the engine refused it."""
        held_as = (label, told)
        if held_as not in self._requests:
            self._requests[held_as] = gpu.request_graphics_kernel(
                color_attachment_formats=[drawn_in],
                color_blend=blend,
                vertex_source=leaving_out_the_covered(vertex) if told else vertex,
                fragment_source=fragment,
                samplers={SHADOW_ATLAS_BINDING: SHADOW_ATLAS_SAMPLER} if lit else {},
                label=label,
                push_constant_size=SCENE_RENDER_PUSH_CONSTANT_SIZE,
            )
        request = self._requests[held_as]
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
            kernel = self._kernel(gpu, "scene-render-ripples", RIPPLES_VERTEX_SLANG, RIPPLES_FRAGMENT_SLANG, NORMALS_FORMAT, _ADDED_TO_THE_NORMALS, False, each.name in self.covered.told_from) if ripples else None
            if kernel is None:
                continue
            numbers = PerFrame(numbers_of(each, frame.time_ns, rays_view(view, extent, 1, 0), 0.0, frame.z_up, self.covered.told_from.get(each.name, 0)))
            drawn.append(
                FramePass(
                    RIPPLES_PASS,
                    kernel,
                    {
                        "bindings": _read_by(kernel, {**scene_bindings, PARTICLES_BINDING: numbers, PARTICLES_NEARNESS_BINDING: nearness, PARTICLES_COVERED_BINDING: self.covered.told}),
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
            numbers = PerFrame(numbers_of(each, frame.time_ns, seen, density, frame.z_up, self.covered.told_from.get(each.name, 0)))
            for label, vertex, fragment, corners in (
                ("scene-render-splashes", SPLASHES_VERTEX_SLANG, SPLASHES_FRAGMENT_SLANG, drawn_for(splashes) * _CORNERS_OF_A_SPLASH if splashes else 0),
                ("scene-render-particles", PARTICLES_VERTEX_SLANG, PARTICLES_FRAGMENT_SLANG, drawn_for(min(each.count, MOST_PARTICLES)) * _CORNERS_OF_A_PARTICLE if each.count > 0 else 0),
            ):
                kernel = self._kernel(gpu, label, vertex, fragment, told=each.name in self.covered.told_from) if corners else None
                if kernel is None:
                    continue
                bindings = {**scene_bindings, PARTICLES_COVERED_BINDING: self.covered.told, PARTICLES_BINDING: numbers, PARTICLES_NEARNESS_BINDING: nearness, PARTICLES_NORMALS_BINDING: targets[NORMALS]}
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
