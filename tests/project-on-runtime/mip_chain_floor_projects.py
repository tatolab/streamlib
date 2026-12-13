# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""One project per mip-chain probe: each floor producer feeding the reader
that reads its far rows, and the refusal probe alone."""

from tatolab.sdk import CompBuilder, graph_generator

from mip_chain_floor_probes import (
    FloorFromLevelZeroFrameProducer,
    FloorRowsCpuReader,
    FloorThroughTheChainFrameProducer,
    MipChainRefusalProbe,
)


@graph_generator
def floor_through_the_chain_read_downstream(comp_builder: CompBuilder) -> None:
    producer = comp_builder.add(FloorThroughTheChainFrameProducer)
    reader = comp_builder.add(FloorRowsCpuReader)
    comp_builder.connect(
        producer.output("video_to_downstream"), reader.input("video_from_upstream")
    )


@graph_generator
def floor_from_level_zero_read_downstream(comp_builder: CompBuilder) -> None:
    producer = comp_builder.add(FloorFromLevelZeroFrameProducer)
    reader = comp_builder.add(FloorRowsCpuReader)
    comp_builder.connect(
        producer.output("video_to_downstream"), reader.input("video_from_upstream")
    )


@graph_generator
def mip_chain_refusal_probe_alone(comp_builder: CompBuilder) -> None:
    comp_builder.add(MipChainRefusalProbe)
