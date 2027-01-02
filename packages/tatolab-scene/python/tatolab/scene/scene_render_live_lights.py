# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The live pictures that shine from a Scene Render's rect lights: a light standing on a surface
whose glow is a live picture, as the light of a set's screen does, sends that picture's colors into
the scene in place of its own fixed one.

Each such picture is drawn every frame, linear and blurred down level by level, into a slot of the
texture that holds the area lights' table, beside the table, so a surface reads the picture as
blurred as its distance from the light asks for and binds nothing more. A slot's mark, a texel of
the texture's first row, names the material whose glow the picture is; a light's record names the
material of the surface it stands on.
"""

from __future__ import annotations

import struct
from typing import Any

from .scene_render_frame_passes import FramePass
from .scene_render_frame_program import PerFrame
from .scene_render_images import FULL_SCREEN_TRIANGLE_SLANG

#: How many live pictures shine from lights at once.
MOST_LIVE_LIGHTS = 8
#: The material input whose live picture is a surface's glow.
GLOW_INPUT = "emissiveColor"
#: The side of a slot's sharpest level, each level after it half as wide and laid beside it.
_LIVE_LIGHT_SIDE = 128
#: Where the slots start below the table, and the texel of the first row the marks start at.
_FIRST_SLOT_ROW = 64
_FIRST_MARK = 64
#: How large the texture holding the table and the slots is.
AREA_LIGHT_TEXTURE_EXTENT = (_LIVE_LIGHT_SIDE * 3 // 2, _FIRST_SLOT_ROW + _LIVE_LIGHT_SIDE * MOST_LIVE_LIGHTS)
#: A mark holds its number in two parts, each exact in a 16-bit float.
_MARK_SPLIT = 1024
#: The binding the pictures are read through while they are blurred down, an array of them by slot.
LIVE_LIGHT_BINDING = "live_light_pictures"

_LAYOUT_SLANG = f"""
static const uint MOST_LIVE_LIGHTS = {MOST_LIVE_LIGHTS}u;
static const float LIVE_LIGHT_SIDE = {_LIVE_LIGHT_SIDE}.0;
static const uint LIVE_LIGHT_LEVELS = {_LIVE_LIGHT_SIDE.bit_length()}u;
static const uint FIRST_LIVE_LIGHT_MARK = {_FIRST_MARK}u;

// Where level `level` of slot `slot` starts in the texture.
float2 live_light_level_at(uint slot, uint level) {{
    float2 beside = level == 0u ? float2(0.0, 0.0)
                                : float2(LIVE_LIGHT_SIDE, LIVE_LIGHT_SIDE - 2.0 * LIVE_LIGHT_SIDE / float(1u << level));
    return beside + float2(0.0, {_FIRST_SLOT_ROW}.0 + LIVE_LIGHT_SIDE * float(slot));
}}
"""

#: `find_the_live_lights()`, which a stage calls before the rest, `live_light_of(material)`, the slot
#: of the live picture that is the glow of material number `material - 1`, or -1 for none,
#: `live_light_texel(slot, within, level)`, that picture at `within`, blurred to `level`, and
#: `live_light_mean(slot)`, the mean of it. It reads the texture `THE_AREA_LIGHT_TABLE_BINDING`.
LIVE_LIGHTS_READ_SLANG = _LAYOUT_SLANG + f"""
// The slots' marks, read once for all of a pixel's lights: the slots are filled from the first.
static float live_light_marks[MOST_LIVE_LIGHTS];

void find_the_live_lights() {{
    // Unrolled, here and where they are looked through, so each mark is a register of its own.
    [ForceUnroll]
    for (uint slot = 0u; slot < MOST_LIVE_LIGHTS; slot++) {{
        float2 mark = THE_AREA_LIGHT_TABLE_BINDING.Load(int3(int(FIRST_LIVE_LIGHT_MARK + slot), 0, 0)).xy;
        live_light_marks[slot] = mark.x + mark.y * {_MARK_SPLIT}.0;
    }}
}}

int live_light_of(float material) {{
    int found = -1;
    [ForceUnroll]
    for (uint slot = 0u; slot < MOST_LIVE_LIGHTS; slot++) {{
        if (live_light_marks[slot] == material) found = int(slot);
    }}
    return material < 0.5 ? -1 : found;
}}

float3 live_light_level(uint slot, float2 within, uint level) {{
    float side = LIVE_LIGHT_SIDE / float(1u << level);
    float2 texel = live_light_level_at(slot, level) + clamp(within * side, 0.5, side - 0.5);
    return THE_AREA_LIGHT_TABLE_BINDING.SampleLevel(texel / float2({AREA_LIGHT_TEXTURE_EXTENT[0]}.0, {AREA_LIGHT_TEXTURE_EXTENT[1]}.0), 0.0).rgb;
}}

float3 live_light_texel(int slot, float2 within, float level) {{
    float most = float(LIVE_LIGHT_LEVELS - 1u);
    float held = clamp(level, 0.0, most);
    uint sharper = uint(held);
    return lerp(live_light_level(uint(slot), within, sharper),
                live_light_level(uint(slot), within, min(sharper + 1u, LIVE_LIGHT_LEVELS - 1u)), held - float(sharper));
}}

float3 live_light_mean(int slot) {{
    return THE_AREA_LIGHT_TABLE_BINDING.Load(int3(int2(live_light_level_at(uint(slot), LIVE_LIGHT_LEVELS - 1u)), 0)).rgb;
}}
"""

#: `uint count;`, how many slots are drawn. One draw fills them all: each texel's many reads, one
#: after another, take the GPU about as long for one picture as for eight side by side.
_PICTURE_PUSH_CONSTANT_FORMAT = "<I"
_PICTURE_SLANG = _LAYOUT_SLANG + f"""
struct Settings {{ uint count; }};
[[vk::push_constant]] ConstantBuffer<Settings> settings;
[[vk::binding(0, 0)]] Sampler2D {LIVE_LIGHT_BINDING}[MOST_LIVE_LIGHTS];

float to_linear(float value) {{
    return value <= 0.04045 ? value / 12.92 : pow((value + 0.055) / 1.055, 2.4);
}}

// The mean of its slot's picture over the part of it the texel at `position` stands for.
float4 main(float4 position : SV_Position) : SV_Target0 {{
    uint slot = uint(max(position.y - {_FIRST_SLOT_ROW}.0, 0.0) / LIVE_LIGHT_SIDE);
    if (slot >= settings.count) discard;
    for (uint level = 0u; level < LIVE_LIGHT_LEVELS; level++) {{
        float side = LIVE_LIGHT_SIDE / float(1u << level);
        float2 at = position.xy - live_light_level_at(slot, level);
        if (any(at < 0.0) || any(at >= side)) continue;
        uint reads = level == 0u ? 8u : 16u;
        float3 sum = float3(0.0, 0.0, 0.0);
        for (uint read = 0u; read < reads * reads; read++) {{
            float2 off = (float2(float(read % reads), float(read / reads)) + 0.5) / float(reads);
            float3 texel = {LIVE_LIGHT_BINDING}[NonUniformResourceIndex(slot)].SampleLevel((floor(at) + off) / side, 0.0).rgb;
            sum += float3(to_linear(texel.r), to_linear(texel.g), to_linear(texel.b));
        }}
        return float4(sum / float(reads * reads), 1.0);
    }}
    discard;
    return float4(0.0, 0.0, 0.0, 0.0);
}}
"""

#: `uint materials[MOST_LIVE_LIGHTS];`, each slot's mark: its material's number and 1, or 0 for none.
_MARKS_PUSH_CONSTANT_FORMAT = f"<{MOST_LIVE_LIGHTS}I"
_MARKS_SLANG = f"""
struct Marks {{ uint4 first; uint4 second; }};
[[vk::push_constant]] ConstantBuffer<Marks> marks;

float4 main(float4 position : SV_Position) : SV_Target0 {{
    int slot = int(position.x) - {_FIRST_MARK};
    if (int(position.y) != 0 || slot < 0 || slot >= {MOST_LIVE_LIGHTS}) discard;
    uint material = slot < 4 ? marks.first[max(slot, 0)] : marks.second[clamp(slot - 4, 0, 3)];
    return float4(float(material % {_MARK_SPLIT}u), float(material / {_MARK_SPLIT}u), 0.0, 0.0);
}}
"""


class LiveLights:
    """What draws the live pictures lights send into the texture the surfaces read them from."""

    def __init__(self, gpu: Any, texture_format: str) -> None:
        def kernel(source: str, constants: str, label: str) -> Any:
            return gpu.create_graphics_kernel(
                color_attachment_formats=[texture_format],
                vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
                fragment_source=source,
                push_constant_size=struct.calcsize(constants),
                label=label,
            )

        self._picture = kernel(_PICTURE_SLANG, _PICTURE_PUSH_CONSTANT_FORMAT, "scene-render-live-light-picture")
        self._marks = kernel(_MARKS_SLANG, _MARKS_PUSH_CONSTANT_FORMAT, "scene-render-live-light-marks")
        # One value for every frame, so the pass taking it holds from frame to frame.
        self._marked = PerFrame(bytes(struct.calcsize(_MARKS_PUSH_CONSTANT_FORMAT)))
        # Whether a picture was ever drawn, so its mark is cleared once it is gone.
        self._some_were_drawn = False

    def passes(self, held: Any, shining: "list[tuple[Any, int]]") -> "list[FramePass]":
        """The passes drawing into the texture `held` each of `shining`: a live picture and the
        number of the material whose glow it is."""
        shining = shining[:MOST_LIVE_LIGHTS]
        if held is None or not (shining or self._some_were_drawn):
            return []
        self._some_were_drawn = True
        numbers = [number + 1 for _, number in shining]
        self._marked.data = struct.pack(_MARKS_PUSH_CONSTANT_FORMAT, *numbers, *[0] * (MOST_LIVE_LIGHTS - len(numbers)))
        into = {"color_targets": [held], "extent": AREA_LIGHT_TEXTURE_EXTENT, "vertex_count": 3, "keep": [held]}
        marked = FramePass("live lights", self._marks, {"bindings": {}, "push_constants": self._marked, **into})
        if not shining:
            return [marked]
        pictures = {
            "bindings": {LIVE_LIGHT_BINDING: [picture for picture, _ in shining]},
            "push_constants": struct.pack(_PICTURE_PUSH_CONSTANT_FORMAT, len(shining)),
            **into,
        }
        return [marked, FramePass("live lights", self._picture, pictures)]
