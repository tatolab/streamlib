# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`PictureSwitcher`: which picture it sends, when, and how far each fade is, with no GPU.

The pixels are proven on a runtime by the integration suite's `test_picture_switcher.py`.
"""

import struct
from typing import Any

import pytest
from recording_gpu import OneFramePin, RecordingGpu, a_picture

from tatolab.compositor import PictureSwitcher, SwitchedPicture
from tatolab.compositor.picture_switcher import (
    A_PICTURE_IS_SILENT_AFTER_NS,
    SILENT_PICTURE_INTERVAL_NS,
    LivePictureChoice,
    PictureHeld,
    PictureSwitching,
)
from tatolab.sdk import FrameProgramRefused, log
from tatolab.sdk._node_declaration import (
    NODE_DECLARATION_EXECUTION_STAMP,
    NODE_DECLARATION_INPUT_PORTS_STAMP,
)

MS = 1_000_000
CANVAS = (32, 16)


@pytest.fixture(autouse=True)
def warnings(monkeypatch: pytest.MonkeyPatch) -> "list[str]":
    """What the switcher warned of, with no runtime to log it."""
    warned: "list[str]" = []
    monkeypatch.setattr(log, "warn", lambda message, **attrs: warned.append(message))
    return warned


class SwitcherUnderTest:
    """A switcher ticked by hand: `send` puts a picture on an input, stamped with its time."""

    def __init__(self, picture_count: int, *, fade_seconds: float = 0.0) -> None:
        self.gpu = RecordingGpu()
        self.kernel: Any = self.gpu.create_compute_kernel("", 8, {"a": 0, "b": 0, "c": 0})
        self.pins = [OneFramePin(None, f"camera-{index}") for index in range(picture_count)]
        self.switching = PictureSwitching()
        self.fade_seconds = fade_seconds
        self.live = 0

    def tick(self, now_ms: int, *sending: int) -> "list[int]":
        """The times, in milliseconds, of what the tick at `now_ms` sent, once each input in
        `sending` was sent a picture."""
        for index in sending:
            self.pins[index].put(a_picture(f"picture-{index}-at-{now_ms}", now_ms * MS))
        written: "list[int]" = []
        self.switching.switch_one_tick(
            self.gpu,  # type: ignore[arg-type]
            self.kernel,
            [SwitchedPicture(picture=pin) for pin in self.pins],  # type: ignore[arg-type]
            live=self.live,
            fade_seconds=self.fade_seconds,
            fit="fill",
            canvas=CANVAS,
            now_ns=now_ms * MS,
            write=lambda frame, timestamp_ns: written.append(timestamp_ns // MS),
        )
        return written

    @property
    def shown(self) -> "tuple[str, str, float]":
        """The live picture and the leaving one the last dispatch read, and the live one's share."""
        dispatch = self.gpu.dispatches[-1]
        share, _ = struct.unpack("<fi", dispatch["push_constants"])
        return (
            dispatch["bindings"]["live_picture"],
            dispatch["bindings"]["leaving_picture"],
            round(share, 3),
        )


def test_the_switcher_declares_its_live_choice_and_runs_on_the_projects_beat():
    ports = {
        port["name"]: port for port in getattr(PictureSwitcher, NODE_DECLARATION_INPUT_PORTS_STAMP)
    }

    assert {name: port["pin_default"] for name, port in ports.items()} == {
        "live": 0,
        "fade_seconds": 0.0,
        "fit": "fill",
        "width": 1920,
        "height": 1080,
    }
    assert getattr(PictureSwitcher, NODE_DECLARATION_EXECUTION_STAMP)["mode"] == "continuous"


def test_only_the_live_pictures_frames_are_sent_each_once_under_its_own_time():
    switcher = SwitcherUnderTest(2)

    assert switcher.tick(0, 0, 1) == [0]
    assert switcher.tick(10, 1) == []
    assert switcher.tick(33, 0) == [33]
    assert switcher.shown == ("picture-0-at-33", "picture-0-at-33", 1.0)


def test_a_cut_shows_the_new_picture_from_its_next_frame():
    switcher = SwitcherUnderTest(2)
    switcher.tick(0, 0, 1)
    switcher.live = 1

    assert switcher.tick(16) == []
    assert switcher.tick(33, 0, 1) == [33]
    assert switcher.shown == ("picture-1-at-33", "picture-1-at-33", 1.0)


def test_a_fade_mixes_both_pictures_as_they_keep_moving():
    switcher = SwitcherUnderTest(2, fade_seconds=0.1)
    switcher.tick(0, 0, 1)
    switcher.live = 1

    switcher.tick(25, 0, 1)
    assert switcher.shown == ("picture-1-at-25", "picture-0-at-25", 0.25)
    switcher.tick(75, 0, 1)
    assert switcher.shown == ("picture-1-at-75", "picture-0-at-75", 0.75)
    switcher.tick(100, 0, 1)
    assert switcher.shown == ("picture-1-at-100", "picture-1-at-100", 1.0)


def test_a_picture_that_has_sent_nothing_goes_live_once_it_does(warnings):
    switcher = SwitcherUnderTest(2)
    switcher.tick(0, 0)
    switcher.live = 1

    assert switcher.tick(33, 0) == [33]
    assert switcher.tick(66, 0) == [66]
    assert switcher.shown[0] == "picture-0-at-66"
    assert len(warnings) == 1 and "picture 1 has sent nothing yet" in warnings[0]
    assert switcher.tick(100, 0, 1) == [100]
    assert switcher.shown[0] == "picture-1-at-100"


def test_a_choice_past_the_last_picture_leaves_the_live_one_showing():
    switcher = SwitcherUnderTest(1)
    switcher.tick(0, 0)
    switcher.live = 7

    assert switcher.tick(33, 0) == [33]


def test_a_still_picture_goes_live_and_is_sent_again_until_another_does():
    switcher = SwitcherUnderTest(2)
    switcher.tick(0, 0, 1)
    for now_ms in range(33, 200, 33):
        switcher.tick(now_ms, 0)
    switcher.live = 1

    sent = [now_ms for now_ms in range(200, 400, 10) if switcher.tick(now_ms, 0)]
    interval_ms = SILENT_PICTURE_INTERVAL_NS // MS
    assert sent[0] <= 198 + interval_ms + 10
    assert all(interval_ms <= b - a <= interval_ms + 10 for a, b in zip(sent, sent[1:]))
    assert switcher.shown[0] == "picture-1-at-0"


def test_a_camera_that_stops_leaves_its_last_picture_showing_and_time_never_runs_back():
    switcher = SwitcherUnderTest(1)
    switcher.tick(0, 0)
    silent_after_ms = A_PICTURE_IS_SILENT_AFTER_NS // MS

    assert switcher.tick(silent_after_ms - 1) == []
    assert switcher.tick(silent_after_ms) == [silent_after_ms]

    # The camera is back, with a picture it took before the last one was sent again.
    switcher.pins[0].put(a_picture("late", (silent_after_ms - 5) * MS))
    assert switcher.tick(silent_after_ms + 10) == []
    assert switcher.tick(silent_after_ms + 30, 0) == [silent_after_ms + 30]


def test_a_picture_running_behind_goes_live_without_a_long_gap_and_catches_up_to_its_own_time():
    switcher = SwitcherUnderTest(2)
    behind_ms = 400
    sent: "list[tuple[int, int]]" = []
    for now_ms in range(0, 2_000, 20):
        switcher.live = int(now_ms >= 1_000)
        switcher.pins[1].put(a_picture(f"behind-{now_ms}", (now_ms - behind_ms) * MS))
        sent += [(now_ms, stamp_ms) for stamp_ms in switcher.tick(now_ms, 0)]

    assert all(b[0] - a[0] <= 100 and b[1] > a[1] for a, b in zip(sent, sent[1:]))
    assert sent[-1] == (1_980, 1_980 - behind_ms)


def test_pixels_go_out_under_the_time_of_the_picture_the_gpu_had_finished():
    switcher = SwitcherUnderTest(1)
    switcher.tick(0, 0)
    still_written = switcher.gpu.still_written_by_the_gpu
    still_written.add("picture-0-at-33")
    assert switcher.tick(33, 0) == []

    still_written.clear()
    still_written.add("picture-0-at-66")
    assert switcher.tick(66, 0) == [33]
    assert switcher.shown[0] == "picture-0-at-33"
    still_written.clear()
    assert switcher.tick(80) == [66]


def test_a_live_picture_the_gpu_still_writes_is_sent_once_it_is_finished():
    switcher = SwitcherUnderTest(1)
    switcher.tick(0, 0)
    switcher.gpu.still_written_by_the_gpu.add("picture-0-at-33")

    assert switcher.tick(33, 0) == []
    switcher.gpu.still_written_by_the_gpu.clear()
    assert switcher.tick(50) == [33]


def test_taking_out_the_live_picture_leaves_it_showing_until_the_next_one_has_sent_something():
    switcher = SwitcherUnderTest(2)
    switcher.tick(0, 0)
    del switcher.pins[0]

    assert switcher.tick(100) == [100]
    assert switcher.shown[0] == "picture-0-at-0"
    switcher.tick(133, 0)
    assert switcher.shown[0] == "picture-0-at-133"
    assert switcher.switching.choice.live is not None
    assert switcher.switching.choice.live.links == ("camera-1",)


def test_pictures_moved_among_the_inputs_go_live_by_where_they_are_now():
    switcher = SwitcherUnderTest(2)
    switcher.tick(0, 0, 1)
    switcher.pins.reverse()

    # The second camera has stopped, and its held picture is now the first.
    switcher.tick(100, 1)
    assert switcher.shown[0] == "picture-1-at-0"


def test_a_camera_unwired_in_place_leaves_its_last_picture_showing():
    switcher = SwitcherUnderTest(2)
    switcher.tick(0, 0, 1)
    switcher.pins[0].links = []

    assert switcher.tick(100, 1) == [100]
    assert switcher.shown[0] == "picture-0-at-0"


def test_a_refused_frame_is_raised_and_the_next_picture_is_sent_by_a_program_declared_again():
    switcher = SwitcherUnderTest(1)
    switcher.tick(0, 0)
    switcher.gpu.refused.add("picture-0-at-33")

    with pytest.raises(FrameProgramRefused):
        switcher.tick(33, 0)
    assert switcher.tick(66, 0) == [66]
    assert len(switcher.gpu.programs["picture-switcher"].declarations) == 2


def test_a_change_back_amid_a_fade_takes_back_what_it_had_done():
    choice, first, second = LivePictureChoice(), PictureHeld(), PictureHeld()
    choice.change_to(first, 0, 0.0)
    choice.change_to(second, 0, 1.0)
    choice.change_to(first, 250 * MS, 1.0)

    assert choice.live is first and choice.leaving is second
    assert choice.live_picture_share(250 * MS) == pytest.approx(0.75)
    assert choice.live_picture_share(500 * MS) == 1.0


@pytest.mark.parametrize("changed_again_at_ms, leaving", [(400, 0), (600, 1)])
def test_a_third_picture_amid_a_fade_fades_from_the_one_that_shows_more(
    changed_again_at_ms, leaving
):
    choice, pictures = LivePictureChoice(), [PictureHeld() for _ in range(3)]
    choice.change_to(pictures[0], 0, 0.0)
    choice.change_to(pictures[1], 0, 1.0)
    choice.change_to(pictures[2], changed_again_at_ms * MS, 1.0)

    assert choice.live is pictures[2] and choice.leaving is pictures[leaving]
    assert choice.live_picture_share(changed_again_at_ms * MS) == 0.0
