# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The lifecycle commands that tell this helper's node its place on its
project's beat. Each is unanswered."""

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
        # A reactive node waits on these links for each tick of the beat.
        set_the_beat_inbound_links_of_this_helpers_node(
            [str(link_id) for link_id in command.get("link_ids") or []]
        )
