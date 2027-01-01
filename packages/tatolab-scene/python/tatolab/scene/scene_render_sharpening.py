# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The sharpening that follows Scene Render's anti-aliasing, giving back the fine contrast its
filter takes: averaging a pixel over the points its jitter draws spreads each over its neighbors,
so a brick's joint or a scratch a pixel wide keeps about half of its contrast.

Each pixel is moved away from the four beside it, as far as keeps it within what a display shows
(AMD, "FidelityFX Robust Contrast Adaptive Sharpening", 2021): a faint detail is sharpened in
full, while a hard edge, already at full contrast, is left as it is and takes no halo. The light is
sharpened as it is seen, scaled by exposure and rolled off below 1, and never brightened far past
the brightest around it, so a glint does not swell. Only the picture handed on is sharpened, never the history the next frame reads, which
would sharpen it again every frame.
"""

from __future__ import annotations

import struct
from typing import Any

from .scene_render_frame_passes import (
    DRAWN_AND_READ_USAGE,
    FLOAT32_LARGEST,
    HDR_COLOR_FORMAT,
    FramePass,
)
from .scene_render_frame_program import ExtentOf, PerFrame, ProgramTexture
from .scene_render_images import FULL_SCREEN_TRIANGLE_SLANG

SHARPENED_LIGHT_BINDING = "light_to_sharpen"
SHARPENED_VIDEO_BINDING = "video_not_sharpened"

#: How far the sharpening goes, from 0, none, to 1, as far as it can without ringing. Here a
#: chess set of stone and brass holds as much fine detail as its path-traced reference.
SHARPNESS = 0.5

#: The most a pixel is brightened to, in how many times the brightest light at and beside it.
MOST_BRIGHTENED = 1.25

#: The exposed light from which a pixel is white whatever is beside it, and rolls off too near 1 to
#: be taken back.
TOO_BRIGHT_TO_SHARPEN = 1000.0

#: `float exposure; float sharpness;`.
SHARPENING_PUSH_CONSTANT_FORMAT = "<2f"

SHARPENING_FRAGMENT_SLANG = f"""
struct Sharpening {{
    float exposure;
    float sharpness;
}};
[[vk::push_constant]] ConstantBuffer<Sharpening> sharpening;

[[vk::binding(0, 0)]] Sampler2D {SHARPENED_LIGHT_BINDING};
[[vk::binding(1, 0)]] Sampler2D {SHARPENED_VIDEO_BINDING};

// The most of each neighbor taken away from a pixel: at a quarter its weights would add up to
// none.
static const float MOST_TAKEN = 0.1875;

float brightest_of(float3 c) {{ return max(c.r, max(c.g, c.b)); }}

// Light as it is seen, rolled off below 1, and back.
float3 seen(float3 light, float exposure) {{
    float3 exposed = max(light * exposure, 0.0);
    return exposed / (1.0 + brightest_of(exposed));
}}
float3 unseen(float3 rolled_off, float exposure) {{
    return rolled_off / max(1.0 - brightest_of(rolled_off), 1e-5) / exposure;
}}

// `here` moved away from the four pixels beside it, each as it is seen, by as much as keeps every
// channel from 0 to 1.
float3 sharpened(float3 here, float3 above, float3 left, float3 right, float3 below, float sharpness) {{
    float3 lowest = min(min(above, left), min(right, below));
    float3 highest = max(max(above, left), max(right, below));
    float3 until_black = min(lowest, here) / max(4.0 * highest, 1e-5);
    float3 until_white = (1.0 - max(highest, here)) / max(4.0 - 4.0 * lowest, 1e-5);
    // A channel dark at all five stays so however much is taken.
    until_black = select(highest + here > 0.0, until_black, 1.0);
    float3 room = min(until_black, until_white);
    float taken = clamp(min(room.r, min(room.g, room.b)), 0.0, MOST_TAKEN) * sharpness;
    float3 sharp = saturate((here - taken * (above + left + right + below)) / (1.0 - 4.0 * taken));
    // The brightest it may be, rolled off as the light is.
    float around = {MOST_BRIGHTENED} * brightest_of(unseen(max(highest, here), 1.0));
    float most = around / (1.0 + around);
    float shown = brightest_of(sharp);
    return shown > most ? sharp * (most / shown) : sharp;
}}

float4 main(float4 position : SV_Position) : SV_Target0 {{
    int2 pixel = int2(position.xy);
    uint width, height;
    {SHARPENED_LIGHT_BINDING}.GetDimensions(width, height);
    float4 here = {SHARPENED_LIGHT_BINDING}.Load(int3(pixel, 0));
    if (sharpening.exposure <= 0.0 || brightest_of(here.rgb) * sharpening.exposure >= {TOO_BRIGHT_TO_SHARPEN}) return here;
    static const int2 BESIDE[4] = {{ int2(0, -1), int2(-1, 0), int2(1, 0), int2(0, 1) }};
    float3 around[4];
    float video = {SHARPENED_VIDEO_BINDING}.Load(int3(pixel, 0)).a;
    float covered = here.a;
    for (int side = 0; side < 4; side++) {{
        int3 at = int3(clamp(pixel + BESIDE[side], int2(0, 0), int2(int(width), int(height)) - 1), 0);
        float4 there = {SHARPENED_LIGHT_BINDING}.Load(at);
        around[side] = seen(there.rgb, sharpening.exposure);
        covered = min(covered, there.a);
        video = max(video, {SHARPENED_VIDEO_BINDING}.Load(at).a);
    }}
    // A camera card's video is shown as it arrives, and an edge over what is laid behind the
    // picture later has nothing beside it yet to be sharpened against.
    if (video > 0.0 || covered < 0.999) return here;
    float3 sharp = sharpened(seen(here.rgb, sharpening.exposure), around[0], around[1], around[2], around[3],
                             sharpening.sharpness);
    return float4(unseen(sharp, sharpening.exposure), here.a);
}}
"""


class Sharpening:
    """The sharpening's kernel, and the light it draws."""

    def __init__(self, gpu: Any) -> None:
        self._kernel = gpu.create_graphics_kernel(
            color_attachment_formats=[HDR_COLOR_FORMAT],
            vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
            fragment_source=SHARPENING_FRAGMENT_SLANG,
            push_constant_size=struct.calcsize(SHARPENING_PUSH_CONSTANT_FORMAT),
            label="scene-render-sharpening",
        )
        self.light = ProgramTexture("sharpened light", HDR_COLOR_FORMAT, tuple(DRAWN_AND_READ_USAGE), of_the_picture=True)

    def of(self, light: Any, video: Any, exposure: float) -> FramePass:
        """The pass drawing `light`, scaled by `exposure` when it is seen, sharpened into
        `self.light`, but for a camera card's video, whose share `video` holds in its alpha."""
        return FramePass(
            "sharpening",
            self._kernel,
            {
                "bindings": {SHARPENED_LIGHT_BINDING: light, SHARPENED_VIDEO_BINDING: video},
                "color_targets": [self.light],
                "extent": ExtentOf(of_the_picture=True),
                "vertex_count": 3,
                "push_constants": PerFrame(
                    struct.pack(
                        SHARPENING_PUSH_CONSTANT_FORMAT, min(max(exposure, 0.0), FLOAT32_LARGEST), SHARPNESS
                    )
                ),
            },
        )
