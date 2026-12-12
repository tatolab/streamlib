# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The `@graph_generator` functions `test_stream_graph_load_on_tatolabd.py` runs to load a
fragment inside a fragment."""

from runtime_load_served_graph_nodes import LoadedFrameSink
from tatolab.sdk import GraphInput, PinTypeChoice, CompBuilder, Texture, graph_generator
from tatolab.testpattern import TestPatternSource


@graph_generator
def sink_behind_an_input(comp_builder: CompBuilder) -> None:
    source = comp_builder.add(GraphInput, input_values={"port": "video", "pin_type": PinTypeChoice(Texture)})
    sink = comp_builder.add(LoadedFrameSink, name="sink")
    comp_builder.connect(source.output("value"), sink.input("video_from_upstream"))


@graph_generator
def look(comp_builder: CompBuilder) -> None:
    source = comp_builder.add(GraphInput, input_values={"port": "video", "pin_type": PinTypeChoice(Texture)})
    soft = comp_builder.add(sink_behind_an_input, name="soft")
    comp_builder.connect(source.output("value"), soft.input("video"))


@graph_generator
def pattern_into_a_look_holding_a_fragment(comp_builder: CompBuilder) -> None:
    pattern = comp_builder.add(
        TestPatternSource, name="pattern", input_values={"width": 320, "height": 180}
    )
    placed_look = comp_builder.add(look, name="look")
    comp_builder.connect(pattern.output("video"), placed_look.input("video"))
