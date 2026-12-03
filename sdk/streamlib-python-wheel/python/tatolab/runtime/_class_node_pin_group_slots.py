# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""How many slots each `PinGroup` of a class node is built with, read off its `setup` command.

The engine builds a node for the slots it holds: as many as the group's Integer input named
after it holds, and never fewer than reach the last slot a link or an island reaches; a node
holding no count holds as many as its links, islands and slots' values reach. Nothing rebuilds a
class node when either changes, so the count read here holds for the node's life.
"""

from __future__ import annotations

from collections.abc import Iterable
from typing import Any

from tatolab.stream._class_node_pin_group import (
    PIN_GROUP_SLOT_PORT_NAME_SEPARATOR,
    ClassNodePinGroup,
)

__all__ = ["the_ports_of_the_slots_built", "the_slot_count_of_each_pin_group"]

# The most slots a pin group holds on one node, as the engine's `PIN_GROUP_MOST_SLOTS`.
_PIN_GROUP_MOST_SLOTS = 64


def the_slot_count_of_each_pin_group(
    pin_groups: "tuple[ClassNodePinGroup, ...]", port_wiring: "dict[str, Any]"
) -> "dict[str, int]":
    """How many slots each of `pin_groups` is built with, by its name, from the `ports` of a
    `setup` command: its count input's value and never fewer than reach the last slot a link or
    an island reaches; with no count, as many as reach the last slot a link, an island or a value
    reaches, as the engine's `PinGroupDescriptor::the_slot_count_held` holds."""
    reached = [
        *(link["name"] for link in port_wiring.get("inputs") or []),
        *(link["name"] for link in port_wiring.get("outputs") or []),
        *(island["input_port"] for island in port_wiring.get("islands") or []),
    ]
    input_values = port_wiring.get("input_values") or {}
    slot_counts: "dict[str, int]" = {}
    for pin_group in pin_groups:
        count = input_values.get(pin_group.name)
        if isinstance(count, int) and not isinstance(count, bool) and count >= 0:
            held = count
        else:
            held = _past_the_last_slot(pin_group, input_values)
        slot_counts[pin_group.name] = min(
            max(held, _past_the_last_slot(pin_group, reached)), _PIN_GROUP_MOST_SLOTS
        )
    return slot_counts


def _past_the_last_slot(pin_group: ClassNodePinGroup, ports: "Iterable[str]") -> int:
    """One past the last slot of `pin_group` any of `ports` names; 0 when none names one."""
    slots = [_the_slot_a_port_names(pin_group, port) for port in ports]
    return max((slot + 1 for slot in slots if slot is not None), default=0)


def the_ports_of_the_slots_built(
    pin_groups: "tuple[ClassNodePinGroup, ...]", slot_counts: "dict[str, int]"
) -> "tuple[list[str], list[str]]":
    """The input and the output ports of every slot each of `pin_groups` is built with."""
    inputs: "list[str]" = []
    outputs: "list[str]" = []
    for pin_group in pin_groups:
        slot_inputs, slot_outputs = pin_group.slot_ports(slot_counts[pin_group.name])
        inputs.extend(slot_inputs)
        outputs.extend(slot_outputs)
    return inputs, outputs


def _the_slot_a_port_names(pin_group: ClassNodePinGroup, port: str) -> "int | None":
    """The slot of `pin_group` port `port` names, `layers.2.picture` naming 2; `None` for a port of
    no slot of it."""
    parts = port.split(PIN_GROUP_SLOT_PORT_NAME_SEPARATOR, 2)
    if len(parts) != 3 or parts[0] != pin_group.name or not parts[1].isdigit():
        return None
    if not any(member.port == parts[2] for member in pin_group.members):
        return None
    return int(parts[1])
