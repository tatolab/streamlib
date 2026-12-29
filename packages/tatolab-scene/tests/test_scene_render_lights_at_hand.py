# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A surface's shader has the first of a scene's lights' records at hand, each where the records
texture has it past the other records, in as many bytes as the shader's constant buffer holds."""

from __future__ import annotations

import re
import struct
from types import SimpleNamespace

import pytest

from tatolab.scene import _native
from tatolab.scene.scene_render_lights_at_hand import (
    LIGHT_TEXEL_SLANG,
    LIGHTS_AT_HAND_BINDING,
    MOST_LIGHTS_AT_HAND,
    lights_at_hand,
)

TEXELS_PER_LIGHT = _native.DrawingTextures.TEXELS_PER_LIGHT
RECORDS_BEFORE = 5


@pytest.mark.parametrize("lights", [0, 3, MOST_LIGHTS_AT_HAND, MOST_LIGHTS_AT_HAND + 2])
def test_each_light_is_at_hand_as_the_records_hold_it_and_no_more_than_the_shader_takes(lights: int) -> None:
    before = [-1.0] * 4 * RECORDS_BEFORE
    of_the_lights = [float(number) for number in range(lights * TEXELS_PER_LIGHT * 4)]
    records = struct.pack(f"<{len(before) + len(of_the_lights) + 4}f", *before, *of_the_lights, *[-2.0] * 4)
    textures = SimpleNamespace(records=records, lights=[None] * lights, first_light_texel=RECORDS_BEFORE)

    held = lights_at_hand(textures)[LIGHTS_AT_HAND_BINDING]

    declared = re.search(r"float4 texels_at_hand\[(\d+)\]", LIGHT_TEXEL_SLANG)
    assert declared is not None and len(held) == 16 * int(declared[1])
    kept = min(lights, MOST_LIGHTS_AT_HAND) * TEXELS_PER_LIGHT * 4
    numbers = struct.unpack(f"<{len(held) // 4}f", held)
    assert list(numbers[:kept]) == of_the_lights[:kept] and not any(numbers[kept:])
