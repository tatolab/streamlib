# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A surface's shader has the first of a scene's lights' records at hand, each where the records
texture has it past the other records, in as many bytes as the shader's constant buffer holds."""

from __future__ import annotations

import re
import struct
from types import SimpleNamespace

import numpy
import pytest

from tatolab.scene import _native
from tatolab.scene.scene_render_frame_program import PerFrame
from tatolab.scene.scene_render_lights_at_hand import (
    LIGHT_RECORDS_SLANG,
    LIGHTS_AT_HAND_BINDING,
    MOST_LIGHTS_AT_HAND,
    LightsAtHand,
)
from tatolab.scene.scene_render_shadows import FIRST_TILE_AFTER_THE_LIGHTS, TEXELS_PER_SHADOW_TILE

TEXELS_PER_LIGHT = _native.DrawingTextures.TEXELS_PER_LIGHT
RECORDS_BEFORE = 5


NO_SHADOW_VIEWS = numpy.zeros((0, 4), numpy.float32)


def bytes_at_hand(textures: SimpleNamespace, shadow_views: numpy.ndarray = NO_SHADOW_VIEWS) -> bytes:
    held = LightsAtHand().binding(textures, shadow_views)[LIGHTS_AT_HAND_BINDING]
    assert isinstance(held, bytes)
    return held


@pytest.mark.parametrize("lights", [0, 3, MOST_LIGHTS_AT_HAND, MOST_LIGHTS_AT_HAND + 2])
def test_each_light_and_the_shadow_views_are_at_hand_and_no_more_than_the_shader_takes(lights: int) -> None:
    before = [-1.0] * 4 * RECORDS_BEFORE
    of_the_lights = [float(number) for number in range(lights * TEXELS_PER_LIGHT * 4)]
    records = struct.pack(f"<{len(before) + len(of_the_lights) + 4}f", *before, *of_the_lights, *[-2.0] * 4)
    textures = SimpleNamespace(records=records, lights=[None] * lights, first_light_texel=RECORDS_BEFORE)

    after_the_lights = FIRST_TILE_AFTER_THE_LIGHTS + 2 * TEXELS_PER_SHADOW_TILE
    shadow_views = numpy.arange((lights + after_the_lights) * 4, dtype=numpy.float32).reshape(-1, 4) + 1.0

    held = bytes_at_hand(textures, shadow_views)

    declared = dict(re.findall(r"float4 (\w+)\[(\d+)\]", LIGHT_RECORDS_SLANG))
    records_declared, entries_declared, views_declared = (
        int(declared[name]) for name in ("texels_at_hand", "shadow_entries_at_hand", "shadow_views_at_hand")
    )
    assert len(held) == 16 * (2 + records_declared + entries_declared + views_declared)
    kept = min(lights, MOST_LIGHTS_AT_HAND) * TEXELS_PER_LIGHT * 4
    numbers = struct.unpack(f"<{len(held) // 4}f", held)[8:]
    assert list(numbers[:kept]) == of_the_lights[:kept] and not any(numbers[kept : records_declared * 4])
    texels = numpy.array(numbers, numpy.float32).reshape(-1, 4)
    entries, views = texels[records_declared:][:entries_declared], texels[records_declared + entries_declared :]
    with_an_entry = min(lights, MOST_LIGHTS_AT_HAND)
    assert (entries[:with_an_entry] == shadow_views[:with_an_entry]).all() and not entries[with_an_entry:].any()
    assert (views[:after_the_lights] == shadow_views[lights:]).all() and not views[after_the_lights:].any()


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

    held = struct.unpack("<8f", bytes_at_hand(textures)[:32])

    assert held == pytest.approx((*from_the_domes_images, 0.0, *from_every_way, 0.0))


def test_lights_that_change_are_a_value_of_each_frame_from_the_first_change_on() -> None:
    def lit(intensity: float) -> SimpleNamespace:
        numbers = of_a_kind(1.0, intensity, (1.0, 1.0, 1.0), False)
        return SimpleNamespace(records=struct.pack(f"<{len(numbers)}f", *numbers), lights=[None], first_light_texel=0)

    at_hand = LightsAtHand()
    first, again, changed, back = (at_hand.binding(lit(intensity), NO_SHADOW_VIEWS)[LIGHTS_AT_HAND_BINDING] for intensity in (1.0, 1.0, 2.0, 1.0))

    assert isinstance(first, bytes) and first == again, "declared once while they stay"
    assert isinstance(changed, PerFrame) and back is changed, "the same value, so the program stays declared"
    assert changed.data == first
