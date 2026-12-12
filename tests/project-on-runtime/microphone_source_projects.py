# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The `@graph_generator` functions `test_microphone_source.py` runs from the suite project."""

from tatolab.microphone import MicrophoneSource
from project_clock_of_a_suite_comp import runs_on_the_project_clock, scaled_project_clock
from tatolab.sdk import CompBuilder, graph_generator

from microphone_source_probes import ChannelsBlockProbe

UNOPENABLE_DEVICE_ID = "not-a-real-audio-device"
SLOW_MOTION_SCALE = 0.5


@graph_generator
def one_microphone_source_left_unnamed(comp_builder: CompBuilder) -> None:
    comp_builder.add(MicrophoneSource)


@graph_generator
def microphone_into_an_audio_block_probe(comp_builder: CompBuilder) -> None:
    """Added with no `config` at all — the spelling for a block that needs no
    configuration, and the one that reaches the backend's default device."""
    microphone = comp_builder.add(MicrophoneSource)
    probe = comp_builder.add(ChannelsBlockProbe)
    comp_builder.connect(microphone.output("audio"), probe.input("audio_from_upstream"))


@runs_on_the_project_clock(scaled_project_clock(scale=SLOW_MOTION_SCALE))
@graph_generator
def microphone_into_an_audio_block_probe_in_slow_motion(comp_builder: CompBuilder) -> None:
    microphone = comp_builder.add(MicrophoneSource)
    probe = comp_builder.add(ChannelsBlockProbe)
    comp_builder.connect(microphone.output("audio"), probe.input("audio_from_upstream"))


@graph_generator
def microphone_source_naming_an_unopenable_device(comp_builder: CompBuilder) -> None:
    comp_builder.add(MicrophoneSource, input_values={"device_id": UNOPENABLE_DEVICE_ID})
