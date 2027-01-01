# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Which parts of Scene Render's picture are plain enough to work out their surfaces' light for two or
four pixels at once, told for each tile of it by the frame before.

Most of a dark street or a wall changes too little from a pixel to the next to be seen changing, and the
light of its surfaces is most of what a frame costs. Each tile is looked at where the frame before had
it: where the brightness a display shows hardly differs between neighboring pixels across, down or both,
the draws of this frame's surfaces shade a pixel for two that way (Yang et al., "Visually Lossless
Content and Motion Adaptive Shading in Games", 2019). Edges and depth stay as sharp as they were. A
tile goes by the least plain sixteenth of it, so a letter in its corner keeps the whole of it sharp, and
by pixels two apart beside those next to each other, as a part shaded coarsely tells of nothing finer.

A tile is shaded whole where nothing tells of it: after a cut, where the camera newly sees, and where a
live picture changed what a surface shows.
"""

from __future__ import annotations

import struct
from typing import Any

from tatolab.sdk import log

from .scene_render_frame_passes import FramePass
from .scene_render_frame_program import Groups, PerFrame, ProgramTexture
from .scene_render_motion import NOWHERE_IN_THE_FRAME_BEFORE

SHADING_BY_NEED_DESCRIPTION = (
    "Work out the light of surfaces for two or four pixels at once in the parts of the picture too plain "
    "to show it, which is faster; off, for every pixel. Used while the anti-aliasing is on, on a GPU that can."
)

#: The pixels each way one rate is for, which the engine fixes.
TILE = 16
#: The pixels each way of the parts of a tile judged apart.
PART_OF_A_TILE = 4
#: The most the brightness a display shows may be off by on average, of 1, for a part to be plain.
MOST_OFF = 3.0 / 255.0
#: How much less pixels two apart count than those next to each other, as even a smooth shade differs
#: more between them.
TWO_APART = 0.6
#: Plain both ways, a part may be this much further off taking both together.
MOST_OFF_BOTH_WAYS = 1.2

#: A rate as the engine reads it: 1 for blocks two pixels down, 4 for two across, of 255.
TWO_DOWN, TWO_ACROSS = 1, 4

RATES_LIGHT_BINDING = "light_before"
RATES_MOTION_BINDING = "motion"
RATES_SURFACE_MOTION_BINDING = "surface_motion"
RATES_BINDING = "rates"

#: `float exposure; float goes_on;`: what the light is scaled by, and whether there is a frame before.
RATES_PUSH_CONSTANT_FORMAT = "<2f"

RATES_SLANG = f"""
struct Pushed {{
    float exposure;
    float goes_on;
}};
[[vk::push_constant]] ConstantBuffer<Pushed> pushed;
[[vk::binding(0, 0)]] Sampler2D {RATES_LIGHT_BINDING};
[[vk::binding(1, 0)]] Sampler2D {RATES_MOTION_BINDING};
[[vk::binding(2, 0)]] Sampler2D {RATES_SURFACE_MOTION_BINDING};
[[vk::binding(3, 0)]] [format("r8")] RWTexture2D<float> {RATES_BINDING};

static const uint PARTS = {(TILE // PART_OF_A_TILE) ** 2};
// What is summed, in whole numbers, which alone a group adds up.
static const float COUNTED_IN = 65536.0;

groupshared uint across_off[PARTS];
groupshared uint down_off[PARTS];
groupshared uint nothing_tells;

// Light as a display shows its brightness, up to where a picture's tone map begins to roll it off.
float shown(int2 at, int2 size) {{
    float3 light = max({RATES_LIGHT_BINDING}.Load(int3(clamp(at, int2(0, 0), size - 1), 0)).rgb, 0.0);
    return pow(min(dot(light, float3(0.3, 0.6, 0.1)) * pushed.exposure, 1.0), 1.0 / 2.2);
}}

[shader("compute")]
[numthreads({TILE}, {TILE}, 1)]
void main(uint3 id : SV_DispatchThreadID, uint3 tile : SV_GroupID, uint3 within : SV_GroupThreadID, uint index : SV_GroupIndex) {{
    if (index < PARTS) {{
        across_off[index] = 0;
        down_off[index] = 0;
    }}
    if (index == 0) nothing_tells = pushed.goes_on > 0.5 ? 0 : 1;
    GroupMemoryBarrierWithGroupSync();

    uint width, height;
    {RATES_MOTION_BINDING}.GetDimensions(width, height);
    int2 size = int2(int(width), int(height));
    int2 pixel = int2(id.xy);
    if (pushed.goes_on > 0.5 && all(pixel < size)) {{
        float2 moved = {RATES_MOTION_BINDING}.Load(int3(pixel, 0)).xy;
        int2 before = int2(floor(float2(pixel) + 0.5 - moved));
        bool anew = all(moved == {NOWHERE_IN_THE_FRAME_BEFORE}) || any(before < 0) || any(before >= size)
            || {RATES_SURFACE_MOTION_BINDING}.Load(int3(pixel, 0)).z > 0.5;
        if (anew) {{
            InterlockedOr(nothing_tells, 1);
        }} else {{
            float here = shown(before, size);
            float across = max(abs(shown(before + int2(1, 0), size) - here),
                               {TWO_APART} * abs(shown(before + int2(2, 0), size) - here));
            float down = max(abs(shown(before + int2(0, 1), size) - here),
                             {TWO_APART} * abs(shown(before + int2(0, 2), size) - here));
            uint part = within.y / {PART_OF_A_TILE} * {TILE // PART_OF_A_TILE} + within.x / {PART_OF_A_TILE};
            // A pixel shaded with its neighbor is off by half of what they differ.
            InterlockedAdd(across_off[part], uint(0.5 * across * COUNTED_IN));
            InterlockedAdd(down_off[part], uint(0.5 * down * COUNTED_IN));
        }}
    }}
    GroupMemoryBarrierWithGroupSync();

    if (index != 0) return;
    uint most_across = 0, most_down = 0;
    for (uint part = 0; part < PARTS; part++) {{
        most_across = max(most_across, across_off[part]);
        most_down = max(most_down, down_off[part]);
    }}
    float2 off = float2(float(most_across), float(most_down)) / (COUNTED_IN * {float(PART_OF_A_TILE**2)});
    uint rate = 0;
    if (nothing_tells == 0) {{
        bool2 plain = off < {MOST_OFF!r};
        if (plain.x && plain.y && length(off) >= {MOST_OFF * MOST_OFF_BOTH_WAYS!r}) {{
            // Too far off both ways at once: the plainer alone.
            plain.x = off.x <= off.y;
            plain.y = !plain.x;
        }}
        rate = (plain.x ? {TWO_ACROSS} : 0) + (plain.y ? {TWO_DOWN} : 0);
    }}
    {RATES_BINDING}[int2(tile.xy)] = float(rate) / 255.0;
}}
"""


class ShadingRates:
    """The kernel telling each tile's rate, and the texture it leaves them in."""

    #: The part of the frame the rates are, which a refusal of them names.
    PART = "coarser shading where the picture is plain"

    def __init__(self, frame_gpu: Any, traces_rays: bool) -> None:
        #: Whether the GPU shades as it is told: one that traces no rays is taken not to, as Apple's does not.
        self.served = traces_rays
        if traces_rays:
            self._kernel = frame_gpu.create_compute_kernel(
                source=RATES_SLANG, push_constant_size=struct.calcsize(RATES_PUSH_CONSTANT_FORMAT)
            )
        # Halved three times, not four, which would leave out the tiles cut off by the picture's edge.
        self.rates = ProgramTexture("shading rates", "r8_unorm", ("storage_binding", "shading_rate"), 3)
        self._refused_at: "tuple[int, int] | None" = None

    def pass_telling_them(
        self, light_before: Any, motion: Any, surface_motion: Any, extent: "tuple[int, int]", exposure: float, goes_on: bool
    ) -> FramePass:
        """The pass telling the rate of each tile of a picture `extent` pixels from `light_before`, the
        finished light of the frame before, found by `motion`, how each pixel moved since, and
        `surface_motion`, which says where a live picture changed: every pixel's where this frame does not
        go on from that one, as `goes_on` says. The light is scaled by `exposure` when it is seen."""
        across, down = extent
        return FramePass(
            "shading rates",
            self._kernel,
            {
                "bindings": {
                    RATES_LIGHT_BINDING: light_before,
                    RATES_MOTION_BINDING: motion,
                    RATES_SURFACE_MOTION_BINDING: surface_motion,
                    RATES_BINDING: self.rates,
                },
                "group_count": Groups((-(-across // TILE), -(-down // TILE), 1)),
                "push_constants": PerFrame(struct.pack(RATES_PUSH_CONSTANT_FORMAT, exposure, float(goes_on))),
            },
        )

    def refused(self, extent: "tuple[int, int]", reason: str) -> None:
        """The engine could not hold the rates at `extent`, for `reason`: warned about once for the
        size, and every pixel is shaded."""
        if self._refused_at != extent:
            self._refused_at = extent
            log.warning(f"Scene Render shades every pixel at {extent[0]}x{extent[1]}: {reason}")
