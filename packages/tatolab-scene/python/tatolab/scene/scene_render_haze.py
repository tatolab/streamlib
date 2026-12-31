# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render's haze: what the air between the eye and the surfaces scatters of the scene's lights, laid
over the picture once its surfaces are drawn, and what it takes of what is seen through it.

`scene_render_haze_shaders` finds it at half the picture's size each way, or a quarter's for a picture of
more than `MOST_PIXELS_HALVED_ONCE`. It draws alike on every GPU: the shadows in it are read from the
shadow atlas, so a light the atlas has no room for shines through what stands in its way there, as does
every light where a camera card does. The dome lights the air as though nothing hid it.
"""

from __future__ import annotations

import struct
from typing import Any

from tatolab.sdk import log

from .scene_render_frame_passes import (
    DRAWN_AND_READ_USAGE,
    HDR_COLOR,
    HDR_COLOR_FORMAT,
    NEARNESS,
    SHOWN_AS_IT_ARRIVES,
    SHOWN_AS_IT_ARRIVES_FORMAT,
    VIDEO_LIGHT,
    VIDEO_LIGHT_FORMAT,
    FramePass,
    ProgramTargets,
)
from .scene_render_frame_program import ExtentOf, PerFrame, ProgramTexture
from .scene_render_haze_shaders import (
    HAZE_BINDING,
    HAZE_LAID_OVER_FRAGMENT_SLANG,
    HAZE_NEARNESS_BINDING,
    HAZE_SCATTERED_BINDING,
    HAZE_SCATTERED_FRAGMENT_SLANG,
)
from .scene_render_images import FULL_SCREEN_TRIANGLE_SLANG
from .scene_render_shaders import SCENE_RENDER_PUSH_CONSTANT_SIZE
from .scene_render_shadows import SHADOW_ATLAS_BINDING, SHADOW_ATLAS_SAMPLER
from .scene_render_targets import COLOR_BLEND
from .scene_render_traced_surfaces import rays_view

HAZE_DESCRIPTION = (
    "How thick the haze in the air is: the light it takes in each unit of the scene's length, "
    "usually a meter, as the exponent of its falling off. 0.02 is a damp night street's, 0.1 a "
    "stage's smoke; 0 for clear air. The scene's lights glow in it, and shadows cut beams through it."
)
HAZE_COLOR_DESCRIPTION = "The color the haze sends light on in; black takes light and sends none on"

#: The most pixels a picture's haze is found at half its size each way: 2560x1440's.
MOST_PIXELS_HALVED_ONCE = 2560 * 1440


def halvings_to_haze(extent: "tuple[int, int]") -> int:
    """How many times a picture of `extent` is halved each way for its haze."""
    return 1 if extent[0] * extent[1] <= MOST_PIXELS_HALVED_ONCE else 2


class Haze:
    """The haze's kernels, and the texture its light is found in, which the frame program holds while
    there is haze."""

    #: The part of the frame the haze's texture belongs to, which a refusal names.
    PART = "haze"

    def __init__(self, gpu: Any) -> None:
        self._scattered = gpu.create_graphics_kernel(
            color_attachment_formats=[HDR_COLOR_FORMAT],
            vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
            fragment_source=HAZE_SCATTERED_FRAGMENT_SLANG,
            samplers={SHADOW_ATLAS_BINDING: SHADOW_ATLAS_SAMPLER},
            label="scene-render-haze-scattered",
            push_constant_size=SCENE_RENDER_PUSH_CONSTANT_SIZE,
        )
        self._laid_over = gpu.create_graphics_kernel(
            color_attachment_formats=[HDR_COLOR_FORMAT, SHOWN_AS_IT_ARRIVES_FORMAT, VIDEO_LIGHT_FORMAT],
            color_blend=COLOR_BLEND,
            vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
            fragment_source=HAZE_LAID_OVER_FRAGMENT_SLANG,
            label="scene-render-haze-laid-over",
        )
        self._found = {
            halvings: ProgramTexture("haze", HDR_COLOR_FORMAT, tuple(DRAWN_AND_READ_USAGE), halvings) for halvings in (1, 2)
        }
        self._refused_at: "tuple[int, int] | None" = None

    def names(self) -> "list[str]":
        """The name the program holds its texture under."""
        return [self._found[1].name]

    def passes(
        self,
        drawn: ProgramTargets,
        extent: "tuple[int, int]",
        view: Any,
        haze: "tuple[float, tuple[float, float, float]]",
        scene_bindings: "dict[str, Any]",
        constants: Any,
    ) -> "list[FramePass]":
        """The passes finding the light `haze`, how thick it is and the linear color it sends light on
        in, sends the eye of a picture `extent` pixels drawn through `view`, and laying it over that in
        `drawn`; `scene_bindings` is what the surfaces read of the scene and its lights, and `constants`
        the block they read."""
        density, color = haze
        halvings = halvings_to_haze(extent)
        found = self._found[halvings]
        air = PerFrame(rays_view(view, extent, 1 << halvings, 0) + struct.pack("<4f", *color, density))
        ours = {HAZE_BINDING: air, HAZE_NEARNESS_BINDING: drawn[NEARNESS]}
        # Only what its shader reads, as the kernel refuses the rest.
        read = set(self._scattered.binding_names)
        targets = [drawn[HDR_COLOR], drawn[SHOWN_AS_IT_ARRIVES], drawn[VIDEO_LIGHT]]
        return [
            FramePass(
                self.PART,
                self._scattered,
                {
                    "bindings": {name: bound for name, bound in {**scene_bindings, **ours}.items() if name in read},
                    "color_targets": [found],
                    "extent": ExtentOf(halvings),
                    "vertex_count": 3,
                    "push_constants": constants,
                },
            ),
            FramePass(
                self.PART,
                self._laid_over,
                {
                    "bindings": {**ours, HAZE_SCATTERED_BINDING: found},
                    "color_targets": targets,
                    "extent": ExtentOf(),
                    "vertex_count": 3,
                    "keep": targets,
                },
            ),
        ]

    def refused(self, extent: "tuple[int, int]", reason: str) -> None:
        """The engine could not hold the haze's texture at `extent`, for `reason`: warned about once
        for the size, and the picture is drawn without haze."""
        if self._refused_at != extent:
            self._refused_at = extent
            log.warning(f"Scene Render draws without haze at {extent[0]}x{extent[1]}: {reason}")

    def drawn(self) -> None:
        """A frame was drawn with haze, so a later refusal is warned about again."""
        self._refused_at = None
