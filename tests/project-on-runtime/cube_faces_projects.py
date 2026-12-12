# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""One project per cube probe: the producer feeding the reader that reads its
strip, and the refusal probe alone."""

from tatolab.sdk import CompBuilder, graph_generator

from cube_faces_probes import CubeAxesCpuReader, CubeAxesFrameProducer, CubeRefusalProbe


@graph_generator
def cube_axes_read_downstream(comp_builder: CompBuilder) -> None:
    producer = comp_builder.add(CubeAxesFrameProducer)
    reader = comp_builder.add(CubeAxesCpuReader)
    comp_builder.connect(
        producer.output("video_to_downstream"), reader.input("video_from_upstream")
    )


@graph_generator
def cube_refusal_probe_alone(comp_builder: CompBuilder) -> None:
    comp_builder.add(CubeRefusalProbe)
