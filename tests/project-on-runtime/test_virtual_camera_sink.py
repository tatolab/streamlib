# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`VirtualCameraSink`, the `tatolab-virtualcamera` module: a project's frames to a camera other programs see.

The load test needs no device: `tatolabd` loads the graph and its start is
then refused at the GPU. The camera tests start a graph on `tatolabd`, so they
carry `requires_gpu` like every other graph test here — and they need
the one-time permission the sink itself never takes: the v4l2loopback module
loaded with its control node writable, which `tatolab enable-virtual-camera`
installs. Without it they skip naming the verb, and the refusal test runs
instead.

The reader side is a few V4L2 ioctls over `fcntl`, not a tool: what an
application sees is a `/dev/video*` node whose `card` is the configured name,
answering `VIDIOC_QUERYCAP` with capture, and handing back YUYV frames at the
frame's extent carrying the frame's own stamp. That is the whole contract, so
the test speaks it directly.
"""

import mmap
import os
import shutil
import struct
import subprocess
import time
from collections.abc import Callable
from pathlib import Path
from typing import Literal

import pytest

fcntl = pytest.importorskip("fcntl", reason="the reader side is V4L2, which Windows has not")

from conftest import ProjectRunWithNoVulkanDriverOutcome, TatolabdUnderTest
from runtime_process_under_test import RuntimeProcessUnderTest
from tatolab.sdk import CompBuilder, run_graph_generator, graph_generator
from tatolab.testpattern import TestPatternSource
from tatolab.virtualcamera import VirtualCameraSink

CONTROL_NODE = Path("/dev/v4l2loopback")

# <linux/videodev2.h>: the ioctl numbers and struct layouts the reader speaks.
VIDIOC_QUERYCAP = 0x80685600
VIDIOC_S_FMT = 0xC0D05605
VIDIOC_REQBUFS = 0xC0145608
VIDIOC_QUERYBUF = 0xC0585609
VIDIOC_QBUF = 0xC058560F
VIDIOC_DQBUF = 0xC0585611
VIDIOC_STREAMON = 0x40045612
VIDIOC_STREAMOFF = 0x40045613
V4L2_BUF_TYPE_VIDEO_CAPTURE = 1
V4L2_MEMORY_MMAP = 1
V4L2_CAP_VIDEO_CAPTURE = 0x00000001
V4L2_CAP_VIDEO_OUTPUT = 0x00000002
V4L2_BUF_FLAG_TIMESTAMP_COPY = 0x00004000
YUYV = struct.unpack("<I", b"YUYV")[0]
V4L2_COLORSPACE_SRGB = 8
V4L2_XFER_FUNC_SRGB = 2
V4L2_YCBCR_ENC_601 = 1
V4L2_QUANTIZATION_FULL_RANGE = 1

# `struct v4l2_capability`: driver[16] card[32] bus_info[32] version caps device_caps reserved[3].
CAPABILITY_FORMAT = "16s32s32sIII3I"
# `struct v4l2_buffer` on 64-bit: index type bytesused flags field | timeval (two
# 8-byte words) | timecode (type flags frames seconds minutes hours userbits[4])
# sequence memory | m (an 8-byte union) length reserved2 request_fd — 88 bytes.
BUFFER_FORMAT = "IIIII" + "qq" + "II8s" + "II" + "Q" + "III"
# C pads the struct's tail to its 8-byte alignment; Python's native mode does not.
BUFFER_STRUCT_SIZE = 88
BUFFER_MEMORY_OFFSET = struct.calcsize("IIIIIqqII8sI")
BUFFER_M_OFFSET = struct.calcsize("IIIIIqqII8sII")
BUFFER_LENGTH_OFFSET = BUFFER_M_OFFSET + 8
assert struct.calcsize(BUFFER_FORMAT) == 84
assert (BUFFER_MEMORY_OFFSET, BUFFER_M_OFFSET, BUFFER_LENGTH_OFFSET) == (60, 64, 72)

# A camera that exists must appear within the sink's setup; one that was
# removed must be gone once the process has exited.
CAMERA_APPEARS_TIMEOUT_SECONDS = 30.0
CAMERA_POLL_INTERVAL_SECONDS = 0.25
FRAMES_TO_READ = 5
READ_TIMEOUT_SECONDS = 10.0
READINESS_TIMEOUT_SECONDS = 20.0

# The camera names carry this test's pid, so each project is compiled in this
# process rather than run from a `*_projects.py` module, whose compile has its own.
REFUSED_CAMERA_NAME = "Refused cam"
PIPEWIRE_BACKEND_CAMERA_NAME = f"StreamLib pipewire {os.getpid()}"
PIPEWIRE_BACKEND_CAMERA_NODE_NAME = f"streamlib-camera-streamlib-pipewire-{os.getpid()}"
PIPEWIRE_CONSUMER_TIMEOUT_SECONDS = 30.0
VIRTUAL_CAMERA_SINK_NODE_NAME = "virtualcamerasink"
DEVICE_MISSING_DIAGNOSTIC_KIND = "device_missing"
COMPUTED_VALUE_BUILD_FAILED_DIAGNOSTIC_KIND = "computed_value_build_failed"
CAMERA_CREATED_LINE = "VirtualCameraSink: camera created"
CAMERA_POLL_INTERVAL_SECONDS = 0.05
FIRST_LOOPBACK_CAMERA_NAME = f"StreamLib test {os.getpid()}"
SECOND_LOOPBACK_CAMERA_NAME = f"{FIRST_LOOPBACK_CAMERA_NAME} B"
FRAMES_CAMERA_NAME = f"StreamLib frames {os.getpid()}"
FRAMES_CAMERA_WIDTH, FRAMES_CAMERA_HEIGHT = 640, 360


def control_node_is_writable() -> bool:
    return CONTROL_NODE.exists() and os.access(CONTROL_NODE, os.W_OK)


def the_kind_a_refused_loopback_backend_shows() -> str:
    """The device kind the loopback backend is refused with here: the module missing while its
    control node is absent, and not permitted while this user may not write it."""
    return DEVICE_MISSING_DIAGNOSTIC_KIND if not CONTROL_NODE.exists() else "device_not_permitted"


# The module's control ioctls, as `v4l2loopback.h` 0.15 declares them: query a
# device's config by number, remove a device by number (EBUSY while held).
V4L2LOOPBACK_CTL_QUERY = 0xC0487E03
V4L2LOOPBACK_CTL_REMOVE = 0x40047E02
V4L2LOOPBACK_CONFIG_SIZE = 72
V4L2LOOPBACK_CONFIG_LABEL_OFFSET = 8

# Every label a test here can create, so teardown recognizes its own devices.
THIS_SUITES_LABEL_PREFIXES = ("StreamLib test ", "StreamLib frames ", "Refused ")


def remove_loopback_devices_labeled_by_this_suite() -> None:
    """A test that kills its `tatolabd` skips the sink's teardown, so the device it
    created would outlive the run; this puts the rig back the way it was."""
    if not control_node_is_writable():
        return
    control = os.open(CONTROL_NODE, os.O_RDWR)
    try:
        for node in Path("/dev").glob("video*"):
            try:
                number = int(node.name.removeprefix("video"))
            except ValueError:
                continue
            config = bytearray(V4L2LOOPBACK_CONFIG_SIZE)
            struct.pack_into("i", config, 0, number)
            try:
                fcntl.ioctl(control, V4L2LOOPBACK_CTL_QUERY, config)
            except OSError:
                continue
            label = bytes(config[V4L2LOOPBACK_CONFIG_LABEL_OFFSET:V4L2LOOPBACK_CONFIG_LABEL_OFFSET + 32])
            label = label.split(b"\0", 1)[0].decode(errors="replace")
            if label.startswith(THIS_SUITES_LABEL_PREFIXES):
                # `tatolabd` was just killed; its descriptor may close a beat later.
                deadline = time.monotonic() + 2.0
                while True:
                    try:
                        fcntl.ioctl(control, V4L2LOOPBACK_CTL_REMOVE, number)
                        break
                    except OSError as refusal:
                        if refusal.errno != 16 or time.monotonic() >= deadline:  # EBUSY
                            break
                        time.sleep(0.05)
    finally:
        os.close(control)


@pytest.fixture(autouse=True)
def leave_no_camera_behind():
    yield
    remove_loopback_devices_labeled_by_this_suite()


needs_the_loopback_permission = pytest.mark.skipif(
    not control_node_is_writable(),
    reason=(
        f"{CONTROL_NODE} is {'not writable by this user' if CONTROL_NODE.exists() else 'absent'}; "
        "run `tatolab enable-virtual-camera` once on this machine"
    ),
)


def query_capability(video_node: Path):
    """`(driver, card, capabilities)` of a V4L2 node, or `None` if it will not answer."""
    try:
        fd = os.open(video_node, os.O_RDWR | os.O_NONBLOCK)
    except OSError:
        return None
    try:
        raw = bytearray(struct.calcsize(CAPABILITY_FORMAT))
        fcntl.ioctl(fd, VIDIOC_QUERYCAP, raw)
    except OSError:
        return None
    finally:
        os.close(fd)
    driver, card, _bus, _version, capabilities, device_caps, *_ = struct.unpack(
        CAPABILITY_FORMAT, raw
    )
    return (
        driver.split(b"\0", 1)[0].decode(),
        card.split(b"\0", 1)[0].decode(),
        device_caps or capabilities,
    )


def video_nodes_named(camera_name: str) -> list[Path]:
    return [
        node
        for node in sorted(Path("/dev").glob("video*"))
        if (answer := query_capability(node)) is not None and answer[1] == camera_name
    ]


def await_camera(camera_name: str, present: bool, tatolabd: RuntimeProcessUnderTest) -> list[Path]:
    deadline = time.monotonic() + CAMERA_APPEARS_TIMEOUT_SECONDS
    while time.monotonic() < deadline:
        nodes = video_nodes_named(camera_name)
        if bool(nodes) == present:
            return nodes
        time.sleep(CAMERA_POLL_INTERVAL_SECONDS)
    raise AssertionError(
        f"camera {camera_name!r} {'never appeared' if present else 'is still present'}; "
        f"tatolabd's standard error:\n{tatolabd.recent_stderr()}"
    )


def await_capture_capability(video_node: Path, tatolabd: RuntimeProcessUnderTest):
    """Other openers see CAPTURE once the writer is streaming; until the sink
    has queued its first frame the module still answers OUTPUT."""
    deadline = time.monotonic() + CAMERA_APPEARS_TIMEOUT_SECONDS
    answer = None
    while time.monotonic() < deadline:
        answer = query_capability(video_node)
        if answer is not None and answer[2] & V4L2_CAP_VIDEO_CAPTURE:
            return answer
        time.sleep(CAMERA_POLL_INTERVAL_SECONDS)
    raise AssertionError(
        f"{video_node} never announced capture (last answer {answer}); tatolabd's standard "
        f"error:\n{tatolabd.recent_stderr()}"
    )


def read_yuyv_frames(video_node: Path, count: int):
    """Capture `count` frames the way any V4L2 application would: negotiate
    the format the writer set, map the device's buffers, stream, dequeue.

    Returns `(width, height, sizeimage, (colorspace, ycbcr_enc, quantization,
    xfer_func), [(timestamp_ns, flags, bytesused, first_8_bytes)])`.
    """
    fd = os.open(video_node, os.O_RDWR | os.O_NONBLOCK)
    try:
        # `struct v4l2_format` is 208 bytes; the pix union starts at offset 8:
        # width height pixelformat field bytesperline sizeimage colorspace priv flags | ycbcr_enc quantization xfer_func.
        fmt = bytearray(208)
        struct.pack_into("I", fmt, 0, V4L2_BUF_TYPE_VIDEO_CAPTURE)
        struct.pack_into("III", fmt, 8, 0, 0, YUYV)
        fcntl.ioctl(fd, VIDIOC_S_FMT, fmt)
        width, height, pixelformat, _field, _bytesperline, sizeimage = struct.unpack_from(
            "IIIIII", fmt, 8
        )
        colorspace, _priv, _flags, ycbcr_enc, quantization, xfer_func = struct.unpack_from(
            "IIIIII", fmt, 32
        )
        signaled_color = (colorspace, ycbcr_enc, quantization, xfer_func)
        assert pixelformat == YUYV, f"the device set {pixelformat:#x}, not YUYV"

        request = bytearray(struct.pack("IIII4s", 4, V4L2_BUF_TYPE_VIDEO_CAPTURE, V4L2_MEMORY_MMAP, 0, b""))
        fcntl.ioctl(fd, VIDIOC_REQBUFS, request)
        (granted,) = struct.unpack_from("I", request, 0)
        assert granted > 0, "the device granted no capture buffers"

        mappings = []
        for index in range(granted):
            described = bytearray(BUFFER_STRUCT_SIZE)
            struct.pack_into("II", described, 0, index, V4L2_BUF_TYPE_VIDEO_CAPTURE)
            struct.pack_into("I", described, BUFFER_MEMORY_OFFSET, V4L2_MEMORY_MMAP)
            fcntl.ioctl(fd, VIDIOC_QUERYBUF, described)
            (offset,) = struct.unpack_from("I", described, BUFFER_M_OFFSET)
            (length,) = struct.unpack_from("I", described, BUFFER_LENGTH_OFFSET)
            mappings.append(mmap.mmap(fd, length, mmap.MAP_SHARED, mmap.PROT_READ, offset=offset))
            fcntl.ioctl(fd, VIDIOC_QBUF, described)
        fcntl.ioctl(fd, VIDIOC_STREAMON, struct.pack("i", V4L2_BUF_TYPE_VIDEO_CAPTURE))

        frames = []
        deadline = time.monotonic() + READ_TIMEOUT_SECONDS
        try:
            while len(frames) < count and time.monotonic() < deadline:
                dequeued = bytearray(BUFFER_STRUCT_SIZE)
                struct.pack_into("I", dequeued, 4, V4L2_BUF_TYPE_VIDEO_CAPTURE)
                struct.pack_into("I", dequeued, BUFFER_MEMORY_OFFSET, V4L2_MEMORY_MMAP)
                try:
                    fcntl.ioctl(fd, VIDIOC_DQBUF, dequeued)
                except BlockingIOError:
                    time.sleep(0.005)
                    continue
                index, _type, bytesused, flags, _field, tv_sec, tv_usec = struct.unpack_from(
                    "IIIIIqq", dequeued, 0
                )
                frames.append((tv_sec * 1_000_000_000 + tv_usec * 1_000, flags, bytesused, bytes(mappings[index][:8])))
                fcntl.ioctl(fd, VIDIOC_QBUF, dequeued)
        finally:
            fcntl.ioctl(fd, VIDIOC_STREAMOFF, struct.pack("i", V4L2_BUF_TYPE_VIDEO_CAPTURE))
            for mapping in mappings:
                mapping.close()
        return width, height, sizeimage, signaled_color, frames
    finally:
        os.close(fd)


def _add_a_test_pattern_into_virtual_cameras(
    comp_builder: CompBuilder,
    camera_names: "list[str]",
    backend: 'Literal["auto", "v4l2loopback", "pipewire"]',
    width: int = 640,
    height: int = 360,
) -> None:
    """The test pattern presented as one virtual camera per name, each taking `backend`.

    Two cameras from one graph is a second `comp_builder.add` and a second
    `comp_builder.connect`, nothing more. A loopback stream names its backend,
    so a machine without the permission refuses by name rather than quietly
    taking the other backend.
    """
    pattern = comp_builder.add(
        TestPatternSource, input_values={"width": width, "height": height}
    )
    for camera_name in camera_names:
        sink = comp_builder.add(
            VirtualCameraSink, input_values={"name": camera_name, "backend": backend}
        )
        comp_builder.connect(pattern.output("video"), sink.input("video"))


@graph_generator
def a_virtual_camera_sink_alone(comp_builder: CompBuilder) -> None:
    comp_builder.add(VirtualCameraSink)


@graph_generator
def a_test_pattern_into_a_loopback_camera_this_machine_may_refuse(
    comp_builder: CompBuilder,
) -> None:
    _add_a_test_pattern_into_virtual_cameras(comp_builder, [REFUSED_CAMERA_NAME], "v4l2loopback")


@graph_generator
def a_test_pattern_into_a_camera_on_the_pipewire_backend(comp_builder: CompBuilder) -> None:
    _add_a_test_pattern_into_virtual_cameras(
        comp_builder, [PIPEWIRE_BACKEND_CAMERA_NAME], "pipewire"
    )


@graph_generator
def a_test_pattern_into_two_loopback_cameras(comp_builder: CompBuilder) -> None:
    _add_a_test_pattern_into_virtual_cameras(
        comp_builder, [FIRST_LOOPBACK_CAMERA_NAME, SECOND_LOOPBACK_CAMERA_NAME], "v4l2loopback"
    )


@graph_generator
def a_test_pattern_into_a_loopback_camera_read_back_as_yuyv(
    comp_builder: CompBuilder,
) -> None:
    _add_a_test_pattern_into_virtual_cameras(
        comp_builder,
        [FRAMES_CAMERA_NAME],
        "v4l2loopback",
        width=FRAMES_CAMERA_WIDTH,
        height=FRAMES_CAMERA_HEIGHT,
    )


# ---- built-in class semantics (no GPU) -------------------------------------


@pytest.mark.linux_only_capability(reason="VirtualCameraSink is v4l2loopback")
def test_node_name_defaults_to_the_type_name(
    run_project_on_tatolabd_with_no_vulkan_driver: "Callable[..., ProjectRunWithNoVulkanDriverOutcome]",
):
    graph = run_graph_generator(a_virtual_camera_sink_alone)
    assert [node["name"] for node in graph["nodes"]] == ["virtualcamerasink"]

    outcome = run_project_on_tatolabd_with_no_vulkan_driver(graph)
    assert outcome.loaded and outcome.loaded_node_count == 1, outcome.tatolab_run_stderr_text


# ---- without the permission: a refusal by name, and the runtime keeps running


@pytest.mark.linux_only_capability(reason="VirtualCameraSink is v4l2loopback")
@pytest.mark.requires_gpu
@pytest.mark.skipif(
    control_node_is_writable(),
    reason=f"{CONTROL_NODE} is writable here, so the loopback backend opens rather than refusing",
)
def test_without_the_permission_the_sink_refuses_naming_the_verb_and_the_runtime_keeps_running(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
):
    """The complement of the camera tests: on a machine that has not run the
    verb, a sink forced onto the loopback backend opens no camera: its open camera,
    a computed value, fails its build as the device's refusal — missing without
    the module, not permitted without the grant — with the sink's own text naming
    the verb, while the source runs beside it, and the engine shuts down cleanly
    rather than dying."""
    tatolabd = start_tatolabd_running_project(
        run_graph_generator(a_test_pattern_into_a_loopback_camera_this_machine_may_refuse)
    )
    project_id = tatolabd.await_the_latest_project_loaded()
    local_api = tatolabd.local_api_client()

    refusal = local_api.await_the_diagnostic_of_a_node(
        project=project_id,
        node_name=VIRTUAL_CAMERA_SINK_NODE_NAME,
        kind=the_kind_a_refused_loopback_backend_shows(),
        timeout=READINESS_TIMEOUT_SECONDS,
    )
    node_states = local_api.await_every_node_past_setup(
        project=project_id, timeout=READINESS_TIMEOUT_SECONDS
    )
    assert node_states["testpatternsource"] == "Running", (
        f"the source keeps running beside the refused sink: {node_states}"
    )
    words = refusal["words"]
    assert "VirtualCameraSink" in words, refusal
    assert (
        "no permission to create a v4l2loopback camera" in words
        or "the v4l2loopback module is not loaded" in words
    ), refusal
    assert "/dev/v4l2loopback is absent" in words or "not writable by this user" in words, refusal
    assert "tatolab enable-virtual-camera" in words, "the refusal names the one-time verb"
    assert refusal["recovery"] == "wait_while_the_runtime_retries", refusal

    tatolabd.interrupt()
    tatolabd.await_clean_exit()


# ---- the PipeWire backend: a camera where a daemon answers, refused by name elsewhere


def assert_a_pipewiresrc_consumer_reads_frames_from_the_camera() -> None:
    """A GProjecter consumer negotiates the camera's buffers and pulls frames from it."""
    gst_launch = shutil.which("gst-launch-1.0")
    if gst_launch is None:
        pytest.fail("a PipeWire daemon answers but gst-launch-1.0 is not installed to read it")
    consumer = subprocess.run(
        [
            gst_launch, "-q", "pipewiresrc", f"target-object={PIPEWIRE_BACKEND_CAMERA_NODE_NAME}",
            "num-buffers=10", "!", "video/x-raw,format=YUY2", "!", "fakesink",
        ],
        capture_output=True,
        text=True,
        timeout=PIPEWIRE_CONSUMER_TIMEOUT_SECONDS,
        check=False,
    )
    assert consumer.returncode == 0, consumer.stdout + consumer.stderr


def the_pipewire_camera_created_or_its_refusal(
    tatolabd: TatolabdUnderTest, project_id: str
) -> "tuple[str | None, dict[str, object] | None]":
    """The sink's `camera created` line once its camera opens, or its camera's refusal once that
    fails, whichever comes first; past the timeout raises naming both."""
    local_api = tatolabd.local_api_client()
    deadline = time.monotonic() + READINESS_TIMEOUT_SECONDS
    while True:
        created = [
            line for line in tatolabd.stderr_text.splitlines() if CAMERA_CREATED_LINE in line
        ]
        if created:
            return created[0], None
        (listed,) = [listed for listed in local_api.list_open_projects() if listed["project_id"] == project_id]
        for diagnostic in listed["condition"]["diagnostics"]:
            place = diagnostic["place"]
            if (
                diagnostic["kind"]
                in (DEVICE_MISSING_DIAGNOSTIC_KIND, COMPUTED_VALUE_BUILD_FAILED_DIAGNOSTIC_KIND)
                and place.get("node_name") == VIRTUAL_CAMERA_SINK_NODE_NAME
            ):
                return None, diagnostic
        if time.monotonic() >= deadline:
            raise AssertionError(
                f"the sink neither created its camera nor failed to within "
                f"{READINESS_TIMEOUT_SECONDS}s: {listed['condition']}\n{tatolabd.recent_stderr()}"
            )
        time.sleep(CAMERA_POLL_INTERVAL_SECONDS)


@pytest.mark.linux_only_capability(reason="PipeWire is Linux")
@pytest.mark.requires_gpu
def test_the_pipewire_backend_opens_where_a_daemon_answers_and_is_refused_by_name_elsewhere(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
):
    """Where a PipeWire daemon answers the sink creates its camera and a GProjecter
    consumer reads frames from it; where none does — a CI container — its open camera,
    a computed value, fails its build as its session missing, naming the backend and why,
    and the source keeps running beside it."""
    tatolabd = start_tatolabd_running_project(
        run_graph_generator(a_test_pattern_into_a_camera_on_the_pipewire_backend)
    )
    project_id = tatolabd.await_the_latest_project_loaded()

    created, refusal = the_pipewire_camera_created_or_its_refusal(tatolabd, project_id)
    node_states = tatolabd.local_api_client().await_every_node_past_setup(
        project=project_id, timeout=READINESS_TIMEOUT_SECONDS
    )
    assert node_states["testpatternsource"] == "Running", node_states
    if created is not None:
        assert "pipewire" in created, created
        assert_a_pipewiresrc_consumer_reads_frames_from_the_camera()
        tatolabd.await_stderr_containing("first frame presented")
    else:
        assert refusal is not None
        assert refusal["kind"] == DEVICE_MISSING_DIAGNOSTIC_KIND, refusal
        words = str(refusal["words"])
        assert "the PipeWire camera backend is not available" in words, refusal
        assert f'"{PIPEWIRE_BACKEND_CAMERA_NAME}"' in words, refusal

    tatolabd.interrupt()
    tatolabd.await_clean_exit()


# ---- a camera other applications see (GPU + the loopback permission) -------


@pytest.mark.linux_only_capability(reason="VirtualCameraSink is v4l2loopback")
@pytest.mark.requires_gpu
@needs_the_loopback_permission
def test_a_camera_appears_while_the_graph_runs_and_is_gone_after_shutdown(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
):
    camera_name = FIRST_LOOPBACK_CAMERA_NAME
    second_name = SECOND_LOOPBACK_CAMERA_NAME
    assert not video_nodes_named(camera_name), "a stale camera carries this run's name"

    tatolabd = start_tatolabd_running_project(
        run_graph_generator(a_test_pattern_into_two_loopback_cameras)
    )
    tatolabd.local_api_client().await_every_node_running(
        project=tatolabd.await_the_latest_project_loaded(),
        timeout=READINESS_TIMEOUT_SECONDS,
    )
    first = await_camera(camera_name, present=True, tatolabd=tatolabd)
    second = await_camera(second_name, present=True, tatolabd=tatolabd)
    assert len(first) == 1 and len(second) == 1, "two sinks are exactly two cameras"
    assert first != second

    driver, card, capabilities = await_capture_capability(first[0], tatolabd)
    assert driver == "v4l2 loopback"
    assert card == camera_name
    assert capabilities & V4L2_CAP_VIDEO_CAPTURE, "readers see a capture device"
    assert not capabilities & V4L2_CAP_VIDEO_OUTPUT, (
        "capture-only to readers — the mode Chromium's enumerator lists"
    )

    tatolabd.interrupt()
    tatolabd.await_clean_exit()
    assert not video_nodes_named(camera_name), (
        f"the camera outlived its node:\n{tatolabd.recent_stderr()}"
    )
    assert not video_nodes_named(second_name)


@pytest.mark.linux_only_capability(reason="VirtualCameraSink is v4l2loopback")
@pytest.mark.requires_gpu
@needs_the_loopback_permission
def test_frames_reach_the_loopback_device_and_read_back_as_yuyv(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
):
    camera_name = FRAMES_CAMERA_NAME
    width, height = FRAMES_CAMERA_WIDTH, FRAMES_CAMERA_HEIGHT
    tatolabd = start_tatolabd_running_project(
        run_graph_generator(a_test_pattern_into_a_loopback_camera_read_back_as_yuyv)
    )
    tatolabd.local_api_client().await_every_node_running(
        project=tatolabd.await_the_latest_project_loaded(),
        timeout=READINESS_TIMEOUT_SECONDS,
    )
    (node,) = await_camera(camera_name, present=True, tatolabd=tatolabd)
    await_capture_capability(node, tatolabd)

    read_started_ns = time.monotonic_ns()
    got_width, got_height, sizeimage, signaled_color, frames = read_yuyv_frames(
        node, FRAMES_TO_READ
    )
    read_finished_ns = time.monotonic_ns()

    # The test pattern publishes sRGB primaries and transfer at full range; the
    # kernel encodes with that resolved description and the device must say
    # so on every axis — a reader that derives limited range from the
    # colorspace would stretch the picture.
    assert signaled_color == (
        V4L2_COLORSPACE_SRGB,
        V4L2_YCBCR_ENC_601,
        V4L2_QUANTIZATION_FULL_RANGE,
        V4L2_XFER_FUNC_SRGB,
    ), f"the device signals {signaled_color}"

    assert (got_width, got_height) == (width, height), "the device format is the frame's extent"
    assert sizeimage == width * height * 2, "YUYV: two bytes a pixel"
    assert len(frames) == FRAMES_TO_READ, (
        f"read {len(frames)} frames; tatolabd's standard error:\n{tatolabd.recent_stderr()}"
    )
    stamps = [stamp for stamp, _flags, _used, _head in frames]
    assert stamps == sorted(stamps) and len(set(stamps)) == len(stamps), (
        f"frame stamps advance: {stamps}"
    )
    for stamp, flags, bytesused, head in frames:
        assert flags & V4L2_BUF_FLAG_TIMESTAMP_COPY, "the writer's stamp is passed through"
        assert bytesused == sizeimage, "every frame is a whole picture"
        # Monotonic and current: the stamp names an instant inside this read,
        # give or take the source's publishing lead.
        assert read_started_ns - 5_000_000_000 < stamp < read_finished_ns + 5_000_000_000, (
            f"stamp {stamp} is not in the monotonic epoch this process reads"
        )
        # The pattern's left-most bar is white: at full range that is Y = 255
        # with neutral chroma, so the first macropixel is a known value.
        y0, u, y1, v = head[0], head[1], head[2], head[3]
        assert y0 >= 250 and y1 >= 250, f"white bar luma {y0},{y1}"
        assert abs(u - 128) <= 3 and abs(v - 128) <= 3, f"white bar chroma {u},{v}"

    tatolabd.interrupt()
    tatolabd.await_clean_exit()
