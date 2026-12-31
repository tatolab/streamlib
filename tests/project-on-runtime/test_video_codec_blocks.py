# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The four hardware video codec modules, node class to decoded frame.

The load tests need no device: `tatolabd` loads the graph and its start is
then refused at the GPU. The graph tests start the engine and need a hardware
encoder and decoder — Vulkan Video on Linux, VideoToolbox on macOS — so
they carry `requires_gpu` like every other graph test here, and
`rig_only_capability`, since the software device has no Vulkan Video.

No camera: the test pattern is the source, at an extent both codecs pad — so
the decoded frames arriving back at the source extent is the conformance
crop, proven from Python for both codecs, and the encoded frames carrying
the padded extent is the other half of the same fact.

The encoded-channel test reads the hardware encoder's output from Python the
way a decoder reads it: each message one bare access unit, a keyframe opening a
group, and the port's stream facts naming the codec string the SPS spells.
"""

import time
from collections.abc import Callable

import pytest

from block_wiring_projects import (
    h264_round_trip,
    h265_round_trip,
)
from conftest import ProjectRunWithNoVulkanDriverOutcome, TatolabdUnderTest
from tatolab.h264 import H264Decoder, H264Encoder
from tatolab.h265 import H265Decoder, H265Encoder
from tatolab.sdk import run_graph_generator
from video_codec_blocks_probes import DECODED_STAMPS_REPORTED, ENCODED_FRAMES_REPORTED
from video_codec_blocks_projects import (
    an_h264_decoder_alone,
    an_h264_encoder_alone,
    an_h264_round_trip_with_probes,
    an_h265_decoder_alone,
    an_h265_encoder_alone,
    an_h265_round_trip_with_probes,
)

READINESS_TIMEOUT_SECONDS = 20.0

# How long the round trip is recorded: a few whole seconds, for the figures told each second.
SECONDS_RECORDED = 3.0

# How much of the decoded stream has to fall inside the encoded probe's own
# report for the cross-check to be about the stream rather than about one
# frame. Both stamp reports run to shutdown and the run outlives both probes'
# completion markers, so the measured overlap is the whole of the shorter
# report — this is the floor under it, not the expectation.
DECODED_STAMPS_TO_CROSS_CHECK = DECODED_STAMPS_REPORTED // 2

# The extent a 320×180 source codes at under both codecs: H.264 pads to the
# 16-sample macroblock and H.265 to the 64-sample CTU, and 192 is the first
# multiple of both above 180. 320 is already a multiple of both.
CODED_EXTENT_OF_THE_320_BY_180_PATTERN = (320, 192)

# Annex-B start codes, as the opening bytes of an access unit. Both lengths
# are legal and which one a driver emits is its own business, so the
# assertion takes either.
ANNEX_B_START_CODES = ([0, 0, 0, 1], [0, 0, 1])

FOUR_CODEC_MARKERS = [H264Encoder, H264Decoder, H265Encoder, H265Decoder]


def node_type_of(codec_node_class: type) -> str:
    """The `<module>:<qualname>` a node class compiles to."""
    return f"{codec_node_class.__module__}:{codec_node_class.__qualname__}"


ONE_CODEC_BLOCK_ALONE_BY_MARKER_CLASS = {
    H264Encoder: an_h264_encoder_alone,
    H264Decoder: an_h264_decoder_alone,
    H265Encoder: an_h265_encoder_alone,
    H265Decoder: an_h265_decoder_alone,
}


# What the catalog entry's codec string opens with: both arms encode H.264 at
# High and H.265 at Main.
CODEC_STRING_PREFIX_BY_CODEC = {"h264": "avc1.64", "h265": "hvc1.1."}

CODEC_ROUND_TRIPS = {
    "h264": {
        "comp": h264_round_trip,
        "probed_project": an_h264_round_trip_with_probes,
        "marker_classes": (H264Encoder, H264Decoder),
        "rendered_types": {
            "H264Encoder": "tatolab.h264.nodes:H264Encoder",
            "H264Decoder": "tatolab.h264.nodes:H264Decoder",
        },
    },
    "h265": {
        "comp": h265_round_trip,
        "probed_project": an_h265_round_trip_with_probes,
        "marker_classes": (H265Encoder, H265Decoder),
        "rendered_types": {
            "H265Encoder": "tatolab.h265.nodes:H265Encoder",
            "H265Decoder": "tatolab.h265.nodes:H265Decoder",
        },
    },
}


# ---- node class semantics (no GPU) -----------------------------------------


@pytest.mark.parametrize("marker_class", FOUR_CODEC_MARKERS)
def test_node_name_defaults_to_the_type_name(
    run_project_on_tatolabd_with_no_vulkan_driver: "Callable[..., ProjectRunWithNoVulkanDriverOutcome]", marker_class
):
    graph = run_graph_generator(ONE_CODEC_BLOCK_ALONE_BY_MARKER_CLASS[marker_class])
    (codec_node,) = [
        node for node in graph["nodes"] if node["type"] == node_type_of(marker_class)
    ]
    assert codec_node["name"] == marker_class.__name__.lower()

    outcome = run_project_on_tatolabd_with_no_vulkan_driver(graph)
    assert outcome.loaded and outcome.loaded_node_count == 1, outcome.tatolab_run_stderr_text


@pytest.mark.parametrize("codec", sorted(CODEC_ROUND_TRIPS))
def test_the_round_trip_wires_without_an_adapter(
    run_project_on_tatolabd_with_no_vulkan_driver: "Callable[..., ProjectRunWithNoVulkanDriverOutcome]", codec
):
    """Pattern into encoder, encoder into decoder — the port names compose as
    published, which is what makes three `comp_builder.add` calls and two
    `comp_builder.connect` calls the whole of a codec round trip. The builder checks no port name, so the proof is
    the engine's load."""
    outcome = run_project_on_tatolabd_with_no_vulkan_driver(CODEC_ROUND_TRIPS[codec]["comp"])
    assert outcome.loaded and outcome.loaded_node_count == 3, outcome.tatolab_run_stderr_text


# ---- the round trip in a real graph (GPU) ----------------------------------


def start_the_codec_round_trip(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]", codec: str
) -> TatolabdUnderTest:
    """The codec's probed round trip started on `tatolabd`, once every node is Running."""
    tatolabd = start_tatolabd_running_project(CODEC_ROUND_TRIPS[codec]["probed_project"])
    tatolabd.local_api_client().await_every_node_running(
        project=tatolabd.await_the_latest_project_loaded(),
        timeout=READINESS_TIMEOUT_SECONDS,
    )
    return tatolabd


def the_codec_nodes_rendered_types(live_graph: dict, codec: str) -> "dict[str, str]":
    """The `type` `graph` renders for the two codec nodes, keyed by the node
    class each was added as."""
    marker_classes = CODEC_ROUND_TRIPS[codec]["marker_classes"]
    compiled_graph = run_graph_generator(CODEC_ROUND_TRIPS[codec]["probed_project"])
    marker_class_name_by_node_name = {
        node["name"]: marker_class.__name__
        for node in compiled_graph["nodes"]
        for marker_class in marker_classes
        if node["type"] == node_type_of(marker_class)
    }
    return {
        marker_class_name_by_node_name[node["name"]]: node["type"]
        for node in live_graph["nodes"]
        if node["name"] in marker_class_name_by_node_name
    }


@pytest.mark.requires_gpu
@pytest.mark.parametrize("codec", sorted(CODEC_ROUND_TRIPS))
@pytest.mark.rig_only_capability(reason="Vulkan Video")
def test_the_codec_round_trip_publishes_decoded_frames_at_the_source_extent(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]", codec
):
    """The whole surface, end to end: module node class → helper process →
    hardware encode and decode in its helper → decoded Image frames read by a Python
    node in its own node interpreter.

    The pattern publishes 320×180, both codecs code it at 320×192, and the
    probe must see 320×180 back — the conformance crop — as an Image frame
    carrying the stream's color. That the stamp is the encoded frame's own rather
    than re-stamped at publication is the sibling test's, which has the
    encoded side's frame-header stamps to compare against."""
    tatolabd = start_the_codec_round_trip(start_tatolabd_running_project, codec)
    # The import path the node class resolved to is what identifies the
    # node, read back off the live graph the run loaded.
    rendered_types = the_codec_nodes_rendered_types(
        tatolabd.local_api_client().graph(tatolabd.await_the_latest_project_loaded()),
        codec,
    )
    decoded_frames = tatolabd.await_marker("DECODED_FRAMES_SEEN")
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    assert isinstance(decoded_frames, list), (
        f"no parseable decoded-frame report:\n{tatolabd.recent_stderr()}"
    )
    first_decoded_message, second_decoded_message = decoded_frames

    assert (first_decoded_message["width"], first_decoded_message["height"]) == (320, 180), (
        "the decoder must publish the conformance-windowed extent, never the "
        "coded picture"
    )
    assert first_decoded_message["surface_id"], "surface_id names the decoder's pooled frame"
    assert first_decoded_message["format"] == "rgba8_unorm"
    assert any(axis is not None for axis in first_decoded_message["color"].values()), (
        "the decoded frame carries the stream's color"
    )
    assert second_decoded_message["timestamp_ns"] > first_decoded_message["timestamp_ns"], (
        "timestamps are the ordering primitive and must advance"
    )

    assert rendered_types == CODEC_ROUND_TRIPS[codec]["rendered_types"]


@pytest.mark.requires_gpu
@pytest.mark.parametrize("codec", sorted(CODEC_ROUND_TRIPS))
@pytest.mark.rig_only_capability(reason="Vulkan Video")
def test_the_encoded_channel_carries_bare_access_units_under_the_ports_stream_facts(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]", codec
):
    """The encoded-domain link, read from Python as a player reads it: every
    message the hardware encoder published is one bare Annex-B access unit
    stamped on the message, a keyframe opens a group, and
    the port's stream facts name the codec string and the coded extent.

    The probe enters the stream at a group start, as every reader of an
    encoded stream must — the first message off a link is not necessarily the
    producer's first.
    """
    tatolabd = start_the_codec_round_trip(start_tatolabd_running_project, codec)
    tatolabd.await_marker("ENCODED_FRAMES_COMPLETE")
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    encoded_frames = tatolabd.marker_payloads("ENCODED_FRAME")
    assert len(encoded_frames) == ENCODED_FRAMES_REPORTED, (
        f"the probe reported {len(encoded_frames)} frames, not "
        f"{ENCODED_FRAMES_REPORTED}; standard error:\n{tatolabd.recent_stderr()}"
    )

    assert encoded_frames[0]["starts_group"], (
        "a reader enters an encoded stream only at a group start, so the first "
        "frame it admits opens one by construction"
    )
    for frame in encoded_frames:
        assert any(
            frame["opening_bytes"][: len(start_code)] == start_code
            for start_code in ANNEX_B_START_CODES
        ), (
            "the payload must be one bare Annex-B access unit, and this "
            f"one opens {frame['opening_bytes']}"
        )
        assert frame["byte_count"] > 0, "an access unit with no bytes decodes to nothing"
        assert frame["lost_since_last_read"] == 0, (
            "a probe keeping up loses nothing on its link"
        )

    assert any(frame["starts_group"] for frame in encoded_frames[1:]), (
        "the window must span a group boundary — the stream asks for a 1-second "
        "keyframe interval at the pattern's 30 fps for exactly this reason"
    )

    stream_facts = encoded_frames[0]["stream_facts"]
    assert stream_facts is not None and stream_facts["family"] == "packets", (
        f"the encoder's port carries Packets stream facts once it has encoded: {stream_facts}"
    )
    assert stream_facts["rfc6381_codec"].startswith(
        CODEC_STRING_PREFIX_BY_CODEC[codec]
    ), f"the facts spell the codec string the SPS carries: {stream_facts}"
    assert (
        stream_facts["coded_width"],
        stream_facts["coded_height"],
    ) == CODED_EXTENT_OF_THE_320_BY_180_PATTERN, (
        "the facts carry the coded extent, before the conformance crop"
    )
    assert "codec_configuration_hex" not in stream_facts, (
        "an absent codec configuration is how a player knows the parameter sets ride inline"
    )


@pytest.mark.requires_gpu
@pytest.mark.parametrize("codec", sorted(CODEC_ROUND_TRIPS))
@pytest.mark.rig_only_capability(reason="Vulkan Video")
def test_each_decoded_frame_carries_the_stamp_of_the_encoded_frame_it_came_from(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]", codec
):
    """The decoder stamps its output with the encoded frame's own timestamp,
    never the moment of publication — proven from Python by reading both
    links of one run.

    A stamp taken at publication would still advance and still look like a
    plausible clock, which is why this compares against the encoded side's
    frame-header stamps rather than asserting monotonicity.
    """
    tatolabd = start_the_codec_round_trip(start_tatolabd_running_project, codec)
    # Both, in whichever order they arrive: the run must not end before each
    # side has produced its own evidence, and neither probe's window bounds
    # the other's.
    tatolabd.await_every_marker("ENCODED_FRAMES_COMPLETE", "DECODED_FRAME_STAMPS_COMPLETE")
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    encoded_stamps = {
        report["timestamp_ns"] for report in tatolabd.marker_payloads("ENCODED_FRAME_STAMP")
    }
    decoded_stamps = [
        report["timestamp_ns"] for report in tatolabd.marker_payloads("DECODED_FRAME_STAMP")
    ]
    assert encoded_stamps, f"the encoded link reported no stamps:\n{tatolabd.recent_stderr()}"

    # Bounded by the encoded probe's own report: the two probes are separate
    # helper processes attaching at their own pace, and a decoded frame from
    # before the encoded probe attached rode a bag nobody wrote down.
    cross_checkable = [
        stamp
        for stamp in decoded_stamps
        if min(encoded_stamps) <= stamp <= max(encoded_stamps)
    ]
    assert len(cross_checkable) >= DECODED_STAMPS_TO_CROSS_CHECK, (
        f"only {len(cross_checkable)} decoded frames fell inside the encoded "
        "probe's report, which is too few to be about the stream; "
        f"standard error:\n{tatolabd.recent_stderr()}"
    )

    for stamp in cross_checkable:
        assert stamp in encoded_stamps, (
            f"the decoded frame is stamped {stamp}, which rode no encoded frame "
            "this run wrote down — either the decoder re-stamped it at "
            "publication, or the encoded probe's own link lost the bag it came on"
        )


@pytest.mark.requires_gpu
@pytest.mark.parametrize("codec", sorted(CODEC_ROUND_TRIPS))
@pytest.mark.rig_only_capability(reason="Vulkan Video")
def test_a_recording_shows_how_long_each_picture_took_to_code_and_how_many_were_lost(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]", codec
):
    """Fail-without-fix: an encoder that falls behind looks like one that is keeping up."""
    tatolabd = start_the_codec_round_trip(start_tatolabd_running_project, codec)
    tatolabd.await_marker("DECODED_FRAMES_SEEN")
    local_api = tatolabd.local_api_client()
    (project,) = local_api.list_open_projects()
    started = local_api.call_tool(
        "start_recording", {"project_id": project["project_id"], "seconds": 30}
    )
    time.sleep(SECONDS_RECORDED)
    local_api.call_tool("stop_recording", {"recording_id": started["recording_id"]})

    def ask(sql: str) -> "list[list[object]]":
        return local_api.call_tool(
            "query_recording",
            {"recording_id": started["recording_id"], "sql": sql, "at_most": 1000},
        )["rows"]

    pictures_by_block = {
        name: (count, shortest_ns)
        for name, count, shortest_ns in ask(
            "select block.name, count(*), min(block.dur) from slice block "
            "join track lane on block.track_id = lane.id "
            "where block.name in ('encode a picture', 'decode a picture', 'convert and send') "
            "group by block.name"
        )
    }
    at_least = int(SECONDS_RECORDED * 30 / 2)
    assert set(pictures_by_block) == {"encode a picture", "decode a picture", "convert and send"}
    for name, (count, shortest_ns) in pictures_by_block.items():
        assert count >= at_least and shortest_ns > 0, (name, pictures_by_block)

    greatest = dict(
        ask(
            "select figure.name, max(counter.value) from counter "
            "join track figure on counter.track_id = figure.id "
            "where figure.name like 'pictures %' or figure.name like 'bytes %' "
            "or figure.name like 'time on the video %' "
            "group by figure.name"
        )
    )
    assert greatest["pictures sent"] >= at_least, greatest
    assert greatest["bytes sent a second"] > 0, greatest
    assert greatest["bytes received a second"] > 0, greatest
    assert greatest["pictures being encoded"] >= 1, greatest
    # Not every driver's video queue writes times; one that does writes them for both.
    print(f"figures of the {codec} round trip: {greatest}")
    on_the_chip = {name: ms for name, ms in greatest.items() if name.startswith("time on")}
    assert all(0 < milliseconds < 1_000 for milliseconds in on_the_chip.values()), on_the_chip
