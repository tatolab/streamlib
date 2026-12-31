# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`VirtualCameraSink`'s declaration, settings, backend rule, naming, color fields and kernel ABI, with no GPU and no module.

The camera itself is proven on a runtime with the module loaded, by the
integration suite's `tests/project-on-runtime/test_virtual_camera_sink.py`.
"""

import ctypes
import errno
import importlib.metadata
import subprocess
import sys
from types import SimpleNamespace

import pytest
from tatolab.sdk import (
    ColorInfo,
    DeviceRefused,
    CompBuilder,
    graph_generator,
    run_graph_generator,
)
from tatolab.sdk._node_declaration import (
    NODE_DECLARATION_EXECUTION_STAMP,
    NODE_DECLARATION_INPUT_PORTS_STAMP,
    NODE_DECLARATION_OUTPUT_PORTS_STAMP,
)
import tatolab.virtualcamera as virtualcamera
from tatolab.virtualcamera import (
    VirtualCamera,
    VirtualCameraSink,
    TATO_STUDIO_CAMERA_NAME,
    copy_rows_between,
    backend_refusal_for_the_platform_or_none,
    loopback_backend_refusal_or_none,
    configured_name_or_tato_studio_camera,
    neither_backend_opens_refusal,
    virtual_camera_backend_taken,
)
from tatolab.virtualcamera import v4l2_output_device_abi as abi
from tatolab.virtualcamera.upstream_frame_rate import (
    FirstFrameOfAnExtentAwaitingItsRate,
    frames_per_second_between,
)
from tatolab.virtualcamera.v4l2_color_fields import (
    V4l2PixFormatColorFields,
    color_without_a_label_of,
    v4l2_color_fields_of,
    yuyv_picture_color_of,
)
from tatolab.virtualcamera.v4l2_loopback_output_device import (
    yuyv_picture_byte_count_or_none,
)
from tatolab.virtualcamera.v4l2loopback_control_node import (
    ControlNodeAccess,
    create_or_reclaim_device_then,
    find_device_carrying_label,
    loopback_config_for_a_new_camera,
    raised_as_its_errno_says,
    removal_was_refused_because_a_reader_holds_the_device,
)
from tatolab.virtualcamera.virtual_camera_naming import (
    TheNodeAVirtualCameraIsNamedFor,
    camera_name_for,
    fnv1a_64_hash_of,
)


def test_the_only_pin_is_one_newest_texture_input_showing_a_preview_and_the_node_is_reactive():
    input_ports = getattr(VirtualCameraSink, NODE_DECLARATION_INPUT_PORTS_STAMP)
    video = next(port for port in input_ports if port["name"] == "video")

    assert video["delivery_profile"] == "newest"
    assert video["pin_declaration"] == {
        "pin_type": {"kind": "is", "pin_type": {"type": "texture"}},
        "flow": "stream",
        "annotations": {"control": "preview"},
    }
    assert getattr(VirtualCameraSink, NODE_DECLARATION_OUTPUT_PORTS_STAMP) == []
    assert (
        getattr(VirtualCameraSink, NODE_DECLARATION_EXECUTION_STAMP)["mode"]
        == "reactive"
    )


@graph_generator
def a_virtual_camera(comp_builder: CompBuilder) -> None:
    comp_builder.add(VirtualCameraSink, input_values={"name": "Desk cam"})


def test_a_comp_names_the_sink_by_the_type_the_module_publishes():
    graph = run_graph_generator(a_virtual_camera)

    assert [
        (node["name"], node["type"], node["input_values"]) for node in graph["nodes"]
    ] == [
        (
            "virtualcamerasink",
            "tatolab.virtualcamera:VirtualCameraSink",
            {"name": "Desk cam"},
        )
    ]


def test_its_value_inputs_are_the_camera_name_and_the_backend():
    settings = {
        member.port: member for member in VirtualCameraSink.members if member.form == "field"
    }

    assert set(settings) == {"name", "backend"}
    assert settings["name"].default is None
    assert settings["name"].pin_declaration["may_be_unset"] is True
    assert settings["backend"].default == "auto"
    assert settings["backend"].pin_declaration["pin_type"] == {
        "kind": "is",
        "pin_type": {"type": "menu", "option_names": ["auto", "v4l2loopback", "pipewire", "coremediaio", "directshow"]},
    }


def test_a_writable_control_node_opens_the_loopback_backend():
    assert loopback_backend_refusal_or_none("Desk cam", ControlNodeAccess.WRITABLE) is None


@pytest.mark.parametrize(
    ("access", "why"),
    [(ControlNodeAccess.ABSENT, "missing"), (ControlNodeAccess.NOT_WRITABLE, "not_permitted")],
)
def test_no_permission_refuses_as_the_device_naming_the_camera_the_node_and_the_verb(access, why):
    """An absent control node is the loopback module missing, and one this user may not write
    is not permitted: each a device's refusal, so the node shows the device's kind rather than
    a value to change.

    Mental revert: refuse both with a `RuntimeError`, and the node shows
    `computed_value_build_failed`."""
    refusal = loopback_backend_refusal_or_none("Desk cam", access)

    assert isinstance(refusal, DeviceRefused)
    assert refusal.why == why
    assert (
        "the v4l2loopback module is not loaded"
        if why == "missing"
        else "no permission to create a v4l2loopback camera"
    ) in refusal.words
    assert '"Desk cam"' in refusal.words
    assert f"/dev/v4l2loopback is {access.value}" in refusal.words
    assert "`tatolab enable-virtual-camera`" in refusal.words


@pytest.mark.parametrize("access", list(ControlNodeAccess))
@pytest.mark.parametrize("backend", ["v4l2loopback", "pipewire"])
def test_a_named_backend_is_taken_whatever_the_control_node_says(backend, access):
    assert virtual_camera_backend_taken(backend, access, "linux") == backend


def test_auto_takes_the_loopback_backend_where_it_is_permitted():
    assert (
        virtual_camera_backend_taken("auto", ControlNodeAccess.WRITABLE, "linux")
        == "v4l2loopback"
    )


@pytest.mark.parametrize(
    "access", [ControlNodeAccess.ABSENT, ControlNodeAccess.NOT_WRITABLE]
)
def test_auto_takes_the_pipewire_backend_where_the_loopback_backend_is_not_permitted(access):
    assert virtual_camera_backend_taken("auto", access, "linux") == "pipewire"


@pytest.mark.parametrize("access", list(ControlNodeAccess))
@pytest.mark.parametrize(("platform", "backend"), [("darwin", "coremediaio"), ("win32", "directshow")])
def test_auto_on_macos_and_windows_takes_tato_studio_camera(platform, backend, access):
    assert virtual_camera_backend_taken("auto", access, platform) == backend


def test_each_platform_opens_its_own_backends():
    for backend in ("v4l2loopback", "pipewire"):
        assert backend_refusal_for_the_platform_or_none("Desk cam", backend, "linux") is None
    assert backend_refusal_for_the_platform_or_none("Desk cam", "coremediaio", "darwin") is None
    assert backend_refusal_for_the_platform_or_none("Desk cam", "directshow", "win32") is None


@pytest.mark.parametrize(
    ("backend", "platform", "platform_name", "backends_to_take"),
    [
        ("v4l2loopback", "darwin", "macOS", ["coremediaio"]),
        ("pipewire", "darwin", "macOS", ["coremediaio"]),
        ("directshow", "darwin", "macOS", ["coremediaio"]),
        ("v4l2loopback", "win32", "Windows", ["directshow"]),
        ("pipewire", "win32", "Windows", ["directshow"]),
        ("coremediaio", "win32", "Windows", ["directshow"]),
        ("coremediaio", "linux", "Linux", ["v4l2loopback", "pipewire"]),
        ("directshow", "linux", "Linux", ["v4l2loopback", "pipewire"]),
    ],
)
def test_another_platforms_backend_is_refused_naming_this_ones(
    backend, platform, platform_name, backends_to_take
):
    refusal = backend_refusal_for_the_platform_or_none("Desk cam", backend, platform)

    assert refusal is not None
    assert '"Desk cam"' in refusal
    assert f"{platform_name} has no {backend} backend" in refusal
    for backend_to_take in [*backends_to_take, "auto"]:
        assert f"`{backend_to_take}`" in refusal


def test_any_other_platform_is_refused():
    refusal = backend_refusal_for_the_platform_or_none("Desk cam", "pipewire", "freebsd14")

    assert refusal is not None
    assert "freebsd14" in refusal


@pytest.mark.parametrize(
    "access", [ControlNodeAccess.ABSENT, ControlNodeAccess.NOT_WRITABLE]
)
def test_auto_with_neither_backend_names_both_refusals_and_the_verb_for_the_loopback_backends_reason(
    access,
):
    loopback_refusal = loopback_backend_refusal_or_none("Desk cam", access)
    assert loopback_refusal is not None

    refusal = neither_backend_opens_refusal(
        "Desk cam", loopback_refusal, "no PipeWire daemon answers"
    )

    assert refusal.why == loopback_refusal.why
    assert '"Desk cam": neither camera backend opens' in refusal.words
    assert "`tatolab enable-virtual-camera`" in refusal.words
    assert "no PipeWire daemon answers" in refusal.words


def test_the_package_loads_where_python_has_no_fcntl():
    """Mental revert: import `fcntl` unguarded, and no Windows project with the node opens."""
    program = (
        "import ctypes, mmap, sys\n"
        "import tatolab.sdk\n"
        "sys.platform = 'win32'\n"
        "sys.modules['fcntl'] = None\n"
        "from tatolab.virtualcamera import v4l2_loopback_output_device, v4l2loopback_control_node\n"
    )
    loaded = subprocess.run([sys.executable, "-c", program], capture_output=True, text=True)

    assert loaded.returncode == 0, loaded.stderr


def the_node_named(node_name: str) -> TheNodeAVirtualCameraIsNamedFor:
    return TheNodeAVirtualCameraIsNamedFor(
        project_directory="/home/someone/apps/desk",
        project_id="main",
        node_name=node_name,
    )


def test_the_hash_is_the_engines_fnv1a_64():
    assert fnv1a_64_hash_of(b"") == 0xCBF29CE484222325
    assert fnv1a_64_hash_of(b"a") == 0xAF63DC4C8601EC8C
    assert fnv1a_64_hash_of(b"foobar") == 0x85944171F73967E8


def test_an_unnamed_camera_gets_a_stable_id_that_differs_between_instances():
    first = camera_name_for(None, the_node_named("virtualcamerasink"))

    assert first == "StreamLib Camera vj1j"
    assert first != camera_name_for(None, the_node_named("virtualcamerasink-2"))
    assert first != camera_name_for(
        None,
        TheNodeAVirtualCameraIsNamedFor(
            "/home/someone/apps/lab", "main", "virtualcamerasink"
        ),
    )
    assert first != camera_name_for(
        None,
        TheNodeAVirtualCameraIsNamedFor(
            "/home/someone/apps/desk", "preview", "virtualcamerasink"
        ),
    )
    assert camera_name_for("   ", the_node_named("virtualcamerasink")) == first


def test_a_configured_name_is_capped_to_the_label_on_a_character_boundary():
    assert camera_name_for("  Desk cam ", the_node_named("x")) == "Desk cam"
    long_name = camera_name_for("Desk camera " * 4, the_node_named("x"))
    assert len(long_name.encode()) <= 31
    assert loopback_config_for_a_new_camera(long_name).label() == long_name
    assert camera_name_for("é" * 20, the_node_named("x")) == "é" * 15


def test_on_macos_an_unnamed_sink_feeds_tato_studio_camera_and_a_named_one_its_own_camera():
    # Mental revert: give every macOS sink Tato Studio Camera, and two named sinks fight
    # over one camera instead of each being listed under its own name.
    assert configured_name_or_tato_studio_camera(None) == TATO_STUDIO_CAMERA_NAME
    assert configured_name_or_tato_studio_camera("   ") == TATO_STUDIO_CAMERA_NAME
    assert configured_name_or_tato_studio_camera("  Desk cam ") == "Desk cam"
    assert configured_name_or_tato_studio_camera("é" * 20) == "é" * 15


class FakeControlNode:
    def __init__(self, devices: "dict[int, str]") -> None:
        self.devices = dict(devices)
        self.added: "list[str]" = []
        self.removed: "list[int]" = []

    def access(self) -> ControlNodeAccess:
        return ControlNodeAccess.WRITABLE

    def candidate_device_numbers(self) -> "list[int]":
        return sorted(self.devices)

    def query_device(self, device_number: int) -> "abi.V4l2LoopbackConfig | None":
        label = self.devices.get(device_number)
        return None if label is None else loopback_config_for_a_new_camera(label)

    def add_device(self, config: abi.V4l2LoopbackConfig) -> int:
        self.added.append(config.label())
        return 42

    def remove_device(self, device_number: int) -> None:
        self.removed.append(device_number)

    def module_version(self) -> "str | None":
        return "0.15.0"


def test_a_device_carrying_this_sinks_name_is_reclaimed_rather_than_duplicated():
    control_node = FakeControlNode({10: "Other cam", 11: "Desk cam"})

    assert find_device_carrying_label(control_node, "Desk cam") == 11
    assert find_device_carrying_label(control_node, "Nobody's cam") is None
    assert create_or_reclaim_device_then(
        control_node, "Desk cam", lambda n, r: (n, r)
    ) == (11, True)
    assert control_node.added == []


def test_a_setup_that_fails_after_creating_its_device_removes_it_and_leaves_a_reclaimed_one():
    control_node = FakeControlNode({11: "Desk cam"})

    def fail(device_number: int, reclaimed: bool) -> None:
        raise RuntimeError(f"open of {device_number} failed, reclaimed={reclaimed}")

    with pytest.raises(RuntimeError, match="42 failed, reclaimed=False"):
        create_or_reclaim_device_then(control_node, "New cam", fail)
    assert (control_node.added, control_node.removed) == (["New cam"], [42])
    with pytest.raises(RuntimeError, match="11 failed, reclaimed=True"):
        create_or_reclaim_device_then(control_node, "Desk cam", fail)
    assert control_node.removed == [42]
    assert (
        create_or_reclaim_device_then(control_node, "Third cam", lambda n, r: n) == 42
    )
    assert control_node.removed == [42]


@pytest.mark.parametrize(
    ("errno_number", "why"),
    [
        (errno.ENOENT, "missing"),
        (errno.ENODEV, "missing"),
        (errno.ENXIO, "missing"),
        (errno.EBUSY, "busy"),
        (errno.EACCES, "not_permitted"),
        (errno.EPERM, "not_permitted"),
        (errno.EINVAL, None),
        (errno.EIO, None),
    ],
)
def test_a_refusal_whose_errno_names_the_device_is_raised_as_the_devices(errno_number, why):
    raised = raised_as_its_errno_says("its words", OSError(errno_number, "refused"))

    if why is None:
        assert type(raised) is RuntimeError
        assert str(raised) == "its words"
    else:
        assert isinstance(raised, DeviceRefused)
        assert (raised.why, raised.words) == (why, "its words")


def test_a_camera_the_module_will_not_let_this_user_create_is_not_permitted():
    """Mental revert: raise every `CTL_ADD` refusal as a `RuntimeError`, and a module that
    refuses this user reads as a value of the sink to change."""

    class RefusingControlNode(FakeControlNode):
        def add_device(self, config: abi.V4l2LoopbackConfig) -> int:
            raise PermissionError(errno.EACCES, "Permission denied")

    with pytest.raises(DeviceRefused) as refused:
        create_or_reclaim_device_then(RefusingControlNode({}), "Desk cam", lambda n, r: n)

    assert refused.value.why == "not_permitted"
    assert '"Desk cam": the module refused to create a camera' in refused.value.words


def test_a_busy_removal_is_the_reader_still_holding_the_camera():
    assert removal_was_refused_because_a_reader_holds_the_device(
        OSError(errno.EBUSY, "busy")
    )
    assert not removal_was_refused_because_a_reader_holds_the_device(
        OSError(errno.EINVAL, "x")
    )


def test_a_new_camera_asks_for_the_next_free_device_and_four_buffers():
    config = loopback_config_for_a_new_camera("Desk cam")

    assert (config.output_nr, config.max_buffers, config.announce_all_caps) == (
        -1,
        4,
        0,
    )
    assert config.label() == "Desk cam"


@pytest.mark.parametrize(
    "structure, size",
    [
        (abi.V4l2Capability, 104),
        (abi.V4l2PixFormat, 48),
        (abi.V4l2Format, 208),
        (abi.V4l2StreamParm, 204),
        (abi.V4l2RequestBuffers, 20),
        (abi.V4l2Buffer, 88),
        (abi.V4l2LoopbackConfig, 72),
    ],
)
def test_every_struct_is_the_size_the_64_bit_kernel_abi_declares(structure, size):
    assert ctypes.sizeof(structure) == size


def test_the_buffer_fields_sit_at_the_kernels_offsets():
    offsets = {
        name: getattr(abi.V4l2Buffer, name).offset
        for name in ("timestamp", "sequence", "memory", "m", "length", "request")
    }

    assert offsets == {
        "timestamp": 24,
        "sequence": 56,
        "memory": 60,
        "m": 64,
        "length": 72,
        "request": 80,
    }
    assert abi.V4l2LoopbackConfig.card_label.offset == 8
    assert abi.V4l2LoopbackConfig.max_buffers.offset == 56


def test_every_request_number_is_the_one_the_headers_define():
    assert {
        "QUERYCAP": abi.VIDIOC_QUERYCAP,
        "S_FMT": abi.VIDIOC_S_FMT,
        "REQBUFS": abi.VIDIOC_REQBUFS,
        "QUERYBUF": abi.VIDIOC_QUERYBUF,
        "QBUF": abi.VIDIOC_QBUF,
        "DQBUF": abi.VIDIOC_DQBUF,
        "STREAMON": abi.VIDIOC_STREAMON,
        "STREAMOFF": abi.VIDIOC_STREAMOFF,
        "S_PARM": abi.VIDIOC_S_PARM,
        "CTL_VERSION": abi.V4L2LOOPBACK_CTL_VERSION,
        "CTL_ADD": abi.V4L2LOOPBACK_CTL_ADD,
        "CTL_REMOVE": abi.V4L2LOOPBACK_CTL_REMOVE,
        "CTL_QUERY": abi.V4L2LOOPBACK_CTL_QUERY,
    } == {
        "QUERYCAP": 0x80685600,
        "S_FMT": 0xC0D05605,
        "REQBUFS": 0xC0145608,
        "QUERYBUF": 0xC0585609,
        "QBUF": 0xC058560F,
        "DQBUF": 0xC0585611,
        "STREAMON": 0x40045612,
        "STREAMOFF": 0x40045613,
        "S_PARM": 0xC0CC5616,
        "CTL_VERSION": 0x80047E00,
        "CTL_ADD": 0x40487E01,
        "CTL_REMOVE": 0x40047E02,
        "CTL_QUERY": 0xC0487E03,
    }
    assert abi.V4L2_PIX_FMT_YUYV == 0x56595559


@pytest.mark.parametrize(
    "width, height, byte_count",
    [
        (1280, 720, 1_843_200),
        (1281, 720, None),
        (0, 720, None),
        (1280, 0, None),
        (65_536, 32_768, None),
    ],
)
def test_a_picture_a_yuyv_camera_cannot_carry_has_no_size(width, height, byte_count):
    assert yuyv_picture_byte_count_or_none(width, height) == byte_count


def test_an_absent_color_axis_takes_the_engines_ycbcr_default():
    assert yuyv_picture_color_of(None) == ColorInfo(
        "bt709", "bt709", "smpte170m", "limited"
    )
    assert yuyv_picture_color_of(
        ColorInfo(primaries="bt709", transfer="srgb", range="full")
    ) == ColorInfo("bt709", "srgb", "smpte170m", "full")


@pytest.mark.parametrize(
    "frame_color",
    [None, ColorInfo("bt709", "srgb", "identity", "full"), ColorInfo("bt709", "srgb", "bt709", "full")],
)
def test_a_picture_no_field_announces_is_converted_as_programs_read_one(frame_color):
    """Mental revert: convert as for V4L2, and a full-range BT.709 frame shows with crushed blacks
    and shifted colors in every program, as nothing tells it how to read the picture."""
    picture_color = color_without_a_label_of(frame_color)

    assert (picture_color.matrix, picture_color.range) == ("smpte170m", "limited")
    assert picture_color.transfer == (frame_color or ColorInfo(transfer="bt709")).transfer


def test_an_rgb_frames_identity_matrix_takes_the_engines_ycbcr_matrix():
    assert yuyv_picture_color_of(
        ColorInfo(primaries="bt709", transfer="srgb", matrix="identity", range="full")
    ) == ColorInfo("bt709", "srgb", "smpte170m", "full")


@pytest.mark.parametrize(
    "color, fields",
    [
        (
            ColorInfo("bt709", "srgb", "smpte170m", "full"),
            V4l2PixFormatColorFields(8, 2, 1, 1),
        ),
        (
            ColorInfo("bt709", "bt709", "bt709", "limited"),
            V4l2PixFormatColorFields(3, 1, 2, 2),
        ),
        (
            ColorInfo("bt2020", "smpte2084", "bt2020_ncl", "limited"),
            V4l2PixFormatColorFields(10, 7, 6, 2),
        ),
        (
            ColorInfo("bt2020", "arib_std_b67", "bt2020_cl", "full"),
            V4l2PixFormatColorFields(10, 0, 7, 1),
        ),
        (
            ColorInfo("smpte431", "linear", "smpte240m", "full"),
            V4l2PixFormatColorFields(12, 5, 8, 1),
        ),
        (
            ColorInfo("film", "gamma22", "ycgco", "limited"),
            V4l2PixFormatColorFields(0, 1, 0, 2),
        ),
    ],
)
def test_the_device_announces_the_color_the_engine_converts_under(color, fields):
    assert v4l2_color_fields_of(color) == fields


@pytest.mark.parametrize(
    "interval_ns, frames_per_second",
    [
        (16_666_667, 60),
        (33_366_667, 30),
        (40_000_000, 25),
        (1_000_000_000, 1),
        (0, None),
        (-1, None),
        (3_000_000_000, None),
    ],
)
def test_the_interval_between_two_frames_gives_the_rate_the_camera_advertises(
    interval_ns, frames_per_second
):
    earlier_frame_timestamp_ns = 5_000_000_000

    assert (
        frames_per_second_between(
            earlier_frame_timestamp_ns, earlier_frame_timestamp_ns + interval_ns
        )
        == frames_per_second
    )


def test_a_frame_of_another_extent_does_not_complete_the_rate_measurement():
    first_frame = FirstFrameOfAnExtentAwaitingItsRate(1280, 720, timestamp_ns=0)

    assert first_frame.is_the_extent_of(1280, 720)
    assert not first_frame.is_the_extent_of(1920, 1080)


def test_rows_copy_into_a_padded_device_buffer_and_in_one_move_when_both_are_packed():
    source = (ctypes.c_uint8 * 8)(*range(1, 9))
    padded = (ctypes.c_uint8 * 12)()
    copy_rows_between(
        source_address=ctypes.addressof(source),
        source_bytes_per_row=4,
        destination_address=ctypes.addressof(padded),
        destination_bytes_per_row=6,
        row_byte_count=4,
        row_count=2,
    )
    assert list(padded) == [1, 2, 3, 4, 0, 0, 5, 6, 7, 8, 0, 0]

    packed = (ctypes.c_uint8 * 8)()
    copy_rows_between(
        source_address=ctypes.addressof(source),
        source_bytes_per_row=4,
        destination_address=ctypes.addressof(packed),
        destination_bytes_per_row=4,
        row_byte_count=4,
        row_count=2,
    )
    assert list(packed) == list(range(1, 9))


def test_the_distribution_lists_the_sink_in_the_node_catalog_entry_point_group():
    node_entry_points = importlib.metadata.entry_points(group="tatolab.nodes")
    virtual_camera_entry_point = next(
        entry_point
        for entry_point in node_entry_points
        if entry_point.name == "VirtualCameraSink"
    )

    assert virtual_camera_entry_point.load() is VirtualCameraSink


class RecordsNowhere:
    def error(self, message: str, **fields: object) -> None:
        pass

    info = warn = error


class AbsentControlNode(FakeControlNode):
    def access(self) -> ControlNodeAccess:
        return ControlNodeAccess.ABSENT


@pytest.mark.skipif(sys.platform != "linux", reason="auto falls back to PipeWire on Linux")
def test_auto_folds_only_a_device_refusal_of_the_pipewire_backend_into_the_loopback_backends(
    monkeypatch,
):
    """Mental revert: fold any failure of the PipeWire backend into the loopback backend's refusal,
    and a table the node was never lent reads as the v4l2loopback module not loaded."""
    named_for = TheNodeAVirtualCameraIsNamedFor("/project", "stream", "camera")
    monkeypatch.setattr(virtualcamera, "log", RecordsNowhere())

    def refused_by(raised: Exception):
        def open_the_backend(module_host_table: object, camera_name: str) -> None:
            raise raised

        return open_the_backend

    monkeypatch.setattr(
        virtualcamera,
        "HostCameraBackend",
        refused_by(DeviceRefused("missing", "the PipeWire camera backend is not available")),
    )
    with pytest.raises(DeviceRefused) as neither:
        VirtualCamera("Desk cam", "auto", named_for, object(), AbsentControlNode({}))
    assert neither.value.why == "missing"
    assert "the v4l2loopback module is not loaded" in neither.value.words
    assert "the PipeWire camera backend is not available" in neither.value.words

    monkeypatch.setattr(
        virtualcamera, "HostCameraBackend", refused_by(RuntimeError("not a module host table"))
    )
    with pytest.raises(RuntimeError) as failed:
        VirtualCamera("Desk cam", "auto", named_for, object(), AbsentControlNode({}))
    assert type(failed.value) is RuntimeError
    assert str(failed.value) == "not a module host table"


class ValuesKept:
    """The last value of each name the sink reports."""

    def __init__(self) -> None:
        self.last: "dict[str, float]" = {}

    def report_value(self, name: str, value: float) -> None:
        self.last[name] = value


class StandInPixelBuffer:
    bytes_per_row = 8
    base_address = 1

    def lock(self, read_only: bool) -> None: ...

    def unlock(self) -> None: ...

    def close(self) -> None: ...


@pytest.mark.parametrize("backend", ["pipewire", "directshow"])
def test_a_picture_nobody_watched_is_told_apart_from_one_that_was_lost(monkeypatch, backend):
    """Fail-without-fix: a camera no program has open looks like one that loses every picture."""
    told_by_pipewire_alone = ["no_consumer_is_watching"] * 2 if backend == "pipewire" else []
    became_of_each: "list[str | Exception]" = [
        "published",
        *told_by_pipewire_alone,
        "every_buffer_is_held_by_the_consumer",
        RuntimeError("the memory is gone"),
        "published",
    ]

    class StandInHostCamera:
        failure_that_ended_the_camera = None

        def __init__(self, module_host_table: object, camera_name: str) -> None: ...

        def offer_extent(self, width: int, height: int) -> None: ...

        def write_yuyv_frame(self, *rows_and_timestamp: int) -> str:
            became = became_of_each.pop(0)
            if isinstance(became, Exception):
                raise became
            return became

    values = ValuesKept()
    monkeypatch.setattr(virtualcamera, "log", RecordsNowhere())
    monkeypatch.setattr(virtualcamera, "performance", values)
    monkeypatch.setattr(virtualcamera, "HostCameraBackend", StandInHostCamera)
    monkeypatch.setattr(
        virtualcamera,
        "backend_refusal_for_the_platform_or_none",
        lambda camera_name, backend: None,
    )
    camera = VirtualCamera(
        "Desk cam",
        backend,
        TheNodeAVirtualCameraIsNamedFor("/project", "stream", "camera"),
        object(),
        AbsentControlNode({}),
    )

    def values_after(written: int, lost: int, nobody_watched: int) -> "dict[str, int]":
        told_by_every_backend = {"pictures written": written, "pictures lost": lost}
        if backend != "pipewire":
            return told_by_every_backend
        return {**told_by_every_backend, "pictures nobody watched": nobody_watched}

    assert values.last == values_after(written=0, lost=0, nobody_watched=0)

    ctx = SimpleNamespace(
        gpu_limited_access=SimpleNamespace(
            acquire_pixel_buffer=lambda *extent_and_format: StandInPixelBuffer(),
            convert_surface_into=lambda *surfaces_and_color: None,
        )
    )
    frame = SimpleNamespace(width=4, height=2, surface_id="s", color=None, timestamp_ns=1)
    for _ in range(len(became_of_each)):
        camera.present(ctx, frame)
    assert values.last == values_after(written=2, lost=2, nobody_watched=2)

    camera.present(ctx, SimpleNamespace(**{**vars(frame), "width": 3}))
    camera.present(ctx, frame)
    assert values.last["pictures lost"] == 4, "one it cannot carry, and each one after"
