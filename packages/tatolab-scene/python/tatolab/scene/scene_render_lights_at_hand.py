# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The records of the scene's lights where a surface's shader reads them fastest. Each pixel of a lit
surface goes through every light several times over, and a read of the records texture costs more than
the light's arithmetic, so the first `MOST_LIGHTS_AT_HAND` lights' records are also handed to it in a
constant buffer, with what its dome lights add up to and the views its shadows are read through."""

from __future__ import annotations

from typing import Any

import numpy

from . import _native
from .scene_render_color_pass_bindings import BOUNCED_LIGHT_BINDING_NUMBER
from .scene_render_frame_program import PerFrame
from .scene_render_shadows import (
    FIRST_TILE_AFTER_THE_LIGHTS,
    MOST_SHADOW_TILES,
    SHADOW_VIEWS_BINDING,
    TEXELS_PER_SHADOW_TILE,
)

#: How many lights' records a surface's shader has at hand: 10 KiB, with the shadows' views, of the 16 KiB every GPU gives a
#: constant buffer. It reads those of a light past them from the records texture.
MOST_LIGHTS_AT_HAND = 64
LIGHTS_AT_HAND_BINDING = "lights_at_hand"

_TEXELS_PER_LIGHT = _native.DrawingTextures.TEXELS_PER_LIGHT
_TEXEL_BYTES = 16
#: The texels the shadow views hold after the lights' entries, at most.
_SHADOW_TEXELS_AFTER_THE_LIGHTS = FIRST_TILE_AFTER_THE_LIGHTS + MOST_SHADOW_TILES * TEXELS_PER_SHADOW_TILE
_BYTES_AT_HAND = MOST_LIGHTS_AT_HAND * _TEXELS_PER_LIGHT * _TEXEL_BYTES

#: What a surface is lit by from every way alike in a scene without lights.
_LIGHT_WITHOUT_LIGHTS = 0.6
_DOME = 4

#: What reads the lights' records, `texel(light, texel)` being texel `texel` of light `light`'s:
#: `LightsAtHand` for the first `MOST_LIGHTS_AT_HAND` and `LightsInTheTexture` for any. One loop that
#: may read either costs what one reading the texture does, so each takes a loop of its own. Beside
#: them, what the domes lit from an image multiply its light by, and the light that arrives alike
#: from every way, and the shadow views: `shadow_entry(light)` is a light's
#: entry, and the texels after the lights' are all at hand. For a stage that declares the records texture, the
#: shadow views and the view.
LIGHT_RECORDS_SLANG = f"""
static const uint MOST_LIGHTS_AT_HAND = {MOST_LIGHTS_AT_HAND}u;
[[vk::binding({BOUNCED_LIGHT_BINDING_NUMBER + 4}, 0)]] cbuffer {LIGHTS_AT_HAND_BINDING} {{
    float4 from_the_domes_images;
    float4 from_every_way;
    float4 texels_at_hand[{MOST_LIGHTS_AT_HAND * _TEXELS_PER_LIGHT}];
    float4 shadow_entries_at_hand[{MOST_LIGHTS_AT_HAND}];
    float4 shadow_views_at_hand[{_SHADOW_TEXELS_AFTER_THE_LIGHTS}];
}}
interface LightRecords {{
    static float4 texel(uint light, uint texel);
    static float4 shadow_entry(uint light);
}}
struct LightsAtHand : LightRecords {{
    static float4 texel(uint light, uint texel) {{ return texels_at_hand[light * TEXELS_PER_LIGHT + texel]; }}
    static float4 shadow_entry(uint light) {{ return shadow_entries_at_hand[light]; }}
}}
struct LightsInTheTexture : LightRecords {{
    static float4 texel(uint light, uint texel) {{
        return texel_of(records, view.first_light_texel + light * TEXELS_PER_LIGHT + texel);
    }}
    static float4 shadow_entry(uint light) {{ return texel_of({SHADOW_VIEWS_BINDING}, light); }}
}}
"""


class LightsAtHand:
    """What a Scene Render's surfaces bind to have the lights of its drawing at hand: bytes its frame
    program declares once while they stay as they are, and, from the first that changes, a value each
    frame may change, as a light that moves would have the program declared again every frame."""

    def __init__(self) -> None:
        self._held: "bytes | None" = None
        self._changing: "PerFrame | None" = None

    def binding(self, textures: Any, shadow_views: "numpy.ndarray") -> "dict[str, bytes | PerFrame]":
        """The binding of the lights of `textures`, which are drawn from now on in the shadows
        whose views' texels are `shadow_views`."""
        laid_out = _laid_out(textures, shadow_views)
        if self._changing is None and self._held not in (None, laid_out):
            self._changing = PerFrame(laid_out)
        self._held = laid_out
        if self._changing is None:
            return {LIGHTS_AT_HAND_BINDING: laid_out}
        self._changing.data = laid_out
        return {LIGHTS_AT_HAND_BINDING: self._changing}


def _laid_out(textures: Any, shadow_views: "numpy.ndarray") -> bytes:
    """The lights of `textures`, in the shadows of `shadow_views`, as `LIGHT_RECORDS_SLANG` declares them."""
    starts = textures.first_light_texel * _TEXEL_BYTES
    records = textures.records[starts : starts + len(textures.lights) * _TEXELS_PER_LIGHT * _TEXEL_BYTES]
    lights = numpy.frombuffer(records, dtype="<f4").reshape(-1, _TEXELS_PER_LIGHT, 4)
    domes = lights[numpy.rint(lights[:, 0, 0]) == _DOME]
    radiance = domes[:, 1, :3] * domes[:, 0, 1:2]
    from_an_image = domes[:, 1, 3] > 0.5
    around = numpy.zeros((2, 4), dtype="<f4")
    around[0, :3] = radiance[from_an_image].sum(axis=0)
    around[1, :3] = radiance[~from_an_image].sum(axis=0) if len(lights) else _LIGHT_WITHOUT_LIGHTS
    shadows = numpy.zeros((MOST_LIGHTS_AT_HAND + _SHADOW_TEXELS_AFTER_THE_LIGHTS, 4), dtype="<f4")
    entries = shadow_views[: min(len(lights), MOST_LIGHTS_AT_HAND)]
    after = shadow_views[len(lights) :][:_SHADOW_TEXELS_AFTER_THE_LIGHTS]
    shadows[: len(entries)] = entries
    shadows[MOST_LIGHTS_AT_HAND : MOST_LIGHTS_AT_HAND + len(after)] = after
    return around.tobytes() + records[:_BYTES_AT_HAND].ljust(_BYTES_AT_HAND, b"\0") + shadows.tobytes()
