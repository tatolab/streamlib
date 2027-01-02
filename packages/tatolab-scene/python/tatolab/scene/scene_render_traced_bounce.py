# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render's bounced light found with rays, in place of the scan of the picture: on a GPU that
traces rays from a dispatch, a surface is lit by all the surfaces around it, also those outside the
picture or hidden in it (`scene_render_traced_bounce_shaders`). What the rays find takes the place of
the scan's own first pass, and the averages after it stay as they are.

A scene holding a mesh rays cannot be traced through as it is drawn (`scene_render_traced_scene`)
keeps the scan, as does a GPU that traces no rays. The rays go through camera cards, which are cut out
by a video's mask: they send the surfaces around them no light, and hide none from them.
"""

from __future__ import annotations

import struct
from typing import Any

from .scene_render_bounce import BOUNCE_FORMAT, BRIGHTEST_BOUNCED, BouncedLight, LightTheRaysFound, halvings_to_scan
from .scene_render_frame_passes import DRAWN_AND_READ_USAGE, HDR_BRIGHTEST, NEARNESS, NORMALS, FramePass, ProgramTargets
from .scene_render_frame_program import ExtentOf, Groups, PerFrame, ProgramTexture
from .scene_render_images import FULL_SCREEN_TRIANGLE_SLANG, IMAGE_SAMPLERS
from .scene_render_lights_at_hand import LIGHTS_AT_HAND_BINDING
from .scene_render_shaders import SCENE_RENDER_PUSH_CONSTANT_SIZE
from .scene_render_traced_bounce_shaders import (
    BOUNCE_LIGHT_RAYS_SLANG,
    BOUNCE_MET_FRAGMENT_SLANG,
    BOUNCE_MOTION_BINDING,
    BOUNCE_OVER_THE_FRAMES_FRAGMENT_SLANG,
    BOUNCE_RAYS_SLANG,
    BOUNCE_SO_FAR_BINDINGS,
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

_FLOATS_FORMAT = "rgba32_float"


class _Held:
    """What the program holds for a picture halved so many times for its rays."""

    def __init__(self, halvings: int) -> None:
        def held(name: str, texture_format: str, usage: "list[str]", history: bool = False) -> ProgramTexture:
            return ProgramTexture(f"bounce {name}", texture_format, tuple(usage), halvings, history)

        stored = ["storage_binding", "texture_binding"]
        self.met = held("rays met", _FLOATS_FORMAT, stored)
        self.way = held("ways to a light", _FLOATS_FORMAT, DRAWN_AND_READ_USAGE)
        self.sent = held("light sent", BOUNCE_FORMAT, DRAWN_AND_READ_USAGE)
        self.brought_back = held("light brought back", BOUNCE_FORMAT, stored)
        self.so_far = (
            held("light so far", BOUNCE_FORMAT, DRAWN_AND_READ_USAGE, True),
            held("sky and frames so far", _FLOATS_FORMAT, DRAWN_AND_READ_USAGE, True),
        )

    def names(self) -> "list[str]":
        return [each.name for each in (self.met, self.way, self.sent, self.brought_back, *self.so_far)]


class TracedBounce:
    """The kernels finding the bounced light with rays, and the surfaces they meet."""

    def __init__(self, gpu: Any, frame_gpu: Any) -> None:
        """The graphics kernels come from the full access `gpu`, and the compute kernels from the
        limited access `frame_gpu`, which alone creates them."""
        self._surfaces: "TracedSurfaces | None" = None
        self._held: "dict[int, _Held]" = {}
        self._frame = 0
        # The size of the picture whose rays the average holds, and of the one laid out.
        self._extent_before: "tuple[int, int] | None" = None
        self._extent_planned: "tuple[int, int] | None" = None
        #: Whether the GPU traces rays from a dispatch.
        self.served = True
        size = struct.calcsize(RAYS_VIEW_FORMAT)
        try:
            self._rays = frame_gpu.create_compute_kernel(source=BOUNCE_RAYS_SLANG, push_constant_size=size)
            self._light_rays = frame_gpu.create_compute_kernel(source=BOUNCE_LIGHT_RAYS_SLANG, push_constant_size=size)
        except RuntimeError:
            self.served = False
            return
        self._met = gpu.create_graphics_kernel(
            color_attachment_formats=[_FLOATS_FORMAT, BOUNCE_FORMAT],
            vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
            fragment_source=BOUNCE_MET_FRAGMENT_SLANG,
            label="scene-render-bounce-met",
            samplers=IMAGE_SAMPLERS,
            push_constant_size=SCENE_RENDER_PUSH_CONSTANT_SIZE,
        )
        self._over_the_frames = gpu.create_graphics_kernel(
            color_attachment_formats=[BOUNCE_FORMAT, BOUNCE_FORMAT, BOUNCE_FORMAT, _FLOATS_FORMAT],
            vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
            fragment_source=BOUNCE_OVER_THE_FRAMES_FRAGMENT_SLANG,
            label="scene-render-bounce-over-the-frames",
        )

    def names(self) -> "list[str]":
        """The name the program holds each of its textures under."""
        return _Held(0).names()

    @property
    def surfaces(self) -> "TracedSurfaces | None":
        """What this frame's rays meet, where they are traced."""
        return self._surfaces

    def follow(self, surfaces: "TracedSurfaces | None") -> None:
        """Find this frame's bounced light on `surfaces`, or where that is `None` none of it."""
        self._surfaces = surfaces

    @property
    def finds_it(self) -> bool:
        """Whether this frame's rays find the bounced light."""
        return self._surfaces is not None

    def passes(
        self,
        drawn: ProgramTargets,
        extent: "tuple[int, int]",
        view: Any,
        before: "tuple[Any, Any]",
        exposure: float,
        motion: Any,
        scene_bindings: "dict[str, Any]",
        constants: Any,
    ) -> "LightTheRaysFound | None":
        """The passes finding what light this frame's rays bring back to a picture `extent` pixels
        drawn through `view`, from the depth and normals pass's targets in `drawn` and the frame
        before's light and view `before`, and what averages it over the frames, each pixel having
        moved by `motion`; `scene_bindings` is what the surfaces read of the scene and its lights, and
        `constants` the block they read. `None` where rays do not find it, or no light of a frame
        before is held to read."""
        surfaces_met = self._surfaces
        if surfaces_met is None or before[0] is None:
            return None
        # One ray for every other pixel each way of those the averages run over.
        halvings = halvings_to_scan(extent) + 1
        held = self._held.setdefault(halvings, _Held(halvings))
        light_before, viewed_before = before
        seen = rays_view(view, extent, 1 << halvings, self._frame)
        most_sent = min(BRIGHTEST_BOUNCED / max(exposure, 1e-6), HDR_BRIGHTEST)
        numbers = PerFrame(seen)
        surfaces = {RAYS_NEARNESS_BINDING: drawn[NEARNESS], RAYS_NORMALS_BINDING: drawn[NORMALS]}
        across, down = (max(side >> halvings, 1) for side in extent)
        groups = Groups((-(-across // RAYS_GROUP), -(-down // RAYS_GROUP), 1))

        def dispatched(kernel: Any, bindings: "dict[str, Any]") -> FramePass:
            return FramePass(
                BouncedLight.PART,
                kernel,
                {
                    "bindings": {RAYS_SCENE_BINDING: surfaces_met.structure, **surfaces, **bindings},
                    "group_count": groups,
                    "push_constants": numbers,
                },
                BouncedLight.FLAG,
            )

        read = set(self._met.binding_names)
        met_bindings = {
            **scene_bindings,
            **surfaces,
            RAYS_VIEW_BINDING: PerFrame(met_view(seen, view, viewed_before, most_sent, surfaces_met.lights_cast)),
            RAYS_LIGHT_SEEN_BINDING: light_before,
            RAYS_MET_BINDING: held.met,
            **surfaces_met.bindings,
        }
        passes = [
            dispatched(self._rays, {RAYS_MET_BINDING: held.met}),
            FramePass(
                BouncedLight.PART,
                self._met,
                {
                    # Only what its shader reads, as the kernel refuses the rest.
                    "bindings": {each: bound for each, bound in met_bindings.items() if each in read},
                    "color_targets": [held.way, held.sent],
                    "extent": ExtentOf(halvings),
                    "vertex_count": 3,
                    "push_constants": constants,
                },
                BouncedLight.FLAG,
            ),
            dispatched(
                self._light_rays,
                {
                    RAYS_MET_BINDING: held.met,
                    RAYS_WAY_BINDING: held.way,
                    RAYS_SENT_BINDING: held.sent,
                    RAYS_BROUGHT_BACK_BINDING: held.brought_back,
                },
            ),
        ]
        self._extent_planned = extent if viewed_before is not None else None
        return LightTheRaysFound(
            passes=passes,
            averaged_by=self._over_the_frames,
            averaged_from={
                RAYS_BROUGHT_BACK_BINDING: held.brought_back,
                BOUNCE_MOTION_BINDING: motion,
                LIGHTS_AT_HAND_BINDING: scene_bindings[LIGHTS_AT_HAND_BINDING],
                **dict(zip(BOUNCE_SO_FAR_BINDINGS, (each.previous for each in held.so_far))),
            },
            kept=[each.current for each in held.so_far],
            goes_on=self._extent_before == extent,
        )

    def drawn(self, with_it: bool) -> None:
        """A frame was drawn, `with_it` bounced light or without, and is the one before the next."""
        found = with_it and self.finds_it
        self._extent_before = self._extent_planned if found else None
        self._extent_planned = None
        # Counted from the first frame with it, so pictures don't depend on how long it was off.
        self._frame = self._frame + 1 if found else 0
