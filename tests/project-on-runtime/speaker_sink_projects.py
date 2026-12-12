# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The `@graph_generator` functions `test_speaker_sink.py` runs from the suite project."""

from tatolab.microphone import MicrophoneSource
from tatolab.speaker import SpeakerSink
from tatolab.sdk import CompBuilder, graph_generator

from speaker_sink_probes import AudioBlockCountingProbe

SPEAKER_NODE_NAME = "speakersink"
UNOPENABLE_DEVICE_ID = "not-a-real-audio-device"


@graph_generator
def one_speaker_sink_left_unnamed(comp_builder: CompBuilder) -> None:
    comp_builder.add(SpeakerSink)


@graph_generator
def microphone_into_a_speaker_and_a_block_counting_probe(comp_builder: CompBuilder) -> None:
    """A microphone wired straight to a speaker, with no Python in the sample path.

    `comp_builder.add` with no `config` on either end records `{}`. The two
    ends need not agree on rate, channels or dtype, and on a stock machine they
    do not: the ALSA arm asks a capture device for mono. `SpeakerSink`'s input
    port declares a 48 kHz stereo `f32` window, so the engine converts every
    block into the format the speaker opened its playback stream in.

    The probe hangs off the same output the speaker reads, so the test has a
    marker saying enough blocks have really flowed rather than a sleep guessing
    that they have. It is a second consumer of the microphone's port, not a
    stage between the two nodes.
    """
    microphone = comp_builder.add(MicrophoneSource)
    speaker = comp_builder.add(SpeakerSink, name=SPEAKER_NODE_NAME)
    comp_builder.connect(microphone.output("audio"), speaker.input("audio"))

    probe = comp_builder.add(AudioBlockCountingProbe)
    comp_builder.connect(microphone.output("audio"), probe.input("audio_from_upstream"))


@graph_generator
def speaker_sink_naming_an_unopenable_device(comp_builder: CompBuilder) -> None:
    comp_builder.add(SpeakerSink, input_values={"device_id": UNOPENABLE_DEVICE_ID})
