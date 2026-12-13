# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The project of the float picture CPU read: a drawing source and a reading sink."""

from tatolab.sdk import CompBuilder, graph_generator

from float_picture_cpu_read_probes import FloatPictureCpuReadingSink, FloatPictureDrawingSource


@graph_generator
def a_float_picture_read_on_the_cpu_by_another_node(comp_builder: CompBuilder) -> None:
    source = comp_builder.add(FloatPictureDrawingSource)
    sink = comp_builder.add(FloatPictureCpuReadingSink)
    comp_builder.connect(source.output("picture"), sink.input("picture"))
