# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Projects wiring the audio and video nodes into each other with no adapter
between them, each run from the suite project to prove the engine loads the
wiring as the nodes publish their ports."""

from tatolab.h264 import H264Decoder, H264Encoder
from tatolab.h265 import H265Decoder, H265Encoder
from tatolab.microphone import MicrophoneSource
from tatolab.opus import OpusDecoder, OpusEncoder
from tatolab.speaker import SpeakerSink
from tatolab.testpattern import TestPatternSource
from tatolab.sdk import (
    CompBuilder,
    graph_generator,
)


@graph_generator
def microphone_wired_straight_into_a_speaker(comp_builder: CompBuilder) -> None:
    microphone = comp_builder.add(MicrophoneSource)
    speaker = comp_builder.add(SpeakerSink)
    comp_builder.connect(microphone.output("audio"), speaker.input("audio"))


@graph_generator
def microphone_through_the_opus_round_trip_into_a_speaker(comp_builder: CompBuilder) -> None:
    microphone = comp_builder.add(MicrophoneSource)
    encoder = comp_builder.add(OpusEncoder)
    decoder = comp_builder.add(OpusDecoder)
    speaker = comp_builder.add(SpeakerSink)
    comp_builder.connect(microphone.output("audio"), encoder.input("audio"))
    comp_builder.connect(encoder.output("encoded_audio"), decoder.input("encoded_audio"))
    comp_builder.connect(decoder.output("audio"), speaker.input("audio"))


def _add_a_codec_round_trip(
    comp_builder: CompBuilder,
    encoder_class: "type[H264Encoder] | type[H265Encoder]",
    decoder_class: "type[H264Decoder] | type[H265Decoder]",
) -> None:
    pattern = comp_builder.add(TestPatternSource)
    encoder = comp_builder.add(encoder_class)
    decoder = comp_builder.add(decoder_class)
    comp_builder.connect(pattern.output("video"), encoder.input("video"))
    comp_builder.connect(encoder.output("encoded_video"), decoder.input("encoded_video"))


@graph_generator
def h264_round_trip(comp_builder: CompBuilder) -> None:
    _add_a_codec_round_trip(comp_builder, H264Encoder, H264Decoder)


@graph_generator
def h265_round_trip(comp_builder: CompBuilder) -> None:
    _add_a_codec_round_trip(comp_builder, H265Encoder, H265Decoder)
