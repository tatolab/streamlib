# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`AacEncoder`: its declaration, and a tone through it over real links.

The links are helper-process link endpoints wired directly, the seam a node's setup and frames
see in a real child, so nothing here needs a runtime or a device. `tatolab.runtime` is borrowed
from the runtime unit's lend.
"""

import math
import os
import time
from importlib.metadata import distribution
from typing import Any, Iterator

import numpy
import pytest
from helper_process_link_wiring import wire_one_link
from parent_stream_facts_stand_in import ParentHoldingStreamFacts
from tatolab.aac import AacEncoder
from tatolab.runtime import _engine
from tatolab.runtime._class_node_bound_pins import bind_the_pins_of_a_class_node
from tatolab.runtime._node_function_running import NodeFunctionRunning
from tatolab.runtime._node_interpreter_bootstrap import describe_one_node_class
from tatolab.runtime._node_the_wheel_hosts import (
    link_input_data_reader_of,
    link_output_data_writer_of,
)
from tatolab.sdk import log

pytestmark = pytest.mark.usefixtures("private_iceoryx2_domain_for_this_test_process")

SAMPLE_RATE_HZ = 48_000
SAMPLES_IN_ONE_WINDOW = 1024
FIRST_WINDOW_TIMESTAMP_NS = 5_000_000_000


def window_timestamp_ns(window: int) -> int:
    return FIRST_WINDOW_TIMESTAMP_NS + window * SAMPLES_IN_ONE_WINDOW * 1_000_000_000 // SAMPLE_RATE_HZ


def the_pin_type_of(port: "dict[str, Any]") -> "dict[str, Any]":
    return port["pin_declaration"]["pin_type"]["pin_type"]


def test_the_encoder_takes_windows_of_1024_samples_in_its_sources_channel_count_and_publishes_aac():
    described = describe_one_node_class("tatolab.aac:AacEncoder")
    audio = next(port for port in described["input_ports"] if port["name"] == "audio")
    [encoded_audio] = described["output_ports"]

    assert audio["delivery_profile"] == "ordered"
    assert audio["audio_window"] == {
        "resolved_from": "declaration",
        "sample_rate": SAMPLE_RATE_HZ,
        "channels": "source",
        "dtype": "f32",
        "window_size": SAMPLES_IN_ONE_WINDOW,
        "hop": SAMPLES_IN_ONE_WINDOW,
    }
    assert the_pin_type_of(encoded_audio) == {"type": "encoded_audio", "codecs": ["aac"]}


def test_the_distribution_declares_the_node_for_the_node_catalog():
    [declared] = [
        entry_point
        for entry_point in distribution("tatolab-aac").entry_points
        if entry_point.group == "tatolab.nodes"
    ]

    assert declared.value == "tatolab.aac:AacEncoder"
    assert declared.load() is AacEncoder


class EncoderOnWiredLinks:
    """A source endpoint into `AacEncoder`, and its `encoded_audio` into a sink read here."""

    def __init__(self, request: pytest.FixtureRequest) -> None:
        unique = f"aac{os.getpid()}_{request.node.name}"
        self.parent = ParentHoldingStreamFacts()
        log.install_helper_process_sink(lambda level, message, attrs: None)
        source = _engine.open_node_link_data_access_for_helper_process()
        encoder_links = _engine.open_node_link_data_access_for_helper_process()
        sink = _engine.open_node_link_data_access_for_helper_process()
        wire_one_link(
            source, "audio", encoder_links, "audio", f"{unique}/source", f"{unique}_e/notify"
        )
        wire_one_link(
            encoder_links,
            "encoded_audio",
            sink,
            "encoded_audio",
            f"{unique}/encoder",
            f"{unique}_s/notify",
        )

        def context(links: Any, node_run_id: str) -> Any:
            return _engine.open_runtime_context_full_access_for_helper_process(
                links, "runtime-under-test", node_run_id, self.parent.escalate_request_to_parent
            )

        self.source_context = context(source, "source-under-test")
        self.encoder_context = context(encoder_links, "encoder-under-test")
        self.sink_context = context(sink, "sink-under-test")
        self.encoder: Any = NodeFunctionRunning(
            AacEncoder,
            values_to_build_with={"bitrate_bps": 128_000},
            pins=bind_the_pins_of_a_class_node(
                AacEncoder.members,
                link_data_access=encoder_links,
                inputs=link_input_data_reader_of(self.encoder_context),
                outputs=link_output_data_writer_of(self.encoder_context),
                node_id="encoder-under-test",
            ),
            bind_pins=lambda members: {},
            slot_counts={},
        )
        self.encoder.setup(self.encoder_context)

    def send_a_tone_window(self, window: int, channels: int) -> None:
        instants = (numpy.arange(SAMPLES_IN_ONE_WINDOW) + window * SAMPLES_IN_ONE_WINDOW) / SAMPLE_RATE_HZ
        tone = (0.4 * numpy.sin(2 * math.pi * 440 * instants)).astype(numpy.float32)
        link_output_data_writer_of(self.source_context).write_channels_block(
            "audio",
            numpy.ascontiguousarray(numpy.tile(tone, (channels, 1))),
            start_sample=window * SAMPLES_IN_ONE_WINDOW,
            sample_rate=SAMPLE_RATE_HZ,
            timestamp_ns=window_timestamp_ns(window),
        )
        limited = _engine.limited_access_view_of_runtime_context_for_helper_process(
            self.encoder_context
        )
        deadline = time.monotonic() + 5.0
        while not self.encoder._running.run_frame(lambda: self.encoder._per_frame(limited)):
            assert time.monotonic() < deadline, "the encoder was never built"
            time.sleep(0.005)

    def access_unit_timestamps_ns(self) -> "list[int]":
        timestamps_ns = []
        reader = link_input_data_reader_of(self.sink_context)
        while (message := reader.read_message("encoded_audio", kinds=["packets_unit"])) is not None:
            assert message.starts_group
            assert len(bytes(message.payload.payload)) > 0
            timestamps_ns.append(message.timestamp_ns)
        return timestamps_ns


@pytest.fixture
def encoder_on_wired_links(request: pytest.FixtureRequest) -> "Iterator[EncoderOnWiredLinks]":
    wired = EncoderOnWiredLinks(request)
    yield wired
    wired.encoder.stop(wired.encoder_context)


def test_a_tone_leaves_as_stamped_access_units_after_the_facts_that_decode_them(
    encoder_on_wired_links: EncoderOnWiredLinks,
):
    for window in range(6):
        encoder_on_wired_links.send_a_tone_window(window, channels=2)

    timestamps_ns = encoder_on_wired_links.access_unit_timestamps_ns()
    # The first access unit decodes to the encoder's priming, one window ahead of the sound.
    expected = [window_timestamp_ns(window) for window in range(-1, len(timestamps_ns) - 1)]
    assert len(timestamps_ns) >= 3
    assert timestamps_ns == pytest.approx(expected, abs=1)
    [(port, stream_facts)] = encoder_on_wired_links.parent.stream_facts_stated
    assert port == "encoded_audio"
    assert stream_facts == {
        "family": "packets",
        "rfc6381_codec": "mp4a.40.2",
        "sample_rate": SAMPLE_RATE_HZ,
        "channel_count": 2,
        "codec_configuration_hex": "1190",
    }


def test_a_channel_count_aac_cannot_place_is_refused_once_and_does_not_silence_what_follows(
    encoder_on_wired_links: EncoderOnWiredLinks,
):
    with pytest.raises(ValueError, match="7 channels fit no AAC channel layout"):
        encoder_on_wired_links.send_a_tone_window(0, channels=7)
    encoder_on_wired_links.send_a_tone_window(1, channels=7)
    assert encoder_on_wired_links.access_unit_timestamps_ns() == []

    for window in range(2, 7):
        encoder_on_wired_links.send_a_tone_window(window, channels=1)
    assert encoder_on_wired_links.access_unit_timestamps_ns()
