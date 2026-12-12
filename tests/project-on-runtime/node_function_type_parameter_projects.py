# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The `@graph_generator` functions `test_node_function_type_parameter.py` runs from the suite project."""

from tatolab.sdk import CompBuilder, graph_generator
from tatolab.testpattern import TestPatternSource

from node_function_type_parameter_probes import HandsOnEachPicture, ReportsThePicturesItReads


@graph_generator
def a_test_pattern_handed_on_by_a_node_function_typed_by_its_parameter(
    comp_builder: CompBuilder,
) -> None:
    pattern = comp_builder.add(TestPatternSource, input_values={"width": 320, "height": 180})
    hand_on = comp_builder.add(HandsOnEachPicture, name="hand-on")
    reader = comp_builder.add(ReportsThePicturesItReads, name="reader")
    comp_builder.connect(pattern.output("video"), hand_on.input("picture_in"))
    comp_builder.connect(hand_on.output("picture_out"), reader.input("pictures"))
