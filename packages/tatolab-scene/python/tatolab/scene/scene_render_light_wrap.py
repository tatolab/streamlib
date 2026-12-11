# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Light wrap: the set's light spilling onto the edges of a camera card, so a bright screen or
LED strip behind the presenter tints their outline, as light around a person on a real set does.

It is a compositing step, as in film: the light of the set around each pixel, with the card's
video left out, is blurred down to a quarter of the picture in two steps of Jimenez's 13-tap
filter. The tone map adds it to a card's video by how much of the set lies around the pixel, so
it reaches only the band along the card's edge, and by the strength the Scene Render is set to.
"""

from __future__ import annotations

import struct
from typing import Any

from tatolab.stream import log

from .scene_render_images import FULL_SCREEN_TRIANGLE_SLANG
from .scene_render_frame_passes import (
    DRAWN_AND_READ_USAGE,
    HDR_COLOR_FORMAT,
    FinishedLight,
    FramePass,
)

#: How many times the set's light is halved before the tone map reads it.
LIGHT_WRAP_LEVELS = 2

#: The bindings the first step reads the light, the share of it that is video and that video's
#: light through, and the second step reads the first's picture through. Each step's own numbers
#: keep its kernel apart from the other's: the engine shares one kernel between identical
#: shaders, and a batch draws a kernel once.
LIGHT_WRAP_LIGHT_BINDING = "light_wrap_light"
LIGHT_WRAP_SHOWN_BINDING = "light_wrap_shown"
LIGHT_WRAP_VIDEO_BINDING = "light_wrap_video"
LIGHT_WRAP_ABOVE_BINDING = "light_wrap_above"
#: `float share_in_video_alpha;`, the first step's: 1 where the video's share of each pixel is
#: read from the video's alpha rather than the share shown as it arrives.
LIGHT_WRAP_PUSH_CONSTANT_FORMAT = "<f"


def light_wrap_down_slang(level: int) -> str:
    """A step of the light wrap going down: thirteen bilinear reads of the picture above,
    weighted as Jimenez weighs them, into a picture half as wide and tall. The first step reads
    the set's light alone, the light less a card's video, and keeps in alpha the share of each
    pixel that is not video, so each later read holds the set's light premultiplied by how much
    of the set it covers."""
    if level == 0:
        bindings = f"""
struct LightWrapSettings {{
    float share_in_video_alpha;
}};
[[vk::push_constant]] ConstantBuffer<LightWrapSettings> wrap;

[[vk::binding(0, 0)]] Sampler2D {LIGHT_WRAP_LIGHT_BINDING};
[[vk::binding(1, 0)]] Sampler2D {LIGHT_WRAP_SHOWN_BINDING};
[[vk::binding(3, 0)]] Sampler2D {LIGHT_WRAP_VIDEO_BINDING};

float4 read(float2 uv) {{
    float4 video = {LIGHT_WRAP_VIDEO_BINDING}.SampleLevel(uv, 0);
    float video_share = saturate(wrap.share_in_video_alpha > 0.0
        ? video.a : {LIGHT_WRAP_SHOWN_BINDING}.SampleLevel(uv, 0).r);
    float3 set = max({LIGHT_WRAP_LIGHT_BINDING}.SampleLevel(uv, 0).rgb - max(video.rgb, 0.0), 0.0);
    return float4(set, 1.0 - video_share);
}}

void source_size(out uint width, out uint height) {{
    {LIGHT_WRAP_LIGHT_BINDING}.GetDimensions(width, height);
}}
"""
    else:
        bindings = f"""
[[vk::binding({level + 1}, 0)]] Sampler2D {LIGHT_WRAP_ABOVE_BINDING};

float4 read(float2 uv) {{
    return {LIGHT_WRAP_ABOVE_BINDING}.SampleLevel(uv, 0);
}}

void source_size(out uint width, out uint height) {{
    {LIGHT_WRAP_ABOVE_BINDING}.GetDimensions(width, height);
}}
"""
    return bindings + """
float4 main(float4 position : SV_Position) : SV_Target0 {
    uint width, height;
    source_size(width, height);
    float2 texel = 1.0 / float2(float(width), float(height));
    float2 uv = position.xy / float2(float(max(width / 2u, 1u)), float(max(height / 2u, 1u)));
    float4 a = read(uv + texel * float2(-2.0, -2.0));
    float4 b = read(uv + texel * float2(0.0, -2.0));
    float4 c = read(uv + texel * float2(2.0, -2.0));
    float4 d = read(uv + texel * float2(-1.0, -1.0));
    float4 e = read(uv + texel * float2(1.0, -1.0));
    float4 f = read(uv + texel * float2(-2.0, 0.0));
    float4 g = read(uv);
    float4 h = read(uv + texel * float2(2.0, 0.0));
    float4 i = read(uv + texel * float2(-1.0, 1.0));
    float4 j = read(uv + texel * float2(1.0, 1.0));
    float4 k = read(uv + texel * float2(-2.0, 2.0));
    float4 l = read(uv + texel * float2(0.0, 2.0));
    float4 m = read(uv + texel * float2(2.0, 2.0));
    return (d + e + i + j) * 0.125
         + (a + b + g + f) * 0.03125 + (b + c + h + g) * 0.03125
         + (f + g + l + k) * 0.03125 + (g + h + m + l) * 0.03125;
}
"""


def light_wrap_sizes(extent: "tuple[int, int]") -> "list[tuple[int, int]]":
    """The size of each step of the light wrap under a picture `extent` pixels."""
    sizes: "list[tuple[int, int]]" = []
    width, height = extent
    for _ in range(LIGHT_WRAP_LEVELS):
        width, height = max(width // 2, 1), max(height // 2, 1)
        sizes.append((width, height))
    return sizes


class LightWrap:
    """The light wrap's kernels, and the picture each step draws into, held only while the
    light wrap is drawn."""

    def __init__(self, gpu: Any) -> None:
        self.kernels = [
            gpu.create_graphics_kernel(
                color_attachment_formats=[HDR_COLOR_FORMAT],
                vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
                fragment_source=light_wrap_down_slang(level),
                # Only the first step reads the settings, and a kernel whose shaders read no push
                # constants is refused one.
                push_constant_size=struct.calcsize(LIGHT_WRAP_PUSH_CONSTANT_FORMAT) if level == 0 else 0,
                label=f"scene-render-light-wrap-{level}",
            )
            for level in range(LIGHT_WRAP_LEVELS)
        ]
        self.steps: "list[Any]" = []
        self._refused_at: "tuple[int, int] | None" = None

    def passes(
        self, gpu: Any, finished: FinishedLight, extent: "tuple[int, int]"
    ) -> "tuple[list[FramePass], Any]":
        """The steps blurring the set's light around each pixel of `finished`, its video left
        out, and the picture the tone map reads; none, and `None`, where the GPU refuses a step's
        picture, warning once for that size."""
        sizes = light_wrap_sizes(extent)
        if [(step.width, step.height) for step in self.steps] != sizes:
            acquired: "list[Any]" = []
            try:
                for size in sizes:
                    acquired.append(gpu.acquire_texture(*size, HDR_COLOR_FORMAT, DRAWN_AND_READ_USAGE))
            except BaseException as refusal:
                for texture in acquired:
                    texture.close()
                if not isinstance(refusal, RuntimeError):
                    raise
                self.turned_off()
                if self._refused_at != extent:
                    self._refused_at = extent
                    log.warning(f"Scene Render draws without light wrap at {extent[0]}x{extent[1]}: {refusal}")
                return [], None
            self.turned_off()
            self.steps = acquired
            self._refused_at = None
        first = {
            LIGHT_WRAP_LIGHT_BINDING: finished.light,
            LIGHT_WRAP_SHOWN_BINDING: finished.video_share,
            LIGHT_WRAP_VIDEO_BINDING: finished.video,
        }
        settings = struct.pack(LIGHT_WRAP_PUSH_CONSTANT_FORMAT, 1.0 if finished.video_share_in_alpha else 0.0)
        passes = []
        for level, (kernel, target) in enumerate(zip(self.kernels, self.steps)):
            arguments: "dict[str, Any]" = {
                "bindings": first if level == 0 else {LIGHT_WRAP_ABOVE_BINDING: self.steps[level - 1]},
                "color_targets": [target],
                "extent": sizes[level],
                "vertex_count": 3,
            }
            if level == 0:
                arguments["push_constants"] = settings
            passes.append(FramePass("light wrap", kernel, arguments))
        return passes, self.steps[-1]

    def turned_off(self) -> None:
        """Let go of the pictures the light wrap draws into."""
        for step in self.steps:
            step.close()
        self.steps = []
