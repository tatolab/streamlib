# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""One stream per mip-chain probe: each floor producer feeding the reader
that reads its far rows, and the refusal probe alone."""

from tatolab.stream import StreamBuilder, graph_generator

from mip_chain_floor_probes import (
    FloorFromLevelZeroFrameProducer,
    FloorRowsCpuReader,
    FloorThroughTheChainFrameProducer,
    MipChainRefusalProbe,
)


@graph_generator
def floor_through_the_chain_read_downstream(stream_builder: StreamBuilder) -> None:
    producer = stream_builder.add(FloorThroughTheChainFrameProducer)
    reader = stream_builder.add(FloorRowsCpuReader)
    stream_builder.connect(
        producer.output("video_to_downstream"), reader.input("video_from_upstream")
    )


@graph_generator
def floor_from_level_zero_read_downstream(stream_builder: StreamBuilder) -> None:
    producer = stream_builder.add(FloorFromLevelZeroFrameProducer)
    reader = stream_builder.add(FloorRowsCpuReader)
    stream_builder.connect(
        producer.output("video_to_downstream"), reader.input("video_from_upstream")
    )


@graph_generator
def mip_chain_refusal_probe_alone(stream_builder: StreamBuilder) -> None:
    stream_builder.add(MipChainRefusalProbe)
