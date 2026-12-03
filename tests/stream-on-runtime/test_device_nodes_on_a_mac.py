# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""On a Mac, a running Camera Source, Microphone Source and Speaker Sink each switch to another
real device through `transact`, and no other node of their stream restarts; and a camera node that
failed because its camera was unplugged runs once it is plugged in again.

Attended: these open the Mac's own camera and real audio devices, so they run from an application
allowed the camera and the microphone (Terminal, say). They never open a camera or a microphone
an iPhone carries over by Continuity, which would take over the person's phone. Nothing is
played: the speaker is wired to nothing. The default-input test moves the Mac's default input and
puts it back. The camera switched to and the camera plugged in are ones Tato Studio Camera adds
for the suite, so those tests need the camera extension allowed.
"""

from __future__ import annotations

import re
import sys
from collections.abc import Callable, Iterator
from pathlib import Path
from typing import Any

import pytest

from conftest import TatolabdUnderTest
from device_nodes_on_a_mac_probes import AUDIO_BLOCKS_READ_MARKER, VIDEO_FRAMES_READ_MARKER
from device_nodes_on_a_mac_streams import (
    CAMERA_NODE_NAME,
    MICROPHONE_NODE_NAME,
    SPEAKER_NODE_NAME,
    REPLUGGED_CAMERA_DEVICE_ID,
    REPLUGGED_CAMERA_NAME,
    SECOND_CAMERA_DEVICE_ID,
    TEST_PATTERN_EXTENT,
    a_camera_a_microphone_a_speaker_and_a_second_camera,
    a_camera_naming_the_replugged_camera,
    a_microphone_and_a_speaker,
)

if sys.platform == "darwin":
    sys.path.insert(
        0,
        str(
            Path(__file__).resolve().parents[2]
            / "runtime"
            / "streamlib-engine"
            / "tests"
            / "fixtures"
        ),
    )
    import coreaudio_hal_devices

pytestmark = pytest.mark.skipif(
    sys.platform != "darwin", reason="the Mac's AVFoundation and CoreAudio device paths"
)

EVERY_NODE_RUNNING_TIMEOUT_SECONDS = 30.0
DEVICE_OPENED_TIMEOUT_SECONDS = 15.0
#: How long a probe has to report more frames read: several of its reports.
FRAMES_ARRIVING_TIMEOUT_SECONDS = 5.0
FRAMES_READ_MARKER_BY_NODE_NAME = {
    CAMERA_NODE_NAME: VIDEO_FRAMES_READ_MARKER,
    MICROPHONE_NODE_NAME: AUDIO_BLOCKS_READ_MARKER,
}

#: The line each node's Python logs as it opens its device, ahead of the device it names.
DEVICE_OPENED_LINE_BY_NODE_NAME = {
    CAMERA_NODE_NAME: "CameraSource: ",
    MICROPHONE_NODE_NAME: "MicrophoneSource: capture stream opened on ",
    SPEAKER_NODE_NAME: "SpeakerSink: playback stream opened on ",
}
CAMERA_OPENED = re.compile(r"CameraSource: .* \((?P<device>[^()]+)\) opened in ")
CAMERA_ACCESS_DENIED = "Camera access is denied"
#: The Core Audio transport of a microphone carried from an iPhone by Continuity.
TRANSPORT_TYPE_CONTINUITY_WIRELESS = "ccwl"
#: Past the runtime's longest doubling wait between two opens of a missing device.
REPLUGGED_CAMERA_OPENED_TIMEOUT_SECONDS = 45.0
HELPER_PROCESS_STARTED = re.compile(
    r"\[(?P<node>[^\]]+)\] helper process started: pid=(?P<pid>\d+)"
)


def the_devices_each_node_opened(stderr_text: str) -> "dict[str, list[str]]":
    """Each device node's opened devices, in the order it opened them."""
    opened: "dict[str, list[str]]" = {name: [] for name in DEVICE_OPENED_LINE_BY_NODE_NAME}
    for line in stderr_text.splitlines():
        camera = CAMERA_OPENED.search(line)
        if camera is not None:
            opened[CAMERA_NODE_NAME].append(camera.group("device"))
            continue
        for node_name in (MICROPHONE_NODE_NAME, SPEAKER_NODE_NAME):
            prefix = DEVICE_OPENED_LINE_BY_NODE_NAME[node_name]
            if prefix in line:
                opened[node_name].append(line.split(prefix, 1)[1].split(" at ", 1)[0])
    return opened


def the_helper_processes_each_node_started(stderr_text: str) -> "dict[str, list[int]]":
    started: "dict[str, list[int]]" = {}
    for match in HELPER_PROCESS_STARTED.finditer(stderr_text):
        started.setdefault(match.group("node"), []).append(int(match.group("pid")))
    return started


class DeviceStreamOnAMac:
    """One running stream of device nodes, and what switching one of them does."""

    def __init__(self, tatolabd: TatolabdUnderTest) -> None:
        self.tatolabd = tatolabd
        self.stream_id = tatolabd.await_the_latest_stream_loaded()
        self.local_api = tatolabd.local_api_client()
        graph = self.local_api.await_every_node_running(
            stream=self.stream_id, timeout=EVERY_NODE_RUNNING_TIMEOUT_SECONDS
        )
        self.node_id_by_name = {node["name"]: node["id"] for node in graph["nodes"]}
        self.device_node_names = [
            name for name in DEVICE_OPENED_LINE_BY_NODE_NAME if name in self.node_id_by_name
        ]
        for node_name in self.device_node_names:
            self.await_opened(node_name, occurrence=1)
        self.opened_at_the_start = the_devices_each_node_opened(tatolabd.stderr_text)
        self.helpers_at_the_start = the_helper_processes_each_node_started(tatolabd.stderr_text)

    def await_opened(self, node_name: str, *, occurrence: int) -> str:
        line = self.tatolabd.await_stderr_containing(
            DEVICE_OPENED_LINE_BY_NODE_NAME[node_name],
            occurrence=occurrence,
            timeout=DEVICE_OPENED_TIMEOUT_SECONDS,
        )
        assert CAMERA_ACCESS_DENIED not in self.tatolabd.stderr_text, (
            "the camera is not allowed for the application that launched this suite: run it "
            "from Terminal, or another application allowed the camera"
        )
        return line

    def switch(self, node_name: str, device_id: "str | None") -> None:
        self.local_api.call_tool(
            "transact",
            {
                "operations": [
                    {
                        "operation": "set_node_input_value",
                        "stream": self.stream_id,
                        "node": self.node_id_by_name[node_name],
                        "input": "device_id",
                        "value": device_id,
                    }
                ]
            },
        )

    def assert_frames_reach_the_next_node(self, node_name: str) -> None:
        """Wait for the probe counting `node_name`'s frames to report twice more than it had: once
        could still be frames the device switched from left queued on the link."""
        marker = FRAMES_READ_MARKER_BY_NODE_NAME[node_name]
        reported = self.tatolabd.stderr_text.count(marker)
        self.tatolabd.await_stderr_containing(
            marker, occurrence=reported + 2, timeout=FRAMES_ARRIVING_TIMEOUT_SECONDS
        )

    def assert_healthy_with_no_node_restarted_but(self, switched_node_name: str) -> None:
        """Every node runs in the one helper process it started in, has opened its device only
        at the start but the switched node, and the stream is healthy."""
        (listed,) = [
            listed for listed in self.local_api.list_streams() if listed["stream"] == self.stream_id
        ]
        assert listed["condition"]["health"] == "healthy", listed["condition"]
        assert listed["condition"]["diagnostics"] == [], listed["condition"]
        for node in self.local_api.graph(stream=self.stream_id)["nodes"]:
            components = node["components"]
            assert components["state"] == "Running", (node["name"], components)
            assert components["helper_process_restarts"]["restart_count"] == 0, (
                node["name"],
                components["helper_process_restarts"],
            )
        assert (
            the_helper_processes_each_node_started(self.tatolabd.stderr_text)
            == self.helpers_at_the_start
        ), f"a node's helper process started again:\n{self.tatolabd.recent_stderr()}"
        opened = the_devices_each_node_opened(self.tatolabd.stderr_text)
        for node_name in self.device_node_names:
            if node_name != switched_node_name:
                assert opened[node_name] == self.opened_at_the_start[node_name], (
                    f"{node_name} opened its device again when {switched_node_name} switched: "
                    f"{opened}"
                )


@pytest.fixture
def start_a_device_stream_on_a_mac(
    start_tatolabd_running_stream: "Callable[..., TatolabdUnderTest]",
) -> "Iterator[Callable[[Any], DeviceStreamOnAMac]]":
    started: "list[DeviceStreamOnAMac]" = []

    def start(stream_function: Any) -> DeviceStreamOnAMac:
        # Every such stream holds a microphone left unnamed, which opens the default input as the
        # stream starts: skip before, never after, an iPhone's microphone is opened.
        the_default_input_unless_an_iphone_carries_it()
        started.append(DeviceStreamOnAMac(start_tatolabd_running_stream(stream_function)))
        return started[-1]

    yield start
    for device_stream in started:
        device_stream.tatolabd.interrupt()
        device_stream.tatolabd.await_clean_exit()


def another_device_than(devices: "list[str]", opened: str, what: str) -> str:
    others = [device for device in devices if device != opened]
    if not others:
        pytest.skip(f"this Mac has one {what}, so there is no other to switch to")
    return others[0]


def carried_from_an_iphone(uid: str) -> bool:
    device = coreaudio_hal_devices.device_with_uid(uid)
    return device is not None and device.transport_type == TRANSPORT_TYPE_CONTINUITY_WIRELESS


def the_microphones(device_stream: DeviceStreamOnAMac) -> "list[str]":
    """The microphones the runtime lists, the Mac's own first, and never one an iPhone carries
    over by Continuity."""
    listed = device_stream.local_api.call_tool("list_audio_capture_devices", {})
    microphones = [
        device["id"]
        for device in listed["devices"]
        if device["kind"] == "input" and not carried_from_an_iphone(device["id"])
    ]

    def built_in_first(uid: str) -> bool:
        device = coreaudio_hal_devices.device_with_uid(uid)
        return (
            device is None or device.transport_type != coreaudio_hal_devices.TRANSPORT_TYPE_BUILT_IN
        )

    return sorted(microphones, key=built_in_first)


def the_default_input_unless_an_iphone_carries_it() -> "coreaudio_hal_devices.CoreAudioDevice":
    """The Mac's default input, which a microphone left unnamed opens."""
    default = coreaudio_hal_devices.default_input_device()
    assert default is not None, "this Mac has no default input"
    if default.transport_type == TRANSPORT_TYPE_CONTINUITY_WIRELESS:
        pytest.skip(
            "the Mac's default input is an iPhone's microphone, which the suite never opens"
        )
    return default


def the_speakers() -> "list[coreaudio_hal_devices.CoreAudioDevice]":
    return [
        device for device in coreaudio_hal_devices.attached_devices() if device.output_channels > 0
    ]


@pytest.mark.requires_gpu
@pytest.mark.rig_only_capability(reason="a camera")
def test_a_running_camera_switched_to_another_camera_restarts_no_other_node(
    start_a_device_stream_on_a_mac: "Callable[[Any], DeviceStreamOnAMac]",
):
    """The camera starts on the Mac's own camera and switches to one Tato Studio Camera adds for
    the suite.

    Mental-revert: a switch that rebuilds the node or its stream starts a helper process again
    and reopens the microphone and the speaker; one that leaves the old capture open publishes
    from two cameras, which the capture's own takeover refuses."""
    device_stream = start_a_device_stream_on_a_mac(
        a_camera_a_microphone_a_speaker_and_a_second_camera
    )
    (first,) = device_stream.opened_at_the_start[CAMERA_NODE_NAME]
    assert first != SECOND_CAMERA_DEVICE_ID, "the camera opened the suite's own camera first"
    device_stream.assert_frames_reach_the_next_node(CAMERA_NODE_NAME)
    device_stream.tatolabd.await_stderr_containing("VirtualCameraSink: camera created")

    device_stream.switch(CAMERA_NODE_NAME, SECOND_CAMERA_DEVICE_ID)
    device_stream.await_opened(CAMERA_NODE_NAME, occurrence=2)

    assert the_devices_each_node_opened(device_stream.tatolabd.stderr_text)[CAMERA_NODE_NAME] == [
        first,
        SECOND_CAMERA_DEVICE_ID,
    ]
    device_stream.assert_frames_reach_the_next_node(CAMERA_NODE_NAME)
    device_stream.assert_healthy_with_no_node_restarted_but(CAMERA_NODE_NAME)


@pytest.mark.requires_gpu
@pytest.mark.rig_only_capability(reason="an audio device")
def test_a_running_microphone_switched_to_another_microphone_restarts_no_other_node(
    start_a_device_stream_on_a_mac: "Callable[[Any], DeviceStreamOnAMac]",
):
    """Mental-revert: a switch that rebuilds the node or its stream starts a helper process again
    and reopens the speaker; one that never closes the old capture leaves the node on it."""
    device_stream = start_a_device_stream_on_a_mac(a_microphone_and_a_speaker)
    device_stream.assert_frames_reach_the_next_node(MICROPHONE_NODE_NAME)
    default = the_default_input_unless_an_iphone_carries_it()
    other = another_device_than(the_microphones(device_stream), default.uid, "microphone")

    device_stream.switch(MICROPHONE_NODE_NAME, other)
    device_stream.await_opened(MICROPHONE_NODE_NAME, occurrence=2)

    assert the_devices_each_node_opened(device_stream.tatolabd.stderr_text)[
        MICROPHONE_NODE_NAME
    ] == ["<default>", other]
    device_stream.assert_frames_reach_the_next_node(MICROPHONE_NODE_NAME)
    device_stream.assert_healthy_with_no_node_restarted_but(MICROPHONE_NODE_NAME)


@pytest.mark.requires_gpu
@pytest.mark.rig_only_capability(reason="an audio device")
def test_a_running_speaker_switched_to_another_output_restarts_no_other_node(
    start_a_device_stream_on_a_mac: "Callable[[Any], DeviceStreamOnAMac]",
):
    """Mental-revert: a switch that rebuilds the node or its stream starts a helper process again
    and reopens the microphone."""
    device_stream = start_a_device_stream_on_a_mac(a_microphone_and_a_speaker)
    default = coreaudio_hal_devices.default_output_device()
    assert default is not None, "this Mac has no default output"
    other = another_device_than(
        [device.uid for device in the_speakers()], default.uid, "audio output"
    )

    device_stream.switch(SPEAKER_NODE_NAME, other)
    device_stream.await_opened(SPEAKER_NODE_NAME, occurrence=2)

    assert the_devices_each_node_opened(device_stream.tatolabd.stderr_text)[SPEAKER_NODE_NAME] == [
        "<default>",
        other,
    ]
    device_stream.assert_healthy_with_no_node_restarted_but(SPEAKER_NODE_NAME)


@pytest.mark.requires_gpu
@pytest.mark.rig_only_capability(reason="an audio device")
def test_the_default_input_moving_across_a_microphone_switch_fails_no_node(
    start_a_device_stream_on_a_mac: "Callable[[Any], DeviceStreamOnAMac]",
):
    """A microphone left unnamed follows the Mac's default input, and one named stays on its
    device. Moving the default while the node switches from one to the other fails nothing.

    Mental-revert: a capture that took the default's move for its device going away ends, and the
    node stops publishing."""
    device_stream = start_a_device_stream_on_a_mac(a_microphone_and_a_speaker)
    default = the_default_input_unless_an_iphone_carries_it()
    microphones = the_microphones(device_stream)
    others = [uid for uid in microphones if uid != default.uid]
    if len(others) < 2:
        pytest.skip("this Mac has fewer than three microphones to move the default and switch")
    named, moved_to = others[0], coreaudio_hal_devices.device_with_uid(others[1])
    assert moved_to is not None, others[1]

    try:
        coreaudio_hal_devices.make_the_default_input_device(moved_to)
        device_stream.assert_frames_reach_the_next_node(MICROPHONE_NODE_NAME)
        device_stream.switch(MICROPHONE_NODE_NAME, named)
        coreaudio_hal_devices.make_the_default_input_device(default)
        device_stream.await_opened(MICROPHONE_NODE_NAME, occurrence=2)
        device_stream.assert_frames_reach_the_next_node(MICROPHONE_NODE_NAME)
        device_stream.switch(MICROPHONE_NODE_NAME, None)
        coreaudio_hal_devices.make_the_default_input_device(moved_to)
        device_stream.await_opened(MICROPHONE_NODE_NAME, occurrence=3)
        device_stream.assert_frames_reach_the_next_node(MICROPHONE_NODE_NAME)
    finally:
        coreaudio_hal_devices.make_the_default_input_device(default)

    device_stream.assert_frames_reach_the_next_node(MICROPHONE_NODE_NAME)
    device_stream.assert_healthy_with_no_node_restarted_but(MICROPHONE_NODE_NAME)


def plug_the_replugged_camera_in(local_api: Any, stream_id: str) -> None:
    """Add a test pattern feeding a `VirtualCameraSink` named for the replugged camera to the
    running stream, so Tato Studio Camera adds that camera, as a USB camera plugged in."""
    local_api.call_tool(
        "transact",
        {
            "mode": "live",
            "operations": [
                {
                    "operation": "add_node",
                    "stream": stream_id,
                    "type": "tatolab.testpattern:TestPatternSource",
                    "name": "pattern",
                    "as": "pattern",
                },
                *(
                    {
                        "operation": "set_node_input_value",
                        "stream": stream_id,
                        "node": "pattern",
                        "input": input_name,
                        "value": value,
                    }
                    for input_name, value in TEST_PATTERN_EXTENT.items()
                ),
                {
                    "operation": "add_node",
                    "stream": stream_id,
                    "type": "tatolab.virtualcamera:VirtualCameraSink",
                    "name": "replugged_camera",
                    "as": "replugged_camera",
                },
                {
                    "operation": "set_node_input_value",
                    "stream": stream_id,
                    "node": "replugged_camera",
                    "input": "name",
                    "value": REPLUGGED_CAMERA_NAME,
                },
                {
                    "operation": "connect",
                    "stream": stream_id,
                    "source": {"node": "pattern", "port": "video"},
                    "target": {"node": "replugged_camera", "port": "video"},
                },
            ],
        },
    )


@pytest.mark.requires_gpu
@pytest.mark.rig_only_capability(reason="a camera")
def test_a_camera_node_that_failed_with_its_camera_unplugged_runs_once_it_is_plugged_in(
    start_tatolabd_running_stream: "Callable[..., TatolabdUnderTest]",
):
    """The camera is a Tato Studio Camera one that exists only while a `VirtualCameraSink` named
    for it runs, so plugging it in is adding that sink to the stream.

    Mental-revert: a camera node whose helper never serves its main run loop never sees a camera
    that appears after its first look, and stays missing; one the runtime never opens again stays
    failed."""
    tatolabd = start_tatolabd_running_stream(a_camera_naming_the_replugged_camera)
    stream_id = tatolabd.await_the_latest_stream_loaded()
    local_api = tatolabd.local_api_client()
    listed = local_api.call_tool("list_video_capture_devices", {})
    assert REPLUGGED_CAMERA_DEVICE_ID not in [device["id"] for device in listed["devices"]], (
        f"{REPLUGGED_CAMERA_NAME} is already plugged in: {listed}"
    )
    missing = local_api.await_the_diagnostic_of_a_node(
        stream=stream_id,
        node_name=CAMERA_NODE_NAME,
        kind="device_missing",
        timeout=EVERY_NODE_RUNNING_TIMEOUT_SECONDS,
    )
    assert REPLUGGED_CAMERA_DEVICE_ID in missing["words"], missing
    assert missing["recovery"] == "wait_while_the_runtime_retries", missing

    plug_the_replugged_camera_in(local_api, stream_id)
    tatolabd.await_stderr_containing("VirtualCameraSink: camera created")
    opened = tatolabd.await_stderr_containing(
        DEVICE_OPENED_LINE_BY_NODE_NAME[CAMERA_NODE_NAME],
        timeout=REPLUGGED_CAMERA_OPENED_TIMEOUT_SECONDS,
    )

    assert f"({REPLUGGED_CAMERA_DEVICE_ID}) opened in " in opened, opened
    assert CAMERA_ACCESS_DENIED not in tatolabd.stderr_text, (
        "the camera is not allowed for the application that launched this suite: run it "
        "from Terminal, or another application allowed the camera"
    )
    tatolabd.await_stderr_containing(
        VIDEO_FRAMES_READ_MARKER, timeout=FRAMES_ARRIVING_TIMEOUT_SECONDS
    )
    graph = local_api.await_every_node_running(
        stream=stream_id, timeout=EVERY_NODE_RUNNING_TIMEOUT_SECONDS
    )
    (listed_stream,) = [
        listed for listed in local_api.list_streams() if listed["stream"] == stream_id
    ]
    assert listed_stream["condition"]["diagnostics"] == [], listed_stream["condition"]
    (camera,) = [node for node in graph["nodes"] if node["name"] == CAMERA_NODE_NAME]
    assert camera["components"]["helper_process_restarts"]["restart_count"] == 0, camera
    tatolabd.interrupt()
    tatolabd.await_clean_exit()
