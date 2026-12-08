# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""One stream per cube probe: the producer feeding the reader that reads its
strip, and the refusal probe alone."""

from tatolab.stream import StreamBuilder, graph_generator

from cube_faces_probes import CubeAxesCpuReader, CubeAxesFrameProducer, CubeRefusalProbe


@graph_generator
def cube_axes_read_downstream(stream_builder: StreamBuilder) -> None:
    producer = stream_builder.add(CubeAxesFrameProducer)
    reader = stream_builder.add(CubeAxesCpuReader)
    stream_builder.connect(
        producer.output("video_to_downstream"), reader.input("video_from_upstream")
    )


@graph_generator
def cube_refusal_probe_alone(stream_builder: StreamBuilder) -> None:
    stream_builder.add(CubeRefusalProbe)
