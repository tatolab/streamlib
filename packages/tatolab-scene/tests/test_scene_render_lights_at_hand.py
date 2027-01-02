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
from tatolab.scene.scene_render_frame_program import PerFrameAt
from tatolab.scene.scene_render_lights_at_hand import (
    LIGHT_RECORDS_SLANG,
    LIGHTS_AT_HAND_BINDING,
    MOST_LIGHTS_AT_HAND,
    _TEXELS_AT_HAND as TEXELS_AT_HAND,
    LightsAtHand,
)

TEXELS_PER_LIGHT = _native.DrawingTextures.TEXELS_PER_LIGHT
RECORDS_BEFORE = 5


def bytes_at_hand(textures: SimpleNamespace) -> bytes:
    held = LightsAtHand().binding(textures)[LIGHTS_AT_HAND_BINDING]
    assert isinstance(held, bytes)
    return held


@pytest.mark.parametrize("lights", [0, 3, MOST_LIGHTS_AT_HAND, MOST_LIGHTS_AT_HAND + 2])
def test_each_light_is_at_hand_as_the_records_hold_it_and_no_more_than_the_shader_takes(lights: int) -> None:
    before = [-1.0] * 4 * RECORDS_BEFORE
    of_the_lights = [float(number) for number in range(lights * TEXELS_PER_LIGHT * 4)]
    records = struct.pack(f"<{len(before) + len(of_the_lights) + 4}f", *before, *of_the_lights, *[-2.0] * 4)
    textures = SimpleNamespace(records=records, lights=[None] * lights, first_light_texel=RECORDS_BEFORE)

    held = bytes_at_hand(textures)

    declared = re.search(r"float4 texels_at_hand\[(\d+)\]", LIGHT_RECORDS_SLANG)
    assert declared is not None and len(held) == 16 * (2 + int(declared[1]))
    each, kept = TEXELS_PER_LIGHT * 4, min(lights, MOST_LIGHTS_AT_HAND)
    numbers = struct.unpack(f"<{len(held) // 4}f", held)[8:]
    for light in range(MOST_LIGHTS_AT_HAND):
        record = list(numbers[light * TEXELS_AT_HAND * 4 : light * TEXELS_AT_HAND * 4 + each])
        assert record == (of_the_lights[light * each : (light + 1) * each] if light < kept else [0.0] * each)
    assert len(held) <= 16 * 1024, "what every GPU gives a constant buffer"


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


def test_the_lights_at_hand_that_shine_from_a_point_are_told_apart() -> None:
    # A distant light, then a sphere, with rects, disks and a dome between, and one past those at hand.
    kinds = [2.0] * (MOST_LIGHTS_AT_HAND + 1)
    for place, kind in {0: 0.0, 3: 3.0, 4: 4.0, 31: 1.0, 32: 1.0, 63: 0.0, 64: 1.0}.items():
        kinds[place] = kind
    numbers = [number for kind in kinds for number in of_a_kind(kind, 1.0, (1.0, 1.0, 1.0), False)]
    textures = SimpleNamespace(records=struct.pack(f"<{len(numbers)}f", *numbers), lights=kinds, first_light_texel=0)

    of_the_first, of_the_rest = struct.unpack("<12xI12xI", bytes_at_hand(textures)[:32])

    assert of_the_first == 1 << 0 | 1 << 31
    assert of_the_rest == 1 << 0 | 1 << 31


def lights_of(*intensities: float) -> SimpleNamespace:
    numbers = [number for intensity in intensities for number in of_a_kind(1.0, intensity, (1.0, 1.0, 1.0), False)]
    return SimpleNamespace(
        records=struct.pack(f"<{len(numbers)}f", *numbers), lights=[None] * len(intensities), first_light_texel=0
    )


def test_lights_that_change_are_a_value_of_each_frame_from_the_first_change_on() -> None:
    at_hand = LightsAtHand()
    first, again, changed = (at_hand.binding(lights_of(each))[LIGHTS_AT_HAND_BINDING] for each in (1.0, 1.0, 2.0))

    assert isinstance(first, bytes) and first == again, "declared once while they stay"
    assert isinstance(changed, PerFrameAt) and changed.written() == bytes_at_hand(lights_of(2.0))
    back = at_hand.binding(lights_of(1.0))[LIGHTS_AT_HAND_BINDING]
    assert back is changed, "the same value, so the program stays declared"
    assert changed.written() == first


def test_only_the_lights_that_change_take_of_what_a_frame_may_change() -> None:
    at_hand = LightsAtHand()
    at_hand.binding(lights_of(*[1.0] * 40))
    one = at_hand.binding(lights_of(*[1.0] * 7, 2.0, *[1.0] * 32))[LIGHTS_AT_HAND_BINDING]
    two = at_hand.binding(lights_of(*[1.0] * 7, 2.0, 1.0, 3.0, *[1.0] * 30))[LIGHTS_AT_HAND_BINDING]
    both_moved = at_hand.binding(lights_of(*[1.0] * 7, 4.0, 1.0, 5.0, *[1.0] * 30))[LIGHTS_AT_HAND_BINDING]

    assert isinstance(one, PerFrameAt) and len(one.value.data) == 16, "the one texel that changed"
    assert isinstance(two, PerFrameAt) and len(two.value.data) == 2 * TEXELS_AT_HAND * 16 + 16
    assert both_moved is two, "declared again only as another light starts to change"
    assert two.written() == bytes_at_hand(lights_of(*[1.0] * 7, 4.0, 1.0, 5.0, *[1.0] * 30))
