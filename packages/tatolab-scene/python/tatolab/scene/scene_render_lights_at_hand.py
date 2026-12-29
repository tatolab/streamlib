# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The records of the scene's lights where a surface's shader reads them fastest. Each pixel of a lit
surface goes through every light several times over, and a read of the records texture costs more than
the light's arithmetic, so the first `MOST_LIGHTS_AT_HAND` lights' records are also handed to it in a
constant buffer."""

from __future__ import annotations

from typing import Any

from . import _native
from .scene_render_color_pass_bindings import BOUNCED_LIGHT_BINDING_NUMBER

#: How many lights' records a surface's shader has at hand: 7 KiB of the 16 KiB every GPU gives a
#: constant buffer. It reads those of a light past them from the records texture.
MOST_LIGHTS_AT_HAND = 64
LIGHTS_AT_HAND_BINDING = "lights_at_hand"

_TEXELS_PER_LIGHT = _native.DrawingTextures.TEXELS_PER_LIGHT
_TEXEL_BYTES = 16
_BYTES_AT_HAND = MOST_LIGHTS_AT_HAND * _TEXELS_PER_LIGHT * _TEXEL_BYTES

#: Declares `light_texel(light, texel)`, texel `texel` of light `light`'s record, for a stage that
#: declares the records texture and the view.
LIGHT_TEXEL_SLANG = f"""
[[vk::binding({BOUNCED_LIGHT_BINDING_NUMBER + 4}, 0)]] cbuffer {LIGHTS_AT_HAND_BINDING} {{
    float4 texels_at_hand[{MOST_LIGHTS_AT_HAND * _TEXELS_PER_LIGHT}];
}}
float4 light_texel(uint light, uint texel) {{
    if (light < {MOST_LIGHTS_AT_HAND}u) return texels_at_hand[light * TEXELS_PER_LIGHT + texel];
    return texel_of(records, view.first_light_texel + light * TEXELS_PER_LIGHT + texel);
}}
"""


def lights_at_hand(textures: Any) -> "dict[str, bytes]":
    """What a surface's shader binds to have the first of the lights of `textures` at hand."""
    starts = textures.first_light_texel * _TEXEL_BYTES
    held = min(len(textures.lights) * _TEXELS_PER_LIGHT * _TEXEL_BYTES, _BYTES_AT_HAND)
    return {LIGHTS_AT_HAND_BINDING: textures.records[starts : starts + held].ljust(_BYTES_AT_HAND, b"\0")}
