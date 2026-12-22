# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What tells this helper's node its place on its project's beat: the setup command, and the
lifecycle commands after it, each unanswered."""

from __future__ import annotations

from typing import Any

from tatolab.runtime._engine import (
    set_the_beat_inbound_links_of_this_helpers_node,
    set_the_depth_of_this_helpers_node_in_each_step,
)

COMMANDS_TELLING_A_PLACE_ON_THE_BEAT = frozenset({"set_depth_in_each_step", "set_beat_inbound_links"})


def take_the_place_told(verb: str, command: dict[str, Any]) -> None:
    """Note what one of `COMMANDS_TELLING_A_PLACE_ON_THE_BEAT` told."""
    if verb == "set_depth_in_each_step":
        # The node runs in a step once the step's wave reaches its depth.
        set_the_depth_of_this_helpers_node_in_each_step(int(command.get("depth") or 0))
    elif verb == "set_beat_inbound_links":
        _wait_on_each_tick_for(command.get("link_ids") or [])


def take_the_beat_inbound_links_the_setup_command_carried(port_wiring: dict[str, Any]) -> None:
    """Note the node's beat inbound links when `port_wiring`, the setup command's `ports`, carries
    them, so a reactive node follows the beat from its first frame."""
    link_ids = port_wiring.get("beat_inbound_link_ids")
    if link_ids is not None:
        _wait_on_each_tick_for(link_ids)


def _wait_on_each_tick_for(link_ids: list[Any]) -> None:
    """Have a reactive node wait on the links `link_ids` for each tick of the beat."""
    set_the_beat_inbound_links_of_this_helpers_node([str(link_id) for link_id in link_ids])
