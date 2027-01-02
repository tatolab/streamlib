# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The projects `test_ndi_video_sink.py` runs: the ramps, sent as a source named `Program`."""

from tatolab.networkvideo import NdiVideoSink
from tatolab.sdk import CompBuilder, graph_generator

from ndi_video_sink_probes import HIGH_DEFINITION, STANDARD_DEFINITION, ChannelRampsSource


def _the_ramps_sent(comp_builder: CompBuilder, extent: "tuple[int, int]") -> None:
    ramps = comp_builder.add(
        ChannelRampsSource, input_values={"width": extent[0], "height": extent[1]}
    )
    ndi = comp_builder.add(NdiVideoSink, input_values={"name": "Program"})
    comp_builder.connect(ramps.output("video"), ndi.input("video"))


@graph_generator
def standard_definition_ramps_sent_over_ndi(comp_builder: CompBuilder) -> None:
    _the_ramps_sent(comp_builder, STANDARD_DEFINITION)


@graph_generator
def high_definition_ramps_sent_over_ndi(comp_builder: CompBuilder) -> None:
    _the_ramps_sent(comp_builder, HIGH_DEFINITION)
