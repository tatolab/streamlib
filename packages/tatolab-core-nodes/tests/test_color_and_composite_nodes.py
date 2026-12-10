# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Duotone takes a Color where it took three numbers, defaulting to those numbers' defaults,
opaque; and the colour nodes OpenColorIO's Colour Grade and Colour transform replaced are refused
by name, saying what replaced them."""

from __future__ import annotations

from typing import Any

import pytest
import core_nodes.color
from core_nodes.color import Duotone

COLOR_INPUT_DECLARATION = {"pin_type": {"kind": "is", "pin_type": {"type": "color"}}, "flow": "value"}


def the_input(declared: Any, name: str) -> dict[str, Any]:
    return next(port for port in declared.__tatolab_node_input_ports__ if port["name"] == name)


@pytest.mark.parametrize(
    ("declared", "input_name", "default"),
    [
        (Duotone, "dark", {"red": 0.05, "green": 0.0, "blue": 0.3, "alpha": 1.0}),
        (Duotone, "light", {"red": 1.0, "green": 0.8, "blue": 0.4, "alpha": 1.0}),
    ],
)
def test_each_color_input_defaults_to_the_numbers_it_replaced(
    declared: Any, input_name: str, default: dict[str, float]
):
    color_input = the_input(declared, input_name)
    assert color_input["pin_declaration"] == COLOR_INPUT_DECLARATION
    assert color_input["pin_default"] == default


@pytest.mark.parametrize(
    ("declared", "inputs"),
    [(Duotone, ["image", "dark", "light"])],
)
def test_no_input_of_a_retired_number_is_left(declared: Any, inputs: list[str]):
    assert [port["name"] for port in declared.__tatolab_node_input_ports__] == inputs


@pytest.mark.parametrize(
    ("retired", "replacement"),
    [
        ("Level", "use Colour Grade"),
        ("HsvAdjust", "use Colour Grade"),
        ("Tint", "use Colour Grade's `temperature` and `tint`"),
        ("Lookup", "use Colour Grade's `look`"),
    ],
)
def test_a_retired_colour_node_is_refused_by_name_saying_what_replaced_it(retired: str, replacement: str):
    with pytest.raises(AttributeError, match=f"core_nodes.color:{retired} was retired: {replacement}"):
        getattr(core_nodes.color, retired)
    with pytest.raises(AttributeError, match="has no attribute 'Sepia'"):
        getattr(core_nodes.color, "Sepia")
