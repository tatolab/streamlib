# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The node: its declaration, and takes written from pictures sent over a real link.

The link is a pair of helper-process link endpoints wired directly, the seam the node sees in a
real child, so nothing here needs a runtime or a device. `tatolab.runtime` is borrowed from the
runtime unit's lend.
"""

import os
import re
import struct
import time
from datetime import datetime
from pathlib import Path
from typing import Any, Callable, Iterator

import pytest
from helper_process_link_wiring import wire_one_link
from parent_stream_facts_stand_in import ParentHoldingStreamFacts
from tatolab.mp4 import (
    Mp4TakeWriter,
    TakeNameIsNotAFileName,
    file_stem_of_a_take,
    folder_of_the_takes,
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

pytestmark = pytest.mark.usefixtures("private_iceoryx2_domain_for_this_test_process")

FIXTURES = Path(__file__).parent / "fixtures"
NANOSECONDS_PER_PICTURE = 1_000_000_000 // 30
H264_SEQUENCE_PARAMETER_SET = 7


def h264_pictures() -> "list[tuple[bytes, bool]]":
    """Each access unit of the H.264 fixture, which has one slice a picture, and whether it is a
    keyframe."""
    stream = (FIXTURES / "test_source_90_pictures.h264").read_bytes()
    starts = [match.start() for match in re.finditer(rb"\x00?\x00\x00\x01", stream)]
    pictures: "list[tuple[bytes, bool]]" = []
    unit, keyframe = b"", False
    for start, end in zip(starts, [*starts[1:], len(stream)]):
        nal_unit = stream[start:end]
        nal_unit_type = nal_unit[nal_unit.index(b"\x01") + 1] & 0x1F
        unit += nal_unit
        keyframe = keyframe or nal_unit_type == H264_SEQUENCE_PARAMETER_SET
        if nal_unit_type in (1, 5):
            pictures.append((unit, keyframe))
            unit, keyframe = b"", False
    return pictures


PICTURES = h264_pictures()
KEYFRAMES = [index for index, (_, keyframe) in enumerate(PICTURES) if keyframe]


def top_level_boxes(file: Path) -> "list[str]":
    """The type of each top-level box of `file`."""
    content, at, types = file.read_bytes(), 0, []
    while at < len(content):
        size, box_type = struct.unpack_from(">I4s", content, at)
        if size == 1:
            [size] = struct.unpack_from(">Q", content, at + 8)
        types.append(box_type.decode())
        at += size
    return types


def pictures_indexed_in(file: Path) -> int:
    """How many pictures the full index of a finished take lists."""
    content = file.read_bytes()
    sample_sizes = content.rindex(b"stsz")
    return struct.unpack_from(">I", content, sample_sizes + 12)[0]


class NodeOnAWiredLink:
    """A source endpoint into `Mp4TakeWriter`, run a frame at a time as its helper runs it."""

    def __init__(self, request: pytest.FixtureRequest, folder: Path) -> None:
        unique = f"mp4{os.getpid()}_{abs(hash(request.node.name))}"
        self.folder = folder
        self.parent = ParentHoldingStreamFacts()
        self.parent.stream_facts_by_input_port["encoded_video"] = {
            "family": "packets",
            "rfc6381_codec": "avc1.64001e",
        }
        self.log_records: "list[tuple[str, str]]" = []
        log.install_helper_process_sink(
            lambda level, message, attrs: self.log_records.append((level, message))
        )
        source_links = _engine.open_node_link_data_access_for_helper_process()
        node_links = _engine.open_node_link_data_access_for_helper_process()
        wire_one_link(
            source_links,
            "encoded_video",
            node_links,
            "encoded_video",
            f"{unique}/source",
            f"{unique}/notify",
        )
        self.source_context = self._context(source_links, "source-under-test")
        self.context = self._context(node_links, "writer-under-test")
        self.running = NodeFunctionRunning(
            Mp4TakeWriter,
            values_to_build_with={"folder": str(folder)},
            pins=bind_the_pins_of_a_class_node(
                Mp4TakeWriter.members,
                link_data_access=node_links,
                inputs=link_input_data_reader_of(self.context),
                outputs=link_output_data_writer_of(self.context),
                node_id="Mp4TakeWriter",
            ),
            bind_pins=lambda members: {},
            slot_counts={},
        )
        self.running.setup(self.context)
        self.sent = 0

    def _context(self, links: Any, node_run_id: str) -> Any:
        return _engine.open_runtime_context_full_access_for_helper_process(
            links, "runtime-under-test", node_run_id, self.parent.escalate_request_to_parent
        )

    def frame(self) -> bool:
        frame_ctx = _engine.limited_access_view_of_runtime_context_for_helper_process(self.context)
        return self.running._running.run_frame(lambda: self.running._per_frame(frame_ctx))

    def send(self, pictures: int) -> None:
        """Send the next `pictures` of the fixture, a frame of the node after each."""
        for _ in range(pictures):
            access_unit, keyframe = PICTURES[self.sent]
            link_output_data_writer_of(self.source_context).write(
                "encoded_video",
                access_unit,
                self.sent * NANOSECONDS_PER_PICTURE,
                keyframe,
                kind="packets_unit",
                codec="h264",
            )
            self.sent += 1
            self.frames_until(self.frame)

    def set(self, **values: object) -> None:
        self.running.write_inputs(values)

    def frames_until(self, holds: "Callable[[], object]") -> None:
        deadline = time.monotonic() + 10
        while not holds():
            assert time.monotonic() < deadline, self.log_records
            self.frame()
            time.sleep(0.005)

    def files(self) -> "list[Path]":
        return sorted(self.folder.glob("*.mp4"))

    def finished_files(self) -> "list[Path]":
        """The files whose take has ended, each an ordinary MP4 with its index at the end."""
        return [
            file for file in self.files() if top_level_boxes(file) == ["ftyp", "mdat", "moov"]
        ]


@pytest.fixture
def node_on_a_link(request, tmp_path) -> "Iterator[NodeOnAWiredLink]":
    node_on_a_link = NodeOnAWiredLink(request, tmp_path / "takes")
    yield node_on_a_link
    node_on_a_link.running.stop(node_on_a_link.context)


def test_the_video_pin_takes_h264_and_h265_in_order():
    [encoded_video] = [
        port
        for port in describe_one_node_class("tatolab.mp4:Mp4TakeWriter")["input_ports"]
        if port["name"] == "encoded_video"
    ]

    assert encoded_video["pin_declaration"]["pin_type"]["pin_type"] == {
        "type": "encoded_video",
        "codecs": ["h264", "h265"],
    }
    assert encoded_video["delivery_profile"] == "ordered"


def test_nothing_is_written_until_a_take_is_turned_on(node_on_a_link: NodeOnAWiredLink):
    node_on_a_link.send(5)

    assert not node_on_a_link.folder.exists()


def test_a_take_starts_at_the_keyframe_before_it_was_turned_on_and_is_an_mp4_once_it_ends(
    node_on_a_link: NodeOnAWiredLink,
):
    """Mental-revert: drop the pictures kept since a keyframe, and the take is empty."""
    node_on_a_link.send(KEYFRAMES[1] + 4)
    node_on_a_link.set(write_take=True)
    node_on_a_link.frames_until(node_on_a_link.files)
    node_on_a_link.send(6)
    node_on_a_link.set(write_take=False)
    node_on_a_link.frames_until(node_on_a_link.finished_files)

    [file] = node_on_a_link.files()
    assert pictures_indexed_in(file) == 4 + 6
    assert any(str(file) in message for _, message in node_on_a_link.log_records)


def test_turned_on_again_it_writes_another_file(node_on_a_link: NodeOnAWiredLink):
    node_on_a_link.send(3)
    for files in (1, 2):
        node_on_a_link.set(write_take=True)
        node_on_a_link.frames_until(lambda: len(node_on_a_link.files()) == files)
        node_on_a_link.set(write_take=False)
        node_on_a_link.frames_until(lambda: len(node_on_a_link.finished_files()) == files)


def test_a_take_still_being_written_is_finished_when_the_node_stops(
    node_on_a_link: NodeOnAWiredLink,
):
    node_on_a_link.set(write_take=True)
    node_on_a_link.send(5)
    node_on_a_link.running.stop(node_on_a_link.context)

    [file] = node_on_a_link.finished_files()
    assert pictures_indexed_in(file) == 5


def test_a_link_that_carries_another_codec_is_refused_by_name(node_on_a_link: NodeOnAWiredLink):
    node_on_a_link.parent.stream_facts_by_input_port["encoded_video"]["rfc6381_codec"] = "av01.0"

    with pytest.raises(ValueError, match="carries codec 'av01.0'"):
        node_on_a_link.send(1)


def test_an_empty_folder_is_the_persons_videos_and_a_relative_one_is_in_the_project():
    assert folder_of_the_takes("", "/project").name == "Tatolab"
    assert folder_of_the_takes("", "/project").is_relative_to(Path.home())
    assert folder_of_the_takes("~/clips", "/project") == Path.home() / "clips"
    assert folder_of_the_takes("clips", "/project") == Path("/project/clips")
    assert folder_of_the_takes("/clips", "/project") == Path("/clips")


def test_a_take_is_named_by_its_name_and_when_it_started():
    started_at = datetime(2027, 1, 2, 15, 4, 5)

    assert file_stem_of_a_take(" street ", started_at) == "street 2027-01-02 15.04.05"
    for name in ("", "../street", "a:b"):
        with pytest.raises(TakeNameIsNotAFileName):
            file_stem_of_a_take(name, started_at)
