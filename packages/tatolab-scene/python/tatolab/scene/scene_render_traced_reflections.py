# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render's reflections found with rays where the march across the picture finds none: on a GPU
that traces rays from a dispatch, a shiny surface also shows what is outside the picture or hidden in
it (`scene_render_traced_reflections_shaders`). They go in between the march and its smoothing.

A scene holding a mesh rays cannot be traced through as it is drawn (`scene_render_traced_scene`)
keeps the march alone, as does a GPU that traces no rays. The rays go through camera cards, which only
the march finds. A picture of more than `MOST_PIXELS_TRACED` is traced at half its size
each way, and in one of more than `MOST_PIXELS_WITH_A_RAY_EACH` four pixels share a ray but on the smoothest surfaces.
"""

from __future__ import annotations

import struct
from dataclasses import dataclass
from typing import Any

from .scene_render_frame_passes import DRAWN_AND_READ_USAGE, HDR_BRIGHTEST, NEARNESS, NORMALS, FramePass, ProgramTargets
from .scene_render_frame_program import ExtentOf, Groups, PerFrame, ProgramTexture
from .scene_render_images import FULL_SCREEN_TRIANGLE_SLANG, IMAGE_SAMPLERS
from .scene_render_reflections import DITHER_PHASES, REFLECTIONS_FORMAT, SceneReflections
from .scene_render_shaders import SCENE_RENDER_PUSH_CONSTANT_SIZE
from .scene_render_traced_reflections_shaders import (
    REFLECTIONS_FILLED_FRAGMENT_SLANG,
    REFLECTIONS_LIGHT_RAYS_SLANG,
    REFLECTIONS_MARCHED_BINDING,
    REFLECTIONS_MET_FRAGMENT_SLANG,
    REFLECTIONS_RAYS_SLANG,
    REFLECTIONS_RAYS_VIEW_BINDING,
)
from .scene_render_traced_surfaces import TracedSurfaces, met_view, rays_view
from .scene_render_what_rays_meet import (
    RAYS_BROUGHT_BACK_BINDING,
    RAYS_GROUP,
    RAYS_LIGHT_SEEN_BINDING,
    RAYS_MET_BINDING,
    RAYS_NEARNESS_BINDING,
    RAYS_NORMALS_BINDING,
    RAYS_SCENE_BINDING,
    RAYS_SENT_BINDING,
    RAYS_VIEW_BINDING,
    RAYS_VIEW_FORMAT,
    RAYS_WAY_BINDING,
)

#: The most pixels a picture is traced at as it is: 2560x1440's.
MOST_PIXELS_TRACED = 2560 * 1440
#: The most pixels of a picture of which each has a ray of its own: 1280x720's. In a larger one every other
#: has, the squares of one color of a checkerboard, and the rest in the next frame.
MOST_PIXELS_WITH_A_RAY_EACH = 1280 * 720
_FLOATS_FORMAT = "rgba32_float"


def halvings_to_reflect(extent: "tuple[int, int]") -> int:
    """How many times a picture of `extent` is halved each way for its reflections' rays."""
    halvings = 0
    while (extent[0] >> halvings) * (extent[1] >> halvings) > MOST_PIXELS_TRACED:
        halvings += 1
    return halvings


def squares_traced(extent: "tuple[int, int]", phase: int) -> int:
    """Which pixels of a picture of `extent` have a ray in `phase`, by the colors of a checkerboard: those of
    the first, 1, or of the second, 2, or 0 for all, as in one halved for its rays."""
    if not MOST_PIXELS_WITH_A_RAY_EACH < extent[0] * extent[1] <= MOST_PIXELS_TRACED:
        return 0
    # One color twice after every `DITHER_PHASES` frames, so that neither keeps to one half of the phases the ways
    # are drawn in, nor of the places in a pixel the anti-aliasing looks at.
    return 1 + ((phase + phase // DITHER_PHASES) & 1)


class _Held:
    """What the program holds for a picture halved so many times for its rays."""

    def __init__(self, halvings: int) -> None:
        def held(name: str, texture_format: str, usage: "list[str]", halved: int = halvings) -> ProgramTexture:
            return ProgramTexture(f"reflections {name}", texture_format, tuple(usage), halved, False)

        stored = ["storage_binding", "texture_binding"]
        self.met = held("rays met", _FLOATS_FORMAT, stored)
        self.way = held("ways to a light", _FLOATS_FORMAT, DRAWN_AND_READ_USAGE)
        self.sent = held("light sent", REFLECTIONS_FORMAT, DRAWN_AND_READ_USAGE)
        self.brought_back = held("light brought back", REFLECTIONS_FORMAT, stored)
        self.filled = held("filled", REFLECTIONS_FORMAT, DRAWN_AND_READ_USAGE, 0)

    def names(self) -> "list[str]":
        return [each.name for each in (self.met, self.way, self.sent, self.brought_back, self.filled)]


class TracedReflections:
    """The kernels finding with rays what the march does not."""

    def __init__(self, gpu: Any, frame_gpu: Any) -> None:
        """The graphics kernels come from the full access `gpu`, and the compute kernels from the
        limited access `frame_gpu`, which alone creates them."""
        self._surfaces: "TracedSurfaces | None" = None
        self._held: "dict[int, _Held]" = {}
        self._frame = 0
        #: Whether the GPU traces rays from a dispatch.
        self.served = True
        size = struct.calcsize(RAYS_VIEW_FORMAT)
        try:
            self._rays = frame_gpu.create_compute_kernel(source=REFLECTIONS_RAYS_SLANG, push_constant_size=size)
            self._light_rays = frame_gpu.create_compute_kernel(source=REFLECTIONS_LIGHT_RAYS_SLANG, push_constant_size=size)
        except RuntimeError:
            self.served = False
            return
        self._met = gpu.create_graphics_kernel(
            color_attachment_formats=[_FLOATS_FORMAT, REFLECTIONS_FORMAT],
            vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
            fragment_source=REFLECTIONS_MET_FRAGMENT_SLANG,
            label="scene-render-reflections-met",
            samplers=IMAGE_SAMPLERS,
            push_constant_size=SCENE_RENDER_PUSH_CONSTANT_SIZE,
        )
        self._filled = gpu.create_graphics_kernel(
            color_attachment_formats=[REFLECTIONS_FORMAT],
            vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
            fragment_source=REFLECTIONS_FILLED_FRAGMENT_SLANG,
            label="scene-render-reflections-filled",
        )

    def names(self) -> "list[str]":
        """The name the program holds each of its textures under."""
        return _Held(0).names()

    @property
    def surfaces(self) -> "TracedSurfaces | None":
        """What this frame's rays meet, where they are traced."""
        return self._surfaces

    def follow(self, surfaces: "TracedSurfaces | None") -> None:
        """Find what this frame's march does not on `surfaces`, or where that is `None` nothing."""
        self._surfaces = surfaces

    def of_a_frame(
        self,
        drawn: ProgramTargets,
        extent: "tuple[int, int]",
        view: Any,
        before: "tuple[Any, Any]",
        scene_bindings: "dict[str, Any]",
        constants: Any,
        haze: "tuple[float, tuple[float, float, float]]",
    ) -> "ReflectionsOfAFrame | None":
        """What finds the reflections of a picture `extent` pixels drawn through `view` the march does
        not, from the depth and normals pass's targets in `drawn` and the frame before's light and view
        `before`; `scene_bindings` is what the surfaces read of the scene and its lights, and
        `constants` the block they read, and `haze` that of the air, as its passes take it. `None` where rays do
        not find them."""
        if self._surfaces is None or before[0] is None:
            # Counted from the first frame with them, as the bounced light's are.
            self._frame = 0
            return None
        self._frame += 1
        return ReflectionsOfAFrame(self, self._surfaces, drawn, extent, view, before, scene_bindings, constants, haze, self._frame)


@dataclass
class ReflectionsOfAFrame:
    """What `TracedReflections.of_a_frame` says of one frame, for its march to be filled from."""

    kernels: TracedReflections
    surfaces_met: TracedSurfaces
    drawn: ProgramTargets
    extent: "tuple[int, int]"
    view: Any
    before: "tuple[Any, Any]"
    scene_bindings: "dict[str, Any]"
    constants: Any
    haze: "tuple[float, tuple[float, float, float]]"
    frame: int

    @property
    def rays_met(self) -> ProgramTexture:
        """How far each ray went to what it met, in red, 0 where it met nothing or was not needed, one for
        each of so many pixels, or for every other, `every_other`, those of a row beside each other."""
        halvings = halvings_to_reflect(self.extent)
        return self.kernels._held.setdefault(halvings, _Held(halvings)).met

    @property
    def every_other(self) -> bool:
        """Whether only every other pixel has a ray."""
        return squares_traced(self.extent, 0) != 0

    def fill(self, marched: Any, phase: int) -> "tuple[list[FramePass], Any]":
        """The passes adding to what the march found, `marched`, the ways drawn in `phase`, and the texture
        that then holds both."""
        kernels, surfaces_met = self.kernels, self.surfaces_met
        halvings = halvings_to_reflect(self.extent)
        held = kernels._held.setdefault(halvings, _Held(halvings))
        light_before, viewed_before = self.before
        checkered = squares_traced(self.extent, phase)
        seen = rays_view(self.view, self.extent, 1 << halvings, self.frame, phase % DITHER_PHASES, checkered)
        numbers = PerFrame(seen)
        surfaces = {RAYS_NEARNESS_BINDING: self.drawn[NEARNESS], RAYS_NORMALS_BINDING: self.drawn[NORMALS]}
        across, down = (max(side >> halvings, 1) for side in self.extent)
        if checkered:
            across = -(-across // 2)
        groups = Groups((-(-across // RAYS_GROUP), -(-down // RAYS_GROUP), 1))

        def dispatched(kernel: Any, bindings: "dict[str, Any]") -> FramePass:
            return FramePass(
                SceneReflections.PART,
                kernel,
                {
                    "bindings": {RAYS_SCENE_BINDING: surfaces_met.structure, **surfaces, **bindings},
                    "group_count": groups,
                    "push_constants": numbers,
                },
                SceneReflections.FLAG,
            )

        def drawing(kernel: Any, bindings: "dict[str, Any]", targets: "list[Any]", halved: int, **arguments: Any) -> FramePass:
            # Only what its shader reads, as the kernel refuses the rest.
            read = set(kernel.binding_names)
            return FramePass(
                SceneReflections.PART,
                kernel,
                {
                    "bindings": {each: bound for each, bound in bindings.items() if each in read},
                    "color_targets": targets,
                    "extent": ExtentOf(halved),
                    "vertex_count": 3,
                    **arguments,
                },
                SceneReflections.FLAG,
            )

        return [
            dispatched(kernels._rays, {RAYS_MET_BINDING: held.met, REFLECTIONS_MARCHED_BINDING: marched}),
            drawing(
                kernels._met,
                {
                    **self.scene_bindings,
                    **surfaces,
                    RAYS_VIEW_BINDING: PerFrame(
                        met_view(seen, self.view, viewed_before, HDR_BRIGHTEST, surfaces_met.lights_cast, self.haze)
                    ),
                    RAYS_LIGHT_SEEN_BINDING: light_before,
                    RAYS_MET_BINDING: held.met,
                    **surfaces_met.bindings,
                },
                [held.way, held.sent],
                halvings,
                push_constants=self.constants,
            ),
            dispatched(
                kernels._light_rays,
                {
                    RAYS_MET_BINDING: held.met,
                    RAYS_WAY_BINDING: held.way,
                    RAYS_SENT_BINDING: held.sent,
                    RAYS_BROUGHT_BACK_BINDING: held.brought_back,
                },
            ),
            drawing(
                kernels._filled,
                {
                    REFLECTIONS_RAYS_VIEW_BINDING: numbers,
                    REFLECTIONS_MARCHED_BINDING: marched,
                    RAYS_BROUGHT_BACK_BINDING: held.brought_back,
                    **surfaces,
                },
                [held.filled],
                0,
            ),
        ], held.filled
