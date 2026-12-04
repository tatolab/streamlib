# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The `@graph_generator` function `test_one_and_two_channel_textures.py` runs from the suite
project."""

from tatolab.stream import StreamBuilder, TensorToTexture, graph_generator

from one_and_two_channel_texture_nodes import (
    ReportsTheValuesOfEachTexture,
    WritesOneAndTwoChannelValues,
)


@graph_generator
def one_and_two_channel_textures_from_a_python_and_a_rust_node(
    stream_builder: StreamBuilder,
) -> None:
    """The Python writer's own `r32_float` texture, and the `r32_float` and `rg16_float`
    textures `TensorToTexture` makes of its tensors, each into the reader."""
    writer = stream_builder.add(WritesOneAndTwoChannelValues, name="writer")
    depth_to_texture = stream_builder.add(
        TensorToTexture, name="depth-to-texture", input_values={"format": "r32_float"}
    )
    flow_to_texture = stream_builder.add(
        TensorToTexture, name="flow-to-texture", input_values={"format": "rg16_float"}
    )
    reader = stream_builder.add(ReportsTheValuesOfEachTexture, name="reader")
    stream_builder.connect(writer.output("depth"), reader.input("from_python"))
    stream_builder.connect(writer.output("depth_tensor"), depth_to_texture.input("array"))
    stream_builder.connect(writer.output("flow_tensor"), flow_to_texture.input("array"))
    stream_builder.connect(depth_to_texture.output("image"), reader.input("from_rust"))
    stream_builder.connect(
        flow_to_texture.output("image"), reader.input("from_rust_two_channel")
    )
