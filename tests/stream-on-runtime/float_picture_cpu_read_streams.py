# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The stream of the float picture CPU read: a drawing source and a reading sink."""

from tatolab.stream import StreamBuilder, graph_generator

from float_picture_cpu_read_probes import FloatPictureCpuReadingSink, FloatPictureDrawingSource


@graph_generator
def a_float_picture_read_on_the_cpu_by_another_node(stream_builder: StreamBuilder) -> None:
    source = stream_builder.add(FloatPictureDrawingSource)
    sink = stream_builder.add(FloatPictureCpuReadingSink)
    stream_builder.connect(source.output("picture"), sink.input("picture"))
