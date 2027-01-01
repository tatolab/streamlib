# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The project `test_ndi_video_sink.py` runs: the ramps, sent as a source named `Program`."""

from tatolab.networkvideo import NdiVideoSink
from tatolab.sdk import CompBuilder, graph_generator

from ndi_video_sink_probes import ChannelRampsSource


@graph_generator
def the_ramps_sent_over_ndi(comp_builder: CompBuilder) -> None:
    ramps = comp_builder.add(ChannelRampsSource)
    ndi = comp_builder.add(NdiVideoSink, input_values={"name": "Program"})
    comp_builder.connect(ramps.output("video"), ndi.input("video"))
