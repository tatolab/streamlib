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
from .scene_render_frame_program import PerFrame, PerFrameAt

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
#: The kinds below this are the distant and the sphere lights.
_SHINING_FROM_A_FACE = 1.5

#: What reads the lights' records, `texel(light, texel)` being texel `texel` of light `light`'s:
#: `LightsAtHand` for the first `MOST_LIGHTS_AT_HAND` and `LightsInTheTexture` for any. One loop that
#: may read either costs what one reading the texture does, so each takes a loop of its own. Beside
#: them, what the domes lit from an image multiply its light by, the light that arrives alike
#: from every way, and which of those at hand shine from a point or from far off, a bit for each, so
#: a loop over those need not read every rect and disk light's record to pass it by. For a stage that declares the records texture and the view.
LIGHT_RECORDS_SLANG = f"""
static const uint MOST_LIGHTS_AT_HAND = {MOST_LIGHTS_AT_HAND}u;
// Whether the scene may hold lights past those, and disk lights.
static const bool LIGHTS_PAST_THOSE_AT_HAND = true;
static const bool DISK_LIGHTS = true;
// Whether the scene's lights light its surfaces at all: `scene_render_left_out`.
static const bool THE_LIGHTS_LIGHT = true;
[[vk::binding({BOUNCED_LIGHT_BINDING_NUMBER + 4}, 0)]] cbuffer {LIGHTS_AT_HAND_BINDING} {{
    float3 from_the_domes_images;
    uint shining_from_a_point_0;
    float3 from_every_way;
    uint shining_from_a_point_1;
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


class LightsAtHand:
    """What a Scene Render's surfaces bind to have the lights of its drawing at hand: bytes its frame
    program declares once while they stay as they are, and, from the first that changes, with a value
    each frame may change written into them, as a light that moves would have the program declared
    again every frame. That value holds the texels from the first to the last that ever changed and
    no more, since the values of a frame share 16 KiB."""

    def __init__(self) -> None:
        self._held: "bytes | None" = None
        self._changing: "PerFrameAt | None" = None

    def binding(self, textures: Any) -> "dict[str, bytes | PerFrameAt]":
        """The binding of the lights of `textures`, which are drawn from now on."""
        laid_out = _laid_out(textures)
        changed = None if self._held is None else _texels_that_differ(self._held, laid_out)
        self._held = laid_out
        if changed is not None:
            starts, ends = changed
            if self._changing is not None:
                (earlier,) = self._changing.at
                starts, ends = min(starts, earlier), max(ends, earlier + len(self._changing.value.data))
            if self._changing is None or (starts, ends - starts) != (self._changing.at[0], len(self._changing.value.data)):
                self._changing = PerFrameAt(laid_out, PerFrame(laid_out[starts:ends]), (starts,))
            self._changing.value.data = laid_out[starts:ends]
        return {LIGHTS_AT_HAND_BINDING: laid_out if self._changing is None else self._changing}


def _texels_that_differ(before: bytes, after: bytes) -> "tuple[int, int] | None":
    """The bytes from the first texel to the last that `before` and `after`, as long as each other,
    hold differently; `None` where they hold the same."""
    if before == after:
        return None
    held, holds = (numpy.frombuffer(each, dtype="<u4").reshape(-1, 4) for each in (before, after))
    (differ,) = numpy.nonzero((held != holds).any(axis=1))
    return int(differ[0]) * _TEXEL_BYTES, (int(differ[-1]) + 1) * _TEXEL_BYTES


def _laid_out(textures: Any) -> bytes:
    """The lights of `textures` as `LIGHT_RECORDS_SLANG` declares them."""
    starts = textures.first_light_texel * _TEXEL_BYTES
    records = textures.records[starts : starts + len(textures.lights) * _TEXELS_PER_LIGHT * _TEXEL_BYTES]
    lights = numpy.frombuffer(records, dtype="<f4").reshape(-1, _TEXELS_PER_LIGHT, 4)
    domes = lights[numpy.rint(lights[:, 0, 0]) == _DOME]
    radiance = domes[:, 1, :3] * domes[:, 0, 1:2]
    from_an_image = domes[:, 1, 3] > 0.5
    around = numpy.zeros((2, 4), dtype="<f4")
    around[0, :3] = radiance[from_an_image].sum(axis=0)
    around[1, :3] = radiance[~from_an_image].sum(axis=0) if len(lights) else _LIGHT_WITHOUT_LIGHTS
    shining = numpy.flatnonzero(lights[:MOST_LIGHTS_AT_HAND, 0, 0] < _SHINING_FROM_A_FACE)
    around.view("<u4")[:, 3] = [sum(1 << int(at - first) for at in shining if first <= at < first + 32) for first in (0, 32)]
    return around.tobytes() + records[:_BYTES_AT_HAND].ljust(_BYTES_AT_HAND, b"\0")
