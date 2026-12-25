# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`RtmpPublisher`: its declaration, and what it hands the live stream over real links.

The connection itself is tested in this wheel's Rust, against an RTMP server on this machine.
"""

import os
import socket
import time
from importlib.metadata import distribution
from typing import Any, Callable, Iterator

import pytest
from helper_process_link_wiring import wire_one_link
from parent_stream_facts_stand_in import ParentHoldingStreamFacts
from tatolab.rtmp import (
    RtmpPublisher,
    ServerUrlNotSet,
    StreamKeyNotSet,
    _rtmp_native,
    aac_configuration_from_upstream_stream_facts,
)
from tatolab.runtime import _engine
from tatolab.runtime._class_node_bound_pins import bind_the_pins_of_a_class_node
from tatolab.runtime._node_function_running import NodeFunctionRunning
from tatolab.runtime._node_interpreter_bootstrap import describe_one_node_class
from tatolab.runtime._node_the_wheel_hosts import (
    link_input_data_reader_of,
    link_output_data_writer_of,
)
from tatolab.sdk import log
from tatolab.sdk.stream_facts import ImageStreamFacts, PacketsStreamFacts

pytestmark = pytest.mark.usefixtures("private_iceoryx2_domain_for_this_test_process")

STREAM_KEY = "stream-12?sign=ab"
AN_ADDRESS = {"server_url": "rtmp://example.invalid/live", "stream_key": STREAM_KEY}
H264_STREAM_FACTS = PacketsStreamFacts(rfc6381_codec="avc3.64001f")
AAC_STREAM_FACTS = PacketsStreamFacts(
    rfc6381_codec="mp4a.40.2",
    sample_rate=48_000,
    channel_count=2,
    codec_configuration_hex="1190",
)
KEYFRAME = b"\x00\x00\x00\x01\x65keyframe"
PICTURE = b"\x00\x00\x00\x01\x41picture"
SOUND = b"\x21sound"


def test_the_publishers_tracks_take_h264_video_and_aac_audio_on_one_pin():
    described = describe_one_node_class("tatolab.rtmp:RtmpPublisher")
    [tracks] = [port for port in described["input_ports"] if port["name"] == "tracks"]

    assert tracks["delivery_profile"] == "ordered"
    assert described["output_ports"] == []
    pin_types = tracks["pin_declaration"]["pin_type"]["pin_types"]
    assert [pin_type["codecs"] for pin_type in pin_types] == [["h264"], ["aac"]]


def test_the_address_takes_a_wire_or_a_value_set_live():
    described = describe_one_node_class("tatolab.rtmp:RtmpPublisher")

    assert {
        port["name"]
        for port in described["input_ports"]
        if port.get("input_mode", {}).get("mode") == "wire_or_value"
    } == {"server_url", "stream_key"}


def test_the_distribution_declares_the_node_for_the_node_catalog():
    [declared] = [
        entry_point
        for entry_point in distribution("tatolab-rtmp").entry_points
        if entry_point.group == "tatolab.nodes"
    ]

    assert declared.value == "tatolab.rtmp:RtmpPublisher"
    assert declared.load() is RtmpPublisher


@pytest.mark.parametrize(
    ("stream_facts", "refusal"),
    [
        (None, "states no codec"),
        (ImageStreamFacts(), "states no codec"),
        (PacketsStreamFacts(rfc6381_codec="opus"), "'opus', and RTMP carries H.264 video and AAC"),
        (PacketsStreamFacts(rfc6381_codec="mp4a.40.2"), "does not state its configuration"),
    ],
)
def test_a_link_rtmp_cannot_carry_is_refused_naming_it(stream_facts, refusal):
    with pytest.raises(ValueError, match=refusal) as refused:
        aac_configuration_from_upstream_stream_facts(stream_facts, "mic/encoded_audio")
    assert "`mic/encoded_audio`" in str(refused.value)


def test_an_address_never_shows_its_stream_key():
    address = _rtmp_native.RtmpIngestAddress(**AN_ADDRESS)

    assert repr(address) == "<RtmpIngestAddress at example.invalid>"


class RecordingLiveStream:
    """A `_rtmp_native.LiveStreamPublisher` stand-in keeping what it was handed."""

    started: "list[RecordingLiveStream]" = []

    def __init__(self, address: Any, *, video: bool, audio: bool) -> None:
        self.host = address.host
        self.tracks = (video, audio)
        self.handed: "list[tuple[str, bytes, int]]" = []
        self.closed = False
        self.media_sent = (0, 0)
        RecordingLiveStream.started.append(self)

    def publish_picture(self, access_unit: bytes, timestamp_ns: int, keyframe: bool) -> None:
        self.handed.append(("keyframe" if keyframe else "picture", access_unit, timestamp_ns))

    def publish_sound(self, access_unit: bytes, timestamp_ns: int, configuration: Any) -> None:
        assert isinstance(configuration, _rtmp_native.AacConfiguration)
        self.handed.append(("sound", access_unit, timestamp_ns))

    not_live_because: "str | None" = None

    def take_notices(self) -> "list[tuple[str, str]]":
        return []

    def close(self) -> None:
        self.closed = True


@pytest.fixture
def recording_live_stream(monkeypatch: pytest.MonkeyPatch) -> "type[RecordingLiveStream]":
    RecordingLiveStream.started = []
    monkeypatch.setattr(_rtmp_native, "LiveStreamPublisher", RecordingLiveStream)
    return RecordingLiveStream


class PublisherWiredToEncoders:
    """An `RtmpPublisher` whose `tracks` one link per encoder port feeds, run as its helper runs
    it."""

    def __init__(
        self,
        request: pytest.FixtureRequest,
        stream_facts_by_encoder_port: "dict[str, PacketsStreamFacts]",
        input_values: "dict[str, Any]",
    ) -> None:
        unique = f"rtmp{os.getpid()}_{request.node.name}"
        self.parent = ParentHoldingStreamFacts()
        encoders = _engine.open_node_link_data_access_for_helper_process()
        publisher_links = _engine.open_node_link_data_access_for_helper_process()
        for encoder_port, stream_facts in stream_facts_by_encoder_port.items():
            wire_one_link(
                encoders,
                encoder_port,
                publisher_links,
                "tracks",
                f"{unique}/{encoder_port}",
                f"{unique}_dest/notify",
                notify_max_notifiers=len(stream_facts_by_encoder_port),
            )
            self.parent.stream_facts_by_inbound_link[f"{unique}/{encoder_port}"] = (
                stream_facts.to_wire()
            )
        self.encoder_context = _engine.open_runtime_context_full_access_for_helper_process(
            encoders, "runtime-under-test", "encoders-under-test"
        )
        self.context = _engine.open_runtime_context_full_access_for_helper_process(
            publisher_links,
            "runtime-under-test",
            "publisher-under-test",
            self.parent.escalate_request_to_parent,
        )
        self.publisher: Any = NodeFunctionRunning(
            RtmpPublisher,
            values_to_build_with=input_values,
            pins=bind_the_pins_of_a_class_node(
                RtmpPublisher.members,
                link_data_access=publisher_links,
                inputs=link_input_data_reader_of(self.context),
                outputs=link_output_data_writer_of(self.context),
                node_id="publisher-under-test",
            ),
            bind_pins=lambda members: {},
            slot_counts={},
        )
        self.publisher.setup(self.context)

    def publish(
        self, encoder_port: str, payload: bytes, timestamp_ns: int = 0, starts_group: bool = True
    ) -> None:
        link_output_data_writer_of(self.encoder_context).write(
            encoder_port, payload, timestamp_ns, starts_group, kind="packets_unit"
        )
        self.run_a_frame()

    def not_ready_because(self) -> "str | None":
        report = _engine.not_ready_report_on_runtime_context(self.context)
        return None if report is None else report[0]

    def run_a_frame(self) -> None:
        limited = _engine.limited_access_view_of_runtime_context_for_helper_process(self.context)
        deadline = time.monotonic() + 5.0
        while not self.publisher._running.run_frame(lambda: self.publisher._per_frame(limited)):
            assert time.monotonic() < deadline, "the live stream was never built"
            time.sleep(0.005)


@pytest.fixture
def wired_publisher(
    request: pytest.FixtureRequest,
) -> "Iterator[Callable[..., PublisherWiredToEncoders]]":
    log.install_helper_process_sink(lambda level, message, attrs: None)
    wired: "list[PublisherWiredToEncoders]" = []

    def wire(
        stream_facts_by_encoder_port: "dict[str, PacketsStreamFacts]", **input_values: str
    ) -> PublisherWiredToEncoders:
        wired.append(
            PublisherWiredToEncoders(
                request, stream_facts_by_encoder_port, {**AN_ADDRESS, **input_values}
            )
        )
        return wired[-1]

    yield wire
    for publisher in wired:
        publisher.publisher.stop(publisher.context)


def test_a_camera_and_a_microphone_become_one_live_stream_with_their_stamps(
    wired_publisher, recording_live_stream
):
    wired = wired_publisher(
        {"encoded_video": H264_STREAM_FACTS, "encoded_audio": AAC_STREAM_FACTS}
    )
    wired.publish("encoded_audio", SOUND, timestamp_ns=1)
    wired.publish("encoded_video", PICTURE, timestamp_ns=2, starts_group=False)
    wired.publish("encoded_video", KEYFRAME, timestamp_ns=3)
    wired.publish("encoded_video", PICTURE, timestamp_ns=4, starts_group=False)

    [live_stream] = recording_live_stream.started
    assert live_stream.host == "example.invalid"
    assert live_stream.tracks == (True, True)
    assert live_stream.handed == [
        ("sound", SOUND, 1),
        ("keyframe", KEYFRAME, 3),
        ("picture", PICTURE, 4),
    ]


def test_one_link_is_a_live_stream_of_its_one_track(wired_publisher, recording_live_stream):
    wired_publisher({"encoded_audio": AAC_STREAM_FACTS}).publish("encoded_audio", SOUND)

    assert [live_stream.tracks for live_stream in recording_live_stream.started] == [(False, True)]


def test_stopping_the_node_ends_the_live_stream(wired_publisher, recording_live_stream):
    wired = wired_publisher({"encoded_video": H264_STREAM_FACTS})
    wired.publish("encoded_video", KEYFRAME)
    wired.publisher.stop(wired.context)

    [live_stream] = recording_live_stream.started
    assert live_stream.closed


def test_two_cameras_into_one_live_stream_are_refused_naming_both(
    wired_publisher, recording_live_stream
):
    wired = wired_publisher({"camera_1": H264_STREAM_FACTS, "camera_2": H264_STREAM_FACTS})
    wired.publish("camera_1", KEYFRAME)
    with pytest.raises(ValueError, match="both carry video") as refused:
        wired.publish("camera_2", KEYFRAME)
    assert "camera_1`" in str(refused.value) and "camera_2`" in str(refused.value)


@pytest.mark.parametrize(
    ("input_values", "refusal"),
    [
        ({"server_url": " "}, ServerUrlNotSet),
        ({"stream_key": ""}, StreamKeyNotSet),
        ({"server_url": "https://example.invalid/live"}, ValueError),
    ],
)
def test_an_address_that_is_not_filled_in_is_refused_by_its_own_kind(input_values, refusal):
    from tatolab.rtmp import _LiveStream

    with pytest.raises(refusal) as refused:
        _LiveStream(**{**AN_ADDRESS, **input_values}, inbound_links=["encoded_video"])
    assert STREAM_KEY not in str(refused.value)


def test_the_node_shows_why_it_is_not_live_until_the_server_takes_the_stream_again(
    wired_publisher, recording_live_stream
):
    wired = wired_publisher({"encoded_video": H264_STREAM_FACTS})
    wired.publish("encoded_video", KEYFRAME)
    assert wired.not_ready_because() is None

    [live_stream] = recording_live_stream.started
    live_stream.not_live_because = "the server refused the stream: expired"
    for _ in range(3):
        wired.run_a_frame()
        assert (
            wired.not_ready_because()
            == "RtmpPublisher is not live: the server refused the stream: expired"
        )

    live_stream.not_live_because = None
    wired.run_a_frame()
    assert wired.not_ready_because() is None


def test_a_server_that_cannot_be_reached_shows_on_the_node_without_the_stream_key(
    wired_publisher,
):
    with socket.create_server(("127.0.0.1", 0)) as taken:
        port_nothing_listens_on = taken.getsockname()[1]
    wired = wired_publisher(
        {"encoded_audio": AAC_STREAM_FACTS},
        server_url=f"rtmp://127.0.0.1:{port_nothing_listens_on}/live",
    )
    wired.publish("encoded_audio", SOUND)

    deadline = time.monotonic() + 10.0
    while (shown := wired.not_ready_because()) is None:
        assert time.monotonic() < deadline, "the node never showed the failure"
        wired.run_a_frame()
        time.sleep(0.01)
    assert "could not be reached" in shown
    assert "stream-12" not in shown
