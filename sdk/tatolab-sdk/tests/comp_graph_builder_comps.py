# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The streams and stand-ins both stream graph builder test files use.

A stream's identity is the import path of its function,
`comp_graph_builder_comps:<name>`.
"""

from types import MappingProxyType
from typing import Any

from comp_graph_builder_nodes import (
    FrameFilters,
    FrameInverter,
)
from tatolab.sdk import (
    CompBuilder,
    graph_generator,
)
from tatolab.sdk._node_function import NodeFunction


TENSOR_TO_AUDIO_TYPE = "tatolab.sdk:TensorToAudio"
RIG_CHANNEL_NAMES: "dict[str, Any]" = {"channel_names": ["level"]}


FRAME_INVERTER_TYPE = "comp_graph_builder_nodes:FrameInverter"
BRIGHTNESS_READER_TYPE = "comp_graph_builder_nodes:BrightnessReader"


class StandInMarker:
    """A class carrying a `str` `type`, the way every native marker does."""

    type = "stand_in_builtins::stand_in_marker::StandInMarker"


class UndecoratedFilter:
    """A class that never met `@node`."""


NESTED_INPUT_VALUES: "dict[str, Any]" = {
    "title": "Rig",
    "size": (640, 480),
    "overlay": MappingProxyType({"labels": ["left", "right"], "opacity": 0.5}),
    "enabled": True,
    "device": None,
}


@graph_generator
def every_kind_of_node(comp_builder: CompBuilder) -> None:
    """A class node, a nested one and a marker-shaped class.

    The second line of the description.
    """
    comp_builder.add(FrameInverter)
    comp_builder.add(FrameFilters.FrameDarkener)
    comp_builder.add(StandInMarker)


@graph_generator
def a_project_setting_input_values(comp_builder: CompBuilder) -> None:
    comp_builder.add(StandInMarker, input_values=NESTED_INPUT_VALUES)


def names_of_nodes_added(comp_builder: CompBuilder, *nodes: NodeFunction) -> "list[str]":
    return [comp_builder.add(each_node).name for each_node in nodes]
