# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The filter, generator and transform nodes take one Color or Vector where they took separate
numbers, each defaulting to the numbers it replaced, a Color opaque."""

from __future__ import annotations

from typing import Any

import pytest
from core_nodes.filters import ChromaKey, FilmFinish, Vignette
from core_nodes.generators import Checkerboard, Circle, Gradient, RadialGradient, Rectangle
from core_nodes.transform import Tile, Transform

COLOR = {"type": "color"}
VECTOR2 = {"type": "vector", "component_count": "two"}


def the_input(declared: Any, name: str) -> dict[str, Any]:
    return next(port for port in declared.__tatolab_node_input_ports__ if port["name"] == name)


def opaque(red: float, green: float, blue: float) -> dict[str, float]:
    return {"red": red, "green": green, "blue": blue, "alpha": 1.0}


@pytest.mark.parametrize(
    ("declared", "input_name", "pin_type", "default"),
    [
        (ChromaKey, "key", COLOR, opaque(0.0, 1.0, 0.0)),
        (Gradient, "start", COLOR, opaque(0.0, 0.0, 0.0)),
        (Gradient, "end", COLOR, opaque(1.0, 1.0, 1.0)),
        (RadialGradient, "center", VECTOR2, {"x": 0.5, "y": 0.5}),
        (RadialGradient, "inner", COLOR, opaque(1.0, 1.0, 1.0)),
        (RadialGradient, "outer", COLOR, opaque(0.0, 0.0, 0.0)),
        (Checkerboard, "scroll", VECTOR2, {"x": 0.0, "y": 0.0}),
        (Circle, "center", VECTOR2, {"x": 0.5, "y": 0.5}),
        (Circle, "color", COLOR, opaque(1.0, 1.0, 1.0)),
        (Rectangle, "center", VECTOR2, {"x": 0.5, "y": 0.5}),
        (Rectangle, "color", COLOR, opaque(1.0, 1.0, 1.0)),
        (Transform, "move", VECTOR2, {"x": 0.0, "y": 0.0}),
        (Tile, "scroll", VECTOR2, {"x": 0.0, "y": 0.0}),
    ],
)
def test_each_typed_input_defaults_to_the_numbers_it_replaced(
    declared: Any, input_name: str, pin_type: dict[str, str], default: dict[str, float]
):
    typed_input = the_input(declared, input_name)
    assert typed_input["pin_declaration"]["pin_type"] == {"kind": "is", "pin_type": pin_type}
    assert typed_input["pin_default"] == default


@pytest.mark.parametrize(
    "declared", [ChromaKey, Gradient, RadialGradient, Checkerboard, Circle, Rectangle, Transform, Tile]
)
def test_no_input_of_a_retired_number_is_left(declared: Any):
    retired_endings = ("_red", "_green", "_blue", "_x", "_y")
    names = [port["name"] for port in declared.__tatolab_node_input_ports__]
    assert not [name for name in names if name.endswith(retired_endings) or name in {"red", "green", "blue"}]


def test_film_finish_starts_with_its_vignette_and_grain_off():
    assert the_input(FilmFinish, "vignette_amount")["pin_default"] == 0.0
    assert the_input(FilmFinish, "grain_amount")["pin_default"] == 0.0


def test_film_finish_seeds_its_grain_from_each_frames_own_time_at_film_rate():
    assert the_input(FilmFinish, "grain_rate")["pin_default"] == 24.0
    assert not [port for port in FilmFinish.__tatolab_node_input_ports__ if port["name"] == "time"]
    assert "floor(image.time * max(grain_rate, 0.0))" in FilmFinish.__tatolab_node_shader_source__


def test_film_finish_s_grain_is_even_noise_until_it_is_asked_to_look_like_film():
    assert the_input(FilmFinish, "grain_like_film")["pin_default"] == 0.0
    assert "if (grain_like_film > 0.0)" in FilmFinish.__tatolab_node_shader_source__


def test_film_finish_darkens_its_corners_as_vignette_does():
    def shade_body(declared: Any, node_name: str) -> str:
        source = declared.__tatolab_node_shader_source__
        start = source.index(f"float {node_name}_vignette_shade(")
        return source[source.index("{", start) : source.index("}", start) + 1]

    assert shade_body(FilmFinish, "FilmFinish") == shade_body(Vignette, "Vignette")


def test_film_finish_marks_its_vignette_and_grain_as_the_finish_off_at_zero():
    annotations = {
        port["name"]: port.get("pin_declaration", {}).get("annotations", {})
        for port in FilmFinish.__tatolab_node_input_ports__
    }
    assert annotations["vignette_amount"].get("finish_off") == 0.0
    assert annotations["grain_amount"].get("finish_off") == 0.0
    assert "finish_off" not in annotations["vignette_size"]
