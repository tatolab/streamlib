# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The test pattern through this wheel's `H264Encoder`, as one comp's graph.

`owned_device_encoders.sh` writes one project holding a comp per encoder, each
`comps/owned_device_encoder_<n>.comp.json` the graph the `@graph_generator`
`owned_device_encoder_<n>` here builds, and opens it on one runtime with
`tatolab open --dir`. Each encoder runs in its own helper on a device that
helper owns, and each comp sends its encoder's port to the fixture's relay
through `MoqGateway` → `MoqTrack` → `MoqTrackSend`, so `graph` counts what it
writes and `owned_device_encoders.sh` reads it there as a track. Node names
carry the comp's number, so the runtime's log tells each helper apart.

`STREAMLIB_FIXTURE_RELAY_URL`, in the environment of the runtime
`owned_device_encoders.sh` starts, which the compile inherits, names the relay
the fixture started.
"""

import os

from tatolab.moq import MoqGateway, MoqTrack, MoqTrackSend
from tatolab.sdk import CompBuilder, graph_generator
from tatolab.testpattern import TestPatternSource

from tatolab.h264 import H264Encoder

# Stated rather than left to the encoder's default, so the run's GOP structure
# is the one the engine's codec rig measures over.
ENCODER_KEYFRAME_INTERVAL_SECONDS = 2

FIXTURE_RELAY_URL_VARIABLE = "STREAMLIB_FIXTURE_RELAY_URL"

#: The encoder's track in each comp's broadcast.
ENCODED_VIDEO_TRACK = "encoded_video"


def broadcast_of_owned_device_encoder_comp(comp_number: int) -> str:
    """The broadcast comp `<n>`'s gateway publishes; the relay serves it as `<this>.hang`."""
    return f"owned-device-encoder-{comp_number}"


def test_pattern_through_an_owned_device_encoder(
    comp_builder: CompBuilder, comp_number: int
) -> None:
    """Add `test_pattern_<n>` → `encoder_<n>` and send the encoder's `encoded_video` to the relay."""
    relay_url = os.environ.get(FIXTURE_RELAY_URL_VARIABLE)
    if not relay_url:
        raise SystemExit(f"{FIXTURE_RELAY_URL_VARIABLE} is unset, so the comp names no relay")
    test_pattern = comp_builder.add(
        TestPatternSource, name=f"test_pattern_{comp_number}"
    )
    encoder = comp_builder.add(
        H264Encoder,
        name=f"encoder_{comp_number}",
        input_values={"keyframe_interval_seconds": ENCODER_KEYFRAME_INTERVAL_SECONDS},
    )
    gateway = comp_builder.add(
        MoqGateway,
        name=f"gateway_{comp_number}",
        input_values={
            "kind": "moq-relay",
            "relay_url": relay_url,
            "broadcast": broadcast_of_owned_device_encoder_comp(comp_number),
        },
    )
    encoded_video_track = comp_builder.add(
        MoqTrack,
        name=f"encoded_video_track_{comp_number}",
        input_values={"track": ENCODED_VIDEO_TRACK},
    )
    comp_builder.connect(gateway.output("connection"), encoded_video_track.input("gateway"))
    send = comp_builder.add(MoqTrackSend, name=f"send_{comp_number}")
    comp_builder.connect(encoded_video_track.output("connection"), send.input("track"))
    comp_builder.connect(test_pattern.output("video"), encoder.input("video"))
    comp_builder.connect(encoder.output("encoded_video"), send.input("content"))


@graph_generator
def owned_device_encoder_1(comp_builder: CompBuilder) -> None:
    test_pattern_through_an_owned_device_encoder(comp_builder, 1)


@graph_generator
def owned_device_encoder_2(comp_builder: CompBuilder) -> None:
    test_pattern_through_an_owned_device_encoder(comp_builder, 2)


@graph_generator
def owned_device_encoder_3(comp_builder: CompBuilder) -> None:
    test_pattern_through_an_owned_device_encoder(comp_builder, 3)


@graph_generator
def owned_device_encoder_4(comp_builder: CompBuilder) -> None:
    test_pattern_through_an_owned_device_encoder(comp_builder, 4)
