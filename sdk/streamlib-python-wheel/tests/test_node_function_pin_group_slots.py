# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A node function's `PinGroup` is built with the slots its `setup` command reaches, each slot's
ports declared slot by slot.

A group is built with as many slots as its input named after it holds, never fewer than reach
the last slot a link or an island reaches; with no count, as many as its links, islands and
slots' values reach. How each slot reads through its own ports and takes a value set live is
held by the node function's own helper tests.
"""

from __future__ import annotations

from dataclasses import dataclass

from tatolab.runtime._class_node_pin_group_slots import the_slot_count_of_each_pin_group
from tatolab.runtime._node_hosting import (
    class_node_pin_groups_of,
    the_slots_its_pin_groups_are_built_with,
)
from tatolab.stream import PinGroup, node
from tatolab.stream._class_node_pins import InputPin, OutputPin


@dataclass(frozen=True)
class Layer:
    level: InputPin[float]
    gain: float = 1.0


@dataclass(frozen=True)
class Band:
    banded: OutputPin[float]


@node(execution="continuous", interval_ms=5)
def LayerMixer(
    *,
    layers: PinGroup[Layer],
    bands: PinGroup[Band],
    mixed: OutputPin[float],
) -> None:
    """Sums the level each layer reads scaled by its gain."""


def test_a_group_holds_its_count_and_never_fewer_slots_than_its_links_and_islands_reach():
    """Fail-without-fix: count the links alone and a gap before `layers.2` builds two slots,
    leaving the wired `layers.2.level` with no slot; read the count of a group of wired inputs
    as none and `layers` set to 5 builds three."""
    pin_groups = class_node_pin_groups_of(LayerMixer)

    assert the_slot_count_of_each_pin_group(pin_groups, {}) == {"layers": 0, "bands": 0}
    assert the_slot_count_of_each_pin_group(
        pin_groups,
        {
            "inputs": [{"name": "layers.2.level"}, {"name": "level"}],
            "islands": [{"input_port": "layers.0.gain"}],
            "input_values": {"bands": 3, "layers.7.nothing": 1.0},
        },
    ) == {"layers": 3, "bands": 3}
    assert the_slot_count_of_each_pin_group(
        pin_groups,
        {
            "inputs": [{"name": "layers.2.level"}],
            "input_values": {"layers": 5, "bands": 1},
        },
    ) == {"layers": 5, "bands": 1}


def test_a_node_holding_no_count_holds_as_many_slots_as_its_slots_values_reach():
    """A node saved before groups stored their count opens with the slot its value is set on.
    Fail-without-fix: read the links alone and `layers.1.gain` has no slot."""
    pin_groups = class_node_pin_groups_of(LayerMixer)

    assert the_slot_count_of_each_pin_group(
        pin_groups, {"input_values": {"layers.1.gain": 0.5}}
    ) == {"layers": 2, "bands": 0}


def test_the_slot_ports_of_a_group_are_declared_slot_by_slot():
    counts, inputs, outputs = the_slots_its_pin_groups_are_built_with(
        LayerMixer,
        {"inputs": [{"name": "layers.1.level"}], "input_values": {"bands": 2}},
    )

    assert counts == {"layers": 2, "bands": 2}
    assert inputs == [
        "layers.0.level",
        "layers.0.gain",
        "layers.1.level",
        "layers.1.gain",
    ]
    assert outputs == ["bands.0.banded", "bands.1.banded"]
