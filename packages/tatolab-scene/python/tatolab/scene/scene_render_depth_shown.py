# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""How near what each pixel shows is, for a Depth Of Field node to blur it by: as near as its surface,
and what a mirror shows as near as the whole way its light travels, from the eye to the mirror and on.

The surfaces' shaders say how much of a pixel's light is mirrored (`scene_render_color_pass_outputs`),
and the reflections how far away what they met is: the march across the picture, drawn with a kernel
that also keeps that, and the rays where it met nothing. Where neither met anything the mirror shows the
dome, as far away as anything is. Nearness falls as 1 over the distance does, and so does the size of a
lens's disc, so a pixel partly mirrored lies between the two. A pixel has one disc for both, so one
mostly mirrored is as far away as what it mirrors, and a glossy plastic's as its surface.

Only a lens that blurs has any of it drawn, or the surfaces draw with the shaders that say what they
mirror: for any other the picture's own depth is handed on.
"""

from __future__ import annotations

import struct
from typing import Any

from tatolab.sdk import log

from .scene_render_frame_passes import (
    COPY_OUT,
    DRAWN_AND_READ_USAGE,
    NEARNESS,
    SHOWN_AS_IT_ARRIVES,
    FramePass,
    ProgramTargets,
)
from .scene_render_frame_program import Choice, ExtentOf, FrameCopy, PerFrame, ProgramExport, ProgramTexture
from .scene_render_images import FULL_SCREEN_TRIANGLE_SLANG
from .scene_render_occlusion import rays_of
from .scene_render_reflections import (
    REFLECTIONS_FORMAT,
    REFLECTIONS_SPARSE_TRACE_KEEPING_HOW_FAR_FRAGMENT_SLANG,
    REFLECTIONS_TRACE_KEEPING_HOW_FAR_FRAGMENT_SLANG,
    HowFarTheMarchMet,
)
from .scene_render_targets import DEPTH_DRAWN_USAGE, DEPTH_TEXTURE_FORMAT

DEPTH_SHOWN_DESCRIPTION = (
    "How near what each pixel shows is, as `depth` says it, but for a mirror: what one shows is as far "
    "away as its light travels, to the mirror and on. Link it to a Depth Of Field node's `depth`"
)

#: How far from a mirroring surface what the march met is, in the scene's units; 0 where it met nothing.
HOW_FAR_FORMAT = "r16_float"
_RAYS_MET_FORMAT = "rgba32_float"

HANDED_ON_NEARNESS_BINDING = "handed_on_nearness"
SURFACES_NEARNESS_BINDING = "surfaces_nearness"
MIRRORED_SHARE_BINDING = "mirrored_share"
MARCH_MET_BINDING = "march_met"
RAYS_MET_FOR_THE_DEPTH_BINDING = "rays_met_for_the_depth"

#: `float4 direction, direction_x, direction_y;`: which way each pixel's ray runs for each 1 of depth,
#: affine in the pixel's place on the picture from -1 to 1, with the near and far depths in the fourth
#: numbers of the first two, and in the last's 1 where only every other pixel has a ray, or 0.
DEPTH_SHOWN_PUSH_CONSTANT_FORMAT = "<12f"

DEPTH_SHOWN_FRAGMENT_SLANG = f"""
struct Seen {{
    float4 direction_and_near;
    float4 direction_x_and_far;
    float4 direction_y_and_every_other;
}};
[[vk::push_constant]] ConstantBuffer<Seen> seen;

// As `depth` hands it on, which the picture is as large as, and as the scene was drawn, maybe smaller.
[[vk::binding(0, 0)]] Sampler2D {HANDED_ON_NEARNESS_BINDING};
[[vk::binding(1, 0)]] Sampler2D {SURFACES_NEARNESS_BINDING};
[[vk::binding(2, 0)]] Sampler2D {MIRRORED_SHARE_BINDING};
[[vk::binding(3, 0)]] Sampler2D {MARCH_MET_BINDING};
[[vk::binding(4, 0)]] Sampler2D {RAYS_MET_FOR_THE_DEPTH_BINDING};

// The share of its light a pixel mirrors up to which it is as near as its surface, and from which as what
// it mirrors: a smooth surface of no metal seen straight on, and water seen from a little above it.
static const float NEAR_AS_ITS_SURFACE_TO = 0.1;
static const float NEAR_AS_MIRRORED_FROM = 0.6;

// How near what a flat mirror `nearness` near shows is, `way` from the mirror: straight on behind it, along
// the eye's own ray, which runs `along` for each 1 of depth between the `near` and `far` depths.
float nearness_shown_by_a_mirror(float nearness, float way, float3 along, float near, float far) {{
    float each_nearness = 1.0 / near - 1.0 / far;
    float depth = 1.0 / (nearness * each_nearness + 1.0 / far) + way / length(along);
    return saturate((1.0 / depth - 1.0 / far) / each_nearness);
}}

int2 size_of(Sampler2D texture) {{
    uint width, height;
    texture.GetDimensions(width, height);
    return int2(int(width), int(height));
}}

// How near what the surface at `pixel`, `nearness` near, mirrors is: 0, as far as anything, where
// neither the march nor a ray met anything, which shows the dome, and less where no ray looked.
float mirrored_nearness(int2 pixel, int2 size, float nearness) {{
    float way = {MARCH_MET_BINDING}.Load(int3(pixel, 0)).r;
    if (way <= 0.0) {{
        // One ray for each of so many pixels in a large picture.
        int2 rays = size_of({RAYS_MET_FOR_THE_DEPTH_BINDING});
        if (rays.x <= 1) return 0.0;
        int2 traced = min(pixel * rays / size, rays - 1);
        // Or for every other, those of a row beside each other.
        if (seen.direction_y_and_every_other.w > 0.5) traced.x /= 2;
        way = {RAYS_MET_FOR_THE_DEPTH_BINDING}.Load(int3(traced, 0)).r;
    }}
    if (way <= 0.0) return way;
    float2 at = (float2(pixel) + 0.5) / float2(size) * 2.0 - 1.0;
    float3 along = seen.direction_and_near.xyz + at.x * seen.direction_x_and_far.xyz + at.y * seen.direction_y_and_every_other.xyz;
    return nearness_shown_by_a_mirror(nearness, way, along, seen.direction_and_near.w, seen.direction_x_and_far.w);
}}

float main(float4 position : SV_Position) : SV_Target0 {{
    int2 handed_on = int2(position.xy);
    float nearness = {HANDED_ON_NEARNESS_BINDING}.Load(int3(handed_on, 0)).r;
    int2 size = size_of({SURFACES_NEARNESS_BINDING});
    int2 pixel = min(handed_on * size / size_of({HANDED_ON_NEARNESS_BINDING}), size - 1);
    float mirrored = smoothstep(NEAR_AS_ITS_SURFACE_TO, NEAR_AS_MIRRORED_FROM, {MIRRORED_SHARE_BINDING}.Load(int3(pixel, 0)).g);
    // A first frame's reflections are not found yet.
    if (nearness <= 0.0 || mirrored <= 0.0 || size_of({MARCH_MET_BINDING}).x <= 1) return nearness;
    // What a surface not quite smooth is found to mirror differs from pixel to pixel.
    float sum = 0.0;
    float weights = 0.0;
    for (int beside = 0; beside < 9; beside++) {{
        int2 at = clamp(pixel + int2(beside % 3 - 1, beside / 3 - 1), int2(0, 0), size - 1);
        float there = {SURFACES_NEARNESS_BINDING}.Load(int3(at, 0)).r;
        if (abs(there - nearness) > 0.02 * nearness) continue;
        float shown = mirrored_nearness(at, size, there);
        // The march met what the pixel a ray stands for mirrors, and nothing traced this one's.
        if (shown < 0.0) continue;
        sum += shown;
        weights += 1.0;
    }}
    return weights > 0.0 ? lerp(nearness, sum / weights, mirrored) : nearness;
}}
"""


def depth_shown_numbers(view: Any, every_other: bool = False) -> bytes:
    """The block the pass reads for a picture drawn through `view`, `every_other` pixel of which has a ray."""
    _, directions = rays_of(view)
    near, far = view[3], view[4]
    return struct.pack(
        DEPTH_SHOWN_PUSH_CONSTANT_FORMAT,
        *(number for row, fourth in zip(directions, (near, far, float(every_other))) for number in (*row, fourth)),
    )


class _MadeOnce:
    """What every camera of a node finds it with: its kernels, as the engine builds them, and what
    stands in for what neither the march nor a ray met."""

    def __init__(self) -> None:
        self.requests: "list[Any] | None" = None
        self.nothing_met: "tuple[Any, Any] | None" = None
        self.cannot_be_built = False


class DepthShown:
    """The pass finding how near what each pixel shows is, its kernel and the march's asked for by the
    first frame that needs them, and what the frame program holds and hands on for it."""

    #: The part of the frame its textures belong to, which a refusal names.
    PART = "depth shown"

    def __init__(self, ring: Any, beside: "DepthShown | None" = None) -> None:
        """It is handed on through `ring`. `beside` is another camera's, whose kernels find this one's too."""
        self.ring = ring
        self._made = _MadeOnce() if beside is None else beside._made
        self._export = ProgramExport(ring)
        self._how_far = ProgramTexture("reflections how far", HOW_FAR_FORMAT, tuple(DRAWN_AND_READ_USAGE))
        self._found = ProgramTexture(self.PART, DEPTH_TEXTURE_FORMAT, tuple(DEPTH_DRAWN_USAGE), of_the_picture=True)
        self._refused_at: "tuple[int, int] | None" = None
        #: Whether the last frame drawn handed it on, which the picture's own depth stands for otherwise.
        self.handed_on = False

    def names(self) -> "list[str]":
        """The name the program holds each of its textures under."""
        return [self._how_far.name, self._found.name]

    def kept_by_the_march(self, gpu: Any) -> "HowFarTheMarchMet | None":
        """What this frame's march keeps how far away what it met is with, or `None` until the kernels
        are built, and where one cannot be, warned about once."""
        if self._made.cannot_be_built:
            return None
        if self._made.requests is None:
            self._made.requests = [
                gpu.request_graphics_kernel(
                    color_attachment_formats=formats,
                    vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
                    fragment_source=fragment,
                    label=label,
                    push_constant_size=push_constant_size,
                )
                for formats, fragment, label, push_constant_size in (
                    ([REFLECTIONS_FORMAT, HOW_FAR_FORMAT], REFLECTIONS_TRACE_KEEPING_HOW_FAR_FRAGMENT_SLANG, "scene-render-reflections-how-far", 0),
                    ([REFLECTIONS_FORMAT, HOW_FAR_FORMAT], REFLECTIONS_SPARSE_TRACE_KEEPING_HOW_FAR_FRAGMENT_SLANG, "scene-render-reflections-sparse-how-far", 0),
                    ([DEPTH_TEXTURE_FORMAT], DEPTH_SHOWN_FRAGMENT_SLANG, "scene-render-depth-shown", struct.calcsize(DEPTH_SHOWN_PUSH_CONSTANT_FORMAT)),
                )
            ]
        for request in self._made.requests:
            if request.state == "refused":
                self._made.cannot_be_built = True
                log.warning(f"Scene Render hands on its depth without what mirrors show: {request.refusal}")
        if any(request.state != "ready" for request in self._made.requests):
            return None
        return HowFarTheMarchMet(self._how_far, self._made.requests[0].kernel(), self._made.requests[1].kernel())

    def passes(
        self, gpu: Any, drawn: ProgramTargets, view: Any, handed_on: Any, rays_met: Any, every_other: bool, traced: bool
    ) -> "tuple[list[FramePass], list[FrameCopy]]":
        """The pass finding it from the nearness `handed_on` as `depth`, what `drawn` holds of the scene
        drawn through `view`, and how far this frame's march and its rays went to what they met,
        `rays_met` or `None`, which `every_other` pixel has, where its reflections are `traced`; and the copy handing it on."""
        assert self._made.requests is not None
        if self._made.nothing_met is None:
            march, rays = (
                gpu.acquire_texture(1, 1, texture_format, DRAWN_AND_READ_USAGE, stays_in_the_node=True)
                for texture_format in (HOW_FAR_FORMAT, _RAYS_MET_FORMAT)
            )
            self._made.nothing_met = march, rays
        march, rays = self._made.nothing_met
        found = 0 if traced else 1
        return [
            FramePass(
                self.PART,
                self._made.requests[2].kernel(),
                {
                    "bindings": {
                        HANDED_ON_NEARNESS_BINDING: handed_on,
                        SURFACES_NEARNESS_BINDING: drawn[NEARNESS],
                        MIRRORED_SHARE_BINDING: drawn[SHOWN_AS_IT_ARRIVES],
                        MARCH_MET_BINDING: Choice((self._how_far, march), found),
                        RAYS_MET_FOR_THE_DEPTH_BINDING: rays if rays_met is None else Choice((rays_met, rays), found),
                    },
                    "color_targets": [self._found],
                    "extent": ExtentOf(of_the_picture=True),
                    "vertex_count": 3,
                    "push_constants": PerFrame(depth_shown_numbers(view, every_other)),
                },
            )
        ], [FrameCopy(self._found, self._export, COPY_OUT)]

    def refused(self, extent: "tuple[int, int]", reason: str) -> None:
        """The engine could not hold its textures at `extent`, for `reason`: warned about once for the
        size, and the picture's own depth is handed on."""
        if self._refused_at != extent:
            self._refused_at = extent
            log.warning(f"Scene Render hands on its depth without what mirrors show at {extent[0]}x{extent[1]}: {reason}")

    def drawn(self, handed_on: bool) -> None:
        """A frame was drawn, and it `handed_on` how near what it shows is or not."""
        self.handed_on = handed_on
        if handed_on:
            self._refused_at = None
