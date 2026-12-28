# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The node types of a scene say what they convert, so a link that cannot be made names one: what
each states it gives is what the pins of Model and Instances state they need."""

from __future__ import annotations

from typing import Any

import pytest

from tatolab.scene import DetectionsToBoxes, FacePointsTo3D, Instances, Material, Model

CONVERSION_STAMP = "__tatolab_node_conversion__"


def meaning_of(node_type: Any, direction: str, name: str) -> "str | None":
    ports = getattr(node_type, f"__tatolab_node_{direction}_ports__")
    port = next(port for port in ports if port["name"] == name)
    return port["pin_declaration"].get("annotations", {}).get("meaning")


def outputs_converted_into(node_type: Any) -> "list[tuple[str, str]]":
    return [(pins["input"], pins["output"]) for pins in getattr(node_type, CONVERSION_STAMP)]


@pytest.mark.parametrize(
    "converts, pins, into, needed_by",
    [
        (DetectionsToBoxes, ("detections", "positions"), Instances, "positions"),
        (DetectionsToBoxes, ("detections", "sizes"), Instances, "sizes"),
        (DetectionsToBoxes, ("detections", "colors"), Instances, "colors"),
        (FacePointsTo3D, ("face_points", "positions"), Instances, "positions"),
        (Material, ("inputs.picture", "material"), Instances, "material"),
        (Material, ("inputs.picture", "material"), Model, "material"),
    ],
)
def test_each_gives_what_the_pin_it_feeds_needs(
    converts: Any, pins: "tuple[str, str]", into: Any, needed_by: str
):
    assert pins in outputs_converted_into(converts)
    given = meaning_of(converts, "output", pins[1])
    assert given is not None
    assert given == meaning_of(into, "input", needed_by)


def test_face_points_are_places_in_the_picture_until_they_are_placed_in_the_scene():
    assert meaning_of(FacePointsTo3D, "input", "face_points") == "places in the picture"
    assert meaning_of(FacePointsTo3D, "output", "positions") == "places in the scene"
