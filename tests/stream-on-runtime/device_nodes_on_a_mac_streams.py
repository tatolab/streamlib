# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The `@graph_generator` functions `test_device_nodes_on_a_mac.py` runs from the suite
project."""

import uuid

from tatolab.camera import CameraSource
from tatolab.microphone import MicrophoneSource
from tatolab.speaker import SpeakerSink
from tatolab.stream import StreamBuilder, graph_generator
from tatolab.testpattern import TestPatternSource
from tatolab.virtualcamera import VirtualCameraSink

from device_nodes_on_a_mac_probes import CountsTheAudioBlocksItReads, CountsTheVideoFramesItReads

CAMERA_NODE_NAME = "camerasource"
MICROPHONE_NODE_NAME = "microphonesource"
SPEAKER_NODE_NAME = "speakersink"

#: The UID of Tato Studio Camera's own device, the namespace of each camera it adds.
TATO_STUDIO_CAMERA_DEVICE_UID = uuid.UUID("5A1C3E0B-7D2F-4B8E-9C61-3F0A2B7E4D19")
#: The size the test pattern behind a camera of the suite's own is drawn at, small enough to cost
#: nothing.
TEST_PATTERN_EXTENT = {"width": 320, "height": 180}


def tato_studio_camera_device_id(camera_name: str) -> str:
    """The AVFoundation unique ID of the camera Tato Studio Camera adds while a
    `VirtualCameraSink` of this name runs: a version-5 UUID of the name, the same on every run."""
    return str(uuid.uuid5(TATO_STUDIO_CAMERA_DEVICE_UID, camera_name)).upper()


#: The camera the camera switches to: one of the suite's own, so a switch never takes a camera
#: someone is using, nor an iPhone's.
SECOND_CAMERA_NAME = "Device suite second camera"
SECOND_CAMERA_DEVICE_ID = tato_studio_camera_device_id(SECOND_CAMERA_NAME)
#: The camera a test plugs in and pulls out: Tato Studio Camera adds a camera of this name while
#: a `VirtualCameraSink` named so runs, as a USB camera plugged in.
REPLUGGED_CAMERA_NAME = "Device suite replugged camera"
REPLUGGED_CAMERA_DEVICE_ID = tato_studio_camera_device_id(REPLUGGED_CAMERA_NAME)


def a_microphone_counted_and_a_silent_speaker(stream_builder: StreamBuilder) -> None:
    """Each on its default device. The microphone's blocks are counted, and the speaker is
    wired to nothing, so it plays no sound."""
    microphone = stream_builder.add(MicrophoneSource, name=MICROPHONE_NODE_NAME)
    probe = stream_builder.add(CountsTheAudioBlocksItReads)
    stream_builder.connect(microphone.output("audio"), probe.input("audio_from_upstream"))
    stream_builder.add(SpeakerSink, name=SPEAKER_NODE_NAME)


@graph_generator
def a_microphone_and_a_speaker(stream_builder: StreamBuilder) -> None:
    """A microphone whose blocks are counted, and a speaker that plays no sound."""
    a_microphone_counted_and_a_silent_speaker(stream_builder)


@graph_generator
def a_camera_a_microphone_a_speaker_and_a_second_camera(stream_builder: StreamBuilder) -> None:
    """As `a_microphone_and_a_speaker`, with a camera on its default device, the Mac's own, whose
    frames are counted, and a test pattern shown as the second camera for it to switch to."""
    camera = stream_builder.add(CameraSource, name=CAMERA_NODE_NAME)
    probe = stream_builder.add(CountsTheVideoFramesItReads)
    stream_builder.connect(camera.output("video"), probe.input("video_from_upstream"))
    a_microphone_counted_and_a_silent_speaker(stream_builder)
    pattern = stream_builder.add(TestPatternSource, input_values=TEST_PATTERN_EXTENT)
    second_camera = stream_builder.add(VirtualCameraSink, input_values={"name": SECOND_CAMERA_NAME})
    stream_builder.connect(pattern.output("video"), second_camera.input("video"))


@graph_generator
def a_camera_naming_the_replugged_camera(stream_builder: StreamBuilder) -> None:
    """A camera naming the replugged camera, which is not plugged in, its frames counted."""
    camera = stream_builder.add(
        CameraSource,
        name=CAMERA_NODE_NAME,
        input_values={"device_id": REPLUGGED_CAMERA_DEVICE_ID},
    )
    probe = stream_builder.add(CountsTheVideoFramesItReads)
    stream_builder.connect(camera.output("video"), probe.input("video_from_upstream"))
