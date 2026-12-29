# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The records of the scene's lights where a surface's shader reads them fastest. Each pixel of a lit
surface goes through every light several times over, and a read of the records texture costs more than
the light's arithmetic, so the first `MOST_LIGHTS_AT_HAND` lights' records are also handed to it in a
constant buffer, and what its dome lights add up to with them."""

from __future__ import annotations

from typing import Any

import numpy

from . import _native
from .scene_render_color_pass_bindings import BOUNCED_LIGHT_BINDING_NUMBER

#: How many lights' records a surface's shader has at hand: 7 KiB of the 16 KiB every GPU gives a
#: constant buffer. It reads those of a light past them from the records texture.
MOST_LIGHTS_AT_HAND = 64
LIGHTS_AT_HAND_BINDING = "lights_at_hand"

_TEXELS_PER_LIGHT = _native.DrawingTextures.TEXELS_PER_LIGHT
_TEXEL_BYTES = 16
_BYTES_AT_HAND = MOST_LIGHTS_AT_HAND * _TEXELS_PER_LIGHT * _TEXEL_BYTES

#: What a surface is lit by from every way alike in a scene without lights.
_LIGHT_WITHOUT_LIGHTS = 0.6
_DOME = 4

#: What reads the lights' records, `texel(light, texel)` being texel `texel` of light `light`'s:
#: `LightsAtHand` for the first `MOST_LIGHTS_AT_HAND` and `LightsInTheTexture` for any. One loop that
#: may read either costs what one reading the texture does, so each takes a loop of its own. Beside
#: them, what the domes lit from an image multiply its light by, and the light that arrives alike
#: from every way. For a stage that declares the records texture and the view.
LIGHT_RECORDS_SLANG = f"""
static const uint MOST_LIGHTS_AT_HAND = {MOST_LIGHTS_AT_HAND}u;
[[vk::binding({BOUNCED_LIGHT_BINDING_NUMBER + 4}, 0)]] cbuffer {LIGHTS_AT_HAND_BINDING} {{
    float4 from_the_domes_images;
    float4 from_every_way;
    float4 texels_at_hand[{MOST_LIGHTS_AT_HAND * _TEXELS_PER_LIGHT}];
}}
interface LightRecords {{
    static float4 texel(uint light, uint texel);
}}
struct LightsAtHand : LightRecords {{
    static float4 texel(uint light, uint texel) {{ return texels_at_hand[light * TEXELS_PER_LIGHT + texel]; }}
}}
struct LightsInTheTexture : LightRecords {{
    static float4 texel(uint light, uint texel) {{
        return texel_of(records, view.first_light_texel + light * TEXELS_PER_LIGHT + texel);
    }}
}}
"""


def lights_at_hand(textures: Any) -> "dict[str, bytes]":
    """What a surface's shader binds to have the lights of `textures` at hand."""
    starts = textures.first_light_texel * _TEXEL_BYTES
    records = textures.records[starts : starts + len(textures.lights) * _TEXELS_PER_LIGHT * _TEXEL_BYTES]
    lights = numpy.frombuffer(records, dtype="<f4").reshape(-1, _TEXELS_PER_LIGHT, 4)
    domes = lights[numpy.rint(lights[:, 0, 0]) == _DOME]
    radiance = domes[:, 1, :3] * domes[:, 0, 1:2]
    from_an_image = domes[:, 1, 3] > 0.5
    around = numpy.zeros((2, 4), dtype="<f4")
    around[0, :3] = radiance[from_an_image].sum(axis=0)
    around[1, :3] = radiance[~from_an_image].sum(axis=0) if len(lights) else _LIGHT_WITHOUT_LIGHTS
    return {LIGHTS_AT_HAND_BINDING: around.tobytes() + records[:_BYTES_AT_HAND].ljust(_BYTES_AT_HAND, b"\0")}
