# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`NdiVideoSink` against a stand-in for NDI's library and for the GPU.

The pictures are proven on a runtime by the integration suite's
`tests/project-on-runtime/test_ndi_video_sink.py`.
"""

import contextlib
import ctypes
import gc
import random
import weakref
from types import SimpleNamespace
from typing import Any

import pytest
from tatolab.sdk import ColorInfo, DeviceRefused
from tatolab.sdk._node_declaration import (
    NODE_DECLARATION_INPUT_PORTS_STAMP,
    NODE_DECLARATION_OUTPUT_PORTS_STAMP,
)

import tatolab.networkvideo as networkvideo
from tatolab.networkvideo import NdiVideoSending, NdiVideoSink, source_name_for
from tatolab.networkvideo.declared_frame_rate import DeclaredFrameRate, frame_rate_stated_for
from tatolab.networkvideo.ndi_runtime_library import (
    FOUR_CHARACTER_CODE_UYVY,
    NdiSenderSettings,
    NdiSource,
    NdiVideoFrame,
    open_ndi_library,
    places_the_ndi_library_may_be,
)
from tatolab.networkvideo.uyvy_picture import color_metadata_of


class StandInNdiLibrary:
    """Records what the sending half of NDI's library is asked, in order."""

    def __init__(self) -> None:
        self.receivers = 1
        self.calls: "list[object]" = []
        self._source = NdiSource(ndi_name=b"MACHINE (Program)")

    def NDIlib_send_create(self, settings):
        self.calls.append(("create", settings._obj.ndi_name, settings._obj.clock_video))
        return 7

    def NDIlib_send_get_source_name(self, instance):
        return ctypes.pointer(self._source)

    def NDIlib_send_get_no_connections(self, instance, timeout_ms):
        return self.receivers

    def NDIlib_send_send_video_async_v2(self, instance, picture):
        self.calls.append("sync" if picture is None else picture._obj)

    def NDIlib_send_destroy(self, instance):
        self.calls.append("destroy")

    def pictures(self) -> "list[NdiVideoFrame]":
        return [call for call in self.calls if isinstance(call, NdiVideoFrame)]


class StandInSurface:
    def __init__(self, calls, address, width) -> None:
        self._calls = calls
        self.address = address
        self.bytes_per_row = width * 4
        self.is_locked = False

    @property
    def base_address(self):
        return self.address if self.is_locked else None

    def lock(self, read_only):
        assert read_only and not self.is_locked
        self.is_locked = True

    def unlock(self):
        self.is_locked = False

    def close(self):
        self._calls.append(("surface closed", self.address))


class StandInGpu:
    """Hands out surfaces and refuses a dispatch writing one NDI may still read."""

    def __init__(self, calls) -> None:
        self._calls = calls
        self._addresses = iter(range(0x1000, 0x100000, 0x1000))

    def acquire_texture(self, width, height, format, usage, stays_in_the_node):
        return StandInSurface(self._calls, next(self._addresses), width)

    @contextlib.contextmanager
    def pass_list(self):
        def dispatch(kernel, bindings, workgroups, name):
            assert not bindings["uyvy_pairs"].is_locked, "the GPU writes a picture NDI still reads"

        yield SimpleNamespace(dispatch=dispatch)


@pytest.fixture
def library(monkeypatch):
    library = StandInNdiLibrary()
    monkeypatch.setattr(networkvideo, "open_ndi_library", lambda: library)
    monkeypatch.setattr(
        networkvideo,
        "performance",
        SimpleNamespace(report_value=lambda name, value: library.__dict__.update({name: value})),
    )
    monkeypatch.setattr(networkvideo, "log", SimpleNamespace(info=lambda *_, **__: None))
    return library


def a_frame(width=1920, height=1080, timestamp_ns=0, color=ColorInfo()) -> Any:
    return SimpleNamespace(
        surface_id="frame#1", width=width, height=height, timestamp_ns=timestamp_ns, color=color
    )


def test_the_declaration_is_one_8_bit_picture_in_and_nothing_out():
    ports = {port["name"]: port for port in getattr(NdiVideoSink, NODE_DECLARATION_INPUT_PORTS_STAMP)}

    assert ports["video"]["delivery_profile"] == "newest"
    assert ports["video"]["pin_declaration"]["pin_type"]["pin_type"] == {
        "type": "texture",
        "pixel_formats": ["rgba8_unorm", "bgra8_unorm"],
    }
    assert getattr(NdiVideoSink, NODE_DECLARATION_OUTPUT_PORTS_STAMP) == []


def test_the_structures_are_laid_out_as_ndis_c_interface_lays_them_out():
    assert ctypes.sizeof(NdiSenderSettings) == 24
    assert ctypes.sizeof(NdiVideoFrame) == 72
    assert {field[0]: getattr(NdiVideoFrame, field[0]).offset for field in NdiVideoFrame._fields_} == {
        "width": 0,
        "height": 4,
        "four_character_code": 8,
        "frame_rate_numerator": 12,
        "frame_rate_denominator": 16,
        "picture_aspect_ratio": 20,
        "frame_format": 24,
        "timecode": 32,
        "rows": 40,
        "bytes_per_row": 48,
        "metadata": 56,
        "timestamp": 64,
    }
    assert FOUR_CHARACTER_CODE_UYVY == 0x59565955


def test_a_machine_without_ndi_refuses_as_a_missing_device_saying_where_to_get_it():
    with pytest.raises(DeviceRefused) as refusal:
        open_ndi_library(["/nowhere/libndi.so.6"])

    assert refusal.value.why == "missing"
    assert "https://ndi.video" in refusal.value.words


def test_the_library_is_looked_for_where_ndis_installer_says_first():
    assert places_the_ndi_library_may_be("linux", {"NDI_RUNTIME_DIR_V6": "/opt/ndi"}) == [
        "/opt/ndi/libndi.so.6",
        "/opt/ndi/libndi.so.5",
        "libndi.so.6",
        "libndi.so.5",
    ]
    assert places_the_ndi_library_may_be("darwin", {}) == [
        "/usr/local/lib/libndi.dylib",
        "libndi.dylib",
    ]


def test_this_processs_library_directory_comes_before_the_machines():
    machine = {"NDI_RUNTIME_DIR_V6": "/machine"}
    assert places_the_ndi_library_may_be("linux", {"NDI_RUNTIME_DIR_V6": "/mine"}, machine)[:3] == [
        "/mine/libndi.so.6",
        "/mine/libndi.so.5",
        "/machine/libndi.so.6",
    ]


def test_an_unnamed_source_is_named_for_tato_studio_the_project_and_the_node():
    assert source_name_for("  ", "/projects/neon-street", "ndi") == "Tato Studio neon-street ndi"
    assert source_name_for("Program", "/projects/neon-street", "ndi") == "Program"


def test_pictures_alternate_between_two_surfaces_and_outlive_what_ndi_reads(library):
    sending = NdiVideoSending("Program")
    gpu = StandInGpu(library.calls)
    for _ in range(4):
        sending.send(gpu, None, a_frame())  # type: ignore[arg-type]

    first, second, third, fourth = library.pictures()
    assert (first.width, first.height, first.bytes_per_row) == (1920, 1080, 3840)
    assert first.rows == third.rows != second.rows == fourth.rows

    sending.close()
    assert library.calls[-4:-2] == ["sync", "destroy"]
    assert all(call[0] == "surface closed" for call in library.calls[-2:])


def test_a_new_extent_waits_for_ndi_before_releasing_the_old_pictures(library):
    sending = NdiVideoSending("Program")
    gpu = StandInGpu(library.calls)
    sending.send(gpu, None, a_frame())  # type: ignore[arg-type]
    sending.send(gpu, None, a_frame(641, 360))  # type: ignore[arg-type]

    after_the_first = library.calls[library.calls.index(library.pictures()[0]) + 1 :]
    assert after_the_first[0] == "sync"
    assert (library.pictures()[1].width, library.pictures()[1].height) == (640, 360)


def test_the_frame_ndi_reads_is_held_until_ndi_lets_go_of_it(library):
    sending = NdiVideoSending("Program")
    sending.send(StandInGpu(library.calls), None, a_frame())  # type: ignore[arg-type]
    held = weakref.ref(library.calls.pop())

    gc.collect()
    assert held() is not None
    sending.close()
    gc.collect()
    assert held() is None


def test_nothing_is_converted_while_nobody_receives(library):
    library.receivers = 0
    sending = NdiVideoSending("Program")
    sending.send(None, None, a_frame())  # type: ignore[arg-type]

    assert library.pictures() == []
    assert getattr(library, "pictures nobody watched") == 1


@pytest.mark.parametrize(
    "color",
    [
        ColorInfo(transfer="smpte2084"),
        ColorInfo(range="full", space="Rec.2100-HLG - Display"),
        ColorInfo(range="full", space="ST2084-P3-D65 - Display"),
        ColorInfo(range="full", space="Display P3 HDR - Display"),
    ],
)
def test_a_high_dynamic_range_picture_is_refused_before_anyone_receives(library, color):
    library.receivers = 0
    with pytest.raises(ValueError, match="Output Transform"):
        NdiVideoSending("Program").send(
            None,  # type: ignore[arg-type]
            None,  # type: ignore[arg-type]
            a_frame(color=color),
        )


@pytest.mark.parametrize(
    ("measured", "stated"),
    [(59.94, (60000, 1001)), (60.1, (60, 1)), (23.98, (24000, 1001)), (41.5, (41500, 1000))],
)
def test_a_measured_rate_is_stated_as_the_standard_one_it_is_near(measured, stated):
    assert frame_rate_stated_for(measured) == stated


def test_the_rate_follows_the_frames_stamps():
    frame_rate = DeclaredFrameRate()
    stated = [frame_rate.after_a_frame_stamped(index * 40_000_000) for index in range(30)]

    assert stated[0] == (60, 1)
    assert stated[-1] == (25, 1)


def stated_over(frame_rate, stamps_ns):
    return [frame_rate.after_a_frame_stamped(round(stamp)) for stamp in stamps_ns]


@pytest.mark.parametrize("rate", [(60, 1), (60000, 1001), (30000, 1001), (24, 1)])
def test_uneven_stamps_settle_on_one_rate(rate):
    jitter = random.Random(1)
    interval_ns = 1_000_000_000 * rate[1] / rate[0]
    stated = stated_over(
        DeclaredFrameRate(),
        [index * interval_ns + jitter.gauss(0, 1_000_000) for index in range(1, 40 * 60)],
    )

    assert set(stated[len(stated) // 2 :]) == {rate}


@pytest.mark.parametrize("stall_ns", [400_000_000, 20_000_000_000])
def test_a_stall_leaves_the_stated_rate_as_it_was(stall_ns):
    frame_rate = DeclaredFrameRate()
    before = [index * 40_000_000 for index in range(60)]
    stated_over(frame_rate, before)

    after = [before[-1] + stall_ns + index * 40_000_000 for index in range(60)]
    assert set(stated_over(frame_rate, after)) == {(25, 1)}


def test_a_stall_after_the_first_frame_is_not_taken_for_a_rate():
    stamps_ns = [0, *(20_000_000_000 + index * 40_000_000 for index in range(30))]

    assert set(stated_over(DeclaredFrameRate(), stamps_ns)) == {(60, 1), (25, 1)}


@pytest.mark.parametrize("rate", [(60, 1), (60000, 1001)])
def test_dropped_frames_leave_the_stated_rate_as_it_is(rate):
    dropped = random.Random(1)
    interval_ns = 1_000_000_000 * rate[1] / rate[0]
    stated = stated_over(
        DeclaredFrameRate(),
        [index * interval_ns for index in range(60 * 60) if dropped.random() > 0.05],
    )

    assert set(stated[len(stated) // 2 :]) == {rate}


def test_a_rate_that_wanders_is_stated_anew_only_once_it_stays_to_one_side():
    frame_rate = DeclaredFrameRate()
    stated_over(frame_rate, [index * 40_000_000 for index in range(60)])

    stamp_ns, stated = 2_360_000_000, []
    for second in range(60):
        interval_ns = 1_000_000_000 // (22 if second % 4 < 2 else 28)
        for _ in range(25):
            stamp_ns += interval_ns
            stated.append(frame_rate.after_a_frame_stamped(stamp_ns))
    assert set(stated) == {(25, 1)}


def test_a_rate_that_changes_for_good_is_stated_anew():
    frame_rate = DeclaredFrameRate()
    stated_over(frame_rate, [index * 40_000_000 for index in range(60)])

    slower = stated_over(frame_rate, [2_400_000_000 + index * 1_000_000_000 for index in range(14)])
    assert slower[-1] == (1000, 1000)


def test_the_metadata_names_the_pictures_primaries_and_the_one_matrix_it_is_sent_with():
    assert color_metadata_of(ColorInfo(primaries="bt2020", transfer="srgb")) == (
        b'<ndi_color_info primaries="bt_2020" transfer="bt_709" matrix="bt_709" />'
    )
