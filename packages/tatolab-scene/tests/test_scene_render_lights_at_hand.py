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
    LIGHT_RECORDS_SLANG,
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

    declared = re.search(r"float4 texels_at_hand\[(\d+)\]", LIGHT_RECORDS_SLANG)
    assert declared is not None and len(held) == 16 * (2 + int(declared[1]))
    kept = min(lights, MOST_LIGHTS_AT_HAND) * TEXELS_PER_LIGHT * 4
    numbers = struct.unpack(f"<{len(held) // 4}f", held)[8:]
    assert list(numbers[:kept]) == of_the_lights[:kept] and not any(numbers[kept:])


def of_a_kind(kind: float, intensity: float, color: "tuple[float, float, float]", from_the_image: bool) -> "list[float]":
    return [kind, intensity, -2.0, 0.0, *color, float(from_the_image), *[0.0] * 4 * (TEXELS_PER_LIGHT - 2)]


@pytest.mark.parametrize(
    ("lights", "from_the_domes_images", "from_every_way"),
    [
        ([], (0.0, 0.0, 0.0), (0.6, 0.6, 0.6)),
        ([(1.0, 5.0, (1.0, 1.0, 1.0), False)], (0.0, 0.0, 0.0), (0.0, 0.0, 0.0)),
        (
            [
                *[(2.0, 5.0, (1.0, 1.0, 1.0), False)] * MOST_LIGHTS_AT_HAND,
                (4.0, 2.0, (1.0, 0.5, 0.25), True),
                (4.0, 3.0, (0.5, 1.0, 0.0), False),
                (4.0, 1.0, (0.0, 0.0, 1.0), False),
            ],
            (2.0, 1.0, 0.5),
            (1.5, 3.0, 1.0),
        ),
    ],
    ids=["no lights", "no dome", "domes past those at hand"],
)
def test_the_domes_are_added_up_once_for_every_pixel(
    lights: "list[tuple[float, float, tuple[float, float, float], bool]]",
    from_the_domes_images: "tuple[float, ...]",
    from_every_way: "tuple[float, ...]",
) -> None:
    numbers = [number for light in lights for number in of_a_kind(*light)]
    textures = SimpleNamespace(records=struct.pack(f"<{len(numbers)}f", *numbers), lights=lights, first_light_texel=0)

    held = struct.unpack("<8f", lights_at_hand(textures)[LIGHTS_AT_HAND_BINDING][:32])

    assert held == pytest.approx((*from_the_domes_images, 0.0, *from_every_way, 0.0))
