# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""One project per graphics-kernel probe.

A kernel probe needs no upstream: it acquires its own input texture and color
target and reports from `setup`, so its project is one node. The rendered-frame
readers are the exception — each reads, downstream, the frame a producer
rendered.
"""

from tatolab.sdk import CompBuilder, graph_generator

from graphics_kernel_probes import (
    DepthTestedQuadsFrameProducer,
    FullscreenTriangleDrawProbe,
    GeometryBufferRefusalProbe,
    GraphicsBindingRefusalProbe,
    GraphicsBufferBindingRefusalProbe,
    GraphicsPassShapeRefusalProbe,
    GraphicsStageMismatchProbe,
    IndexedQuadsFrameProducer,
    RefilledIndexedQuadsFrameProducer,
    RenderedFrameCpuReader,
    RenderedTextureFrameProducer,
)
from kept_and_several_target_probes import (
    KeptTargetsFrameProducer,
    TwoColorTargetsFrameProducer,
)


@graph_generator
def fullscreen_triangle_draw_probe_alone(comp_builder: CompBuilder) -> None:
    comp_builder.add(FullscreenTriangleDrawProbe)


@graph_generator
def graphics_binding_refusal_probe_alone(comp_builder: CompBuilder) -> None:
    comp_builder.add(GraphicsBindingRefusalProbe)


@graph_generator
def graphics_stage_mismatch_probe_alone(comp_builder: CompBuilder) -> None:
    comp_builder.add(GraphicsStageMismatchProbe)


@graph_generator
def graphics_buffer_binding_refusal_probe_alone(comp_builder: CompBuilder) -> None:
    comp_builder.add(GraphicsBufferBindingRefusalProbe)


@graph_generator
def graphics_pass_shape_refusal_probe_alone(comp_builder: CompBuilder) -> None:
    comp_builder.add(GraphicsPassShapeRefusalProbe)


@graph_generator
def geometry_buffer_refusal_probe_alone(comp_builder: CompBuilder) -> None:
    comp_builder.add(GeometryBufferRefusalProbe)


@graph_generator
def rendered_texture_frame_read_through_cpu_downstream(comp_builder: CompBuilder) -> None:
    producer = comp_builder.add(RenderedTextureFrameProducer)
    reader = comp_builder.add(RenderedFrameCpuReader)
    comp_builder.connect(
        producer.output("video_to_downstream"), reader.input("video_from_upstream")
    )


@graph_generator
def depth_tested_quads_frame_read_through_cpu_downstream(comp_builder: CompBuilder) -> None:
    producer = comp_builder.add(DepthTestedQuadsFrameProducer)
    reader = comp_builder.add(RenderedFrameCpuReader)
    comp_builder.connect(
        producer.output("video_to_downstream"), reader.input("video_from_upstream")
    )


@graph_generator
def indexed_quads_frame_read_through_cpu_downstream(comp_builder: CompBuilder) -> None:
    producer = comp_builder.add(IndexedQuadsFrameProducer)
    reader = comp_builder.add(RenderedFrameCpuReader)
    comp_builder.connect(
        producer.output("video_to_downstream"), reader.input("video_from_upstream")
    )


@graph_generator
def refilled_indexed_quads_frame_read_through_cpu_downstream(
    comp_builder: CompBuilder,
) -> None:
    producer = comp_builder.add(RefilledIndexedQuadsFrameProducer)
    reader = comp_builder.add(RenderedFrameCpuReader)
    comp_builder.connect(
        producer.output("video_to_downstream"), reader.input("video_from_upstream")
    )


@graph_generator
def kept_targets_frame_read_through_cpu_downstream(comp_builder: CompBuilder) -> None:
    producer = comp_builder.add(KeptTargetsFrameProducer)
    reader = comp_builder.add(RenderedFrameCpuReader)
    comp_builder.connect(
        producer.output("video_to_downstream"), reader.input("video_from_upstream")
    )


@graph_generator
def two_color_targets_frame_read_through_cpu_downstream(comp_builder: CompBuilder) -> None:
    producer = comp_builder.add(TwoColorTargetsFrameProducer)
    reader = comp_builder.add(RenderedFrameCpuReader)
    comp_builder.connect(
        producer.output("video_to_downstream"), reader.input("video_from_upstream")
    )
