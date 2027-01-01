# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`VirtualCameraSink`: video frames in, a camera any application can select out.

Each instance is one camera that exists only while its node runs, created when the
node starts and removed when it stops: a USB camera plugged in and pulled out
from every other application's point of view. The engine converts each RGBA
frame into a YUYV pixel buffer on the GPU, and the sink copies it once into the
camera's next free buffer.

Two backends carry the camera. v4l2loopback is a `/dev/video*` device every
application sees; the sink never loads the module, writes a udev rule or asks
for elevation, so without write access to the module's control node that backend
refuses, naming `tatolab enable-virtual-camera`, the one-time command that
grants it. PipeWire is a `Video/Source` node portal-based applications select,
needing no kernel module and no grant. `auto` takes v4l2loopback where it is
permitted and PipeWire otherwise.

macOS has one backend, `coremediaio`: Tato Studio Camera, the Camera Extension the
app's runtime helper carries, which every application lists as a camera. The
person allows it once in System Settings; until then the backend refuses, saying
where. An instance with no `name` feeds Tato Studio Camera itself; one with a
`name` feeds a camera of that name the extension adds, so each named instance is
its own camera. Two instances feeding one camera are refused.

Windows has one backend, `directshow`: Tato Studio Camera, a DirectShow camera
`tatolab enable-virtual-camera` registers once, with no elevation. Windows lists it
whether or not a project shows on it, with a still card while none does. It is one
camera, so an instance with a `name` is refused, as is a second instance.
"""

from __future__ import annotations

import ctypes
import sys
import threading
from typing import Annotated, Callable, Literal, NoReturn

from tatolab.sdk import (
    Description,
    FormerlyNamed,
    DeviceRefused,
    WhyTheDeviceRefused,
    GpuSurfaceHandle,
    Texture,
    Input,
    InputPin,
    PinControl,
    RuntimeContextFullAccess,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    computed,
    log,
    node,
    performance,
)

from ._virtualcamera_native import HostCameraBackend
from .host_camera_presentation import HostCameraPresentation
from .upstream_frame_rate import (
    FirstFrameOfAnExtentAwaitingItsRate,
    frames_per_second_between,
)
from .v4l2_color_fields import color_without_a_label_of, yuyv_picture_color_of
from .v4l2_loopback_output_device import (
    UDEV_GRANT_DEADLINE_SECONDS,
    YUYV_BYTES_PER_PIXEL,
    StreamingOutputFormat,
    V4l2LoopbackOutputDevice,
    yuyv_picture_byte_count_or_none,
)
from .v4l2loopback_control_node import (
    ENABLE_VIRTUAL_CAMERA_VERB,
    V4L2LOOPBACK_CONTROL_NODE_PATH,
    ControlNodeAccess,
    V4l2LoopbackControlNode,
    V4l2LoopbackControlNodeOnDisk,
    create_or_reclaim_device_then,
    raised_as_its_errno_says,
    removal_was_refused_because_a_reader_holds_the_device,
)
from .virtual_camera_naming import (
    TheNodeAVirtualCameraIsNamedFor,
    camera_name_for,
    configured_camera_name_or_none,
)

__all__ = ["VirtualCameraSink"]

VIRTUAL_CAMERA_SINK_NODE_NAME = "VirtualCameraSink"

VIDEO_INPUT_PORT_NAME = "video"

FRAMES_BETWEEN_PROGRESS_REPORTS = 300
"""Written frames are logged at the first and then at every this many."""

DROPPED_FRAMES_BETWEEN_REPORTS = 300
"""A count of dropped or failed frames is logged at its first and then at every this many."""

VirtualCameraBackendName = Literal[
    "auto", "v4l2loopback", "pipewire", "coremediaio", "directshow"
]

VirtualCameraBackendTaken = Literal["v4l2loopback", "pipewire", "coremediaio", "directshow"]

LINUX_BACKENDS: "tuple[VirtualCameraBackendTaken, ...]" = ("v4l2loopback", "pipewire")

MACOS_BACKEND: VirtualCameraBackendTaken = "coremediaio"

WINDOWS_BACKEND: VirtualCameraBackendTaken = "directshow"

TATO_STUDIO_CAMERA_BACKENDS = (MACOS_BACKEND, WINDOWS_BACKEND)
"""The backends that present Tato Studio Camera, each its platform's only one."""

TATO_STUDIO_CAMERA_NAME = "Tato Studio Camera"
"""The camera macOS's and Windows's backends present for an instance with no `name`."""


def configured_name_or_tato_studio_camera(configured_name: "str | None") -> str:
    """The configured name cut to the label's capacity, else Tato Studio Camera."""
    return configured_camera_name_or_none(configured_name) or TATO_STUDIO_CAMERA_NAME


def backends_and_platform_name_of(
    platform: str,
) -> "tuple[tuple[VirtualCameraBackendTaken, ...], str]":
    """The backends `platform`, a `sys.platform`, has, and its name in a sentence."""
    if platform == "darwin":
        return (MACOS_BACKEND,), "macOS"
    if platform == "win32":
        return (WINDOWS_BACKEND,), "Windows"
    if platform.startswith("linux"):
        return LINUX_BACKENDS, "Linux"
    return (), platform


def virtual_camera_backend_taken(
    backend: VirtualCameraBackendName, access: ControlNodeAccess, platform: str = sys.platform
) -> VirtualCameraBackendTaken:
    """The backend one instance takes: the one named, or for `auto` the platform's.

    `auto` on macOS and Windows is Tato Studio Camera; on Linux it is the loopback backend
    where it is permitted and PipeWire otherwise.
    """
    if backend != "auto":
        return backend
    platform_backends, _ = backends_and_platform_name_of(platform)
    if len(platform_backends) == 1:
        return platform_backends[0]
    return "v4l2loopback" if access is ControlNodeAccess.WRITABLE else "pipewire"


def backend_refusal_for_the_platform_or_none(
    camera_name: str, backend: VirtualCameraBackendTaken, platform: str = sys.platform
) -> "str | None":
    """Why the backend taken does not exist on this platform, or `None` where it does."""
    platform_backends, platform_name = backends_and_platform_name_of(platform)
    if backend in platform_backends:
        return None
    if not platform_backends:
        return (
            f'{VIRTUAL_CAMERA_SINK_NODE_NAME} "{camera_name}": a virtual camera is Linux\'s, '
            f"macOS's and Windows's; this machine runs {platform_name}"
        )
    backends_to_take = ", ".join(f"`{platform_backend}`" for platform_backend in platform_backends)
    return (
        f'{VIRTUAL_CAMERA_SINK_NODE_NAME} "{camera_name}": {platform_name} has no {backend} '
        f"backend; take {backends_to_take} or `auto`"
    )


def loopback_backend_refusal_or_none(
    camera_name: str, access: ControlNodeAccess
) -> "DeviceRefused | None":
    """Why the loopback backend will not open for one instance, or `None` where it opens: its
    control node missing while the module is not loaded, or not permitted to this user."""
    if access is ControlNodeAccess.WRITABLE:
        return None
    if access is ControlNodeAccess.ABSENT:
        why: WhyTheDeviceRefused = "missing"
        refused = "the v4l2loopback module is not loaded"
    else:
        why = "not_permitted"
        refused = "no permission to create a v4l2loopback camera"
    return DeviceRefused(
        why,
        f'{VIRTUAL_CAMERA_SINK_NODE_NAME} "{camera_name}": {refused}: '
        f"{V4L2LOOPBACK_CONTROL_NODE_PATH} is {access.value}. Run "
        f"`{ENABLE_VIRTUAL_CAMERA_VERB}` once (it asks for your password), then re-run.",
    )


def neither_backend_opens_refusal(
    camera_name: str, loopback_refusal: DeviceRefused, pipewire_refusal: str
) -> DeviceRefused:
    """Why `auto` takes no backend: both refusals, in their own words, refused for the loopback
    backend's reason, since the verb it names opens that backend."""
    return DeviceRefused(
        loopback_refusal.why,
        f'{VIRTUAL_CAMERA_SINK_NODE_NAME} "{camera_name}": neither camera backend opens. '
        f"{loopback_refusal.words} The PipeWire backend was refused too: {pipewire_refusal}",
    )


PICTURES_WRITTEN = "pictures written"
PICTURES_LOST = "pictures lost"
#: Told by the PipeWire backend alone: the others are not told whether a program is watching.
PICTURES_NOBODY_WATCHED = "pictures nobody watched"


class _LatchedRefusal(Exception):
    """A frame the camera can never carry; every later frame is dropped."""


class VirtualCamera:
    """One camera a `VirtualCameraSink` presents, from its opening to its close.

    A frame and a close may come from two threads: the frame thread presents while the
    node's worker opens the camera that replaces this one, so each holds the camera's lock.
    """

    def __init__(
        self,
        name: "str | None",
        backend: VirtualCameraBackendName,
        named_for: TheNodeAVirtualCameraIsNamedFor,
        module_host_table: object,
        control_node: V4l2LoopbackControlNode,
    ) -> None:
        self._lock = threading.Lock()
        self._backend: VirtualCameraBackendName = backend
        self._control_node = control_node
        self._configured_name = name
        self._camera_name = camera_name_for(name, named_for)
        self._device: "V4l2LoopbackOutputDevice | None" = None
        self._host_camera: "HostCameraPresentation | None" = None
        self._host_backend_taken: "VirtualCameraBackendTaken | None" = None
        self._streaming: "StreamingOutputFormat | None" = None
        self._first_frame_awaiting_its_rate: "FirstFrameOfAnExtentAwaitingItsRate | None" = (
            None
        )
        self._yuyv_pixel_buffer: "GpuSurfaceHandle | None" = None
        self._latched_refusal: "str | None" = None
        self._frames_written = 0
        self._frames_dropped_every_buffer_queued = 0
        self._frames_dropped_no_consumer_is_watching = 0
        self._frames_dropped_under_refusal = 0
        self._frames_that_failed_to_write = 0
        self._open(module_host_table)
        performance.report_value(PICTURES_WRITTEN, 0)
        performance.report_value(PICTURES_LOST, 0)
        if self._host_backend_taken == "pipewire":
            performance.report_value(PICTURES_NOBODY_WATCHED, 0)

    def _open(self, module_host_table: object) -> None:
        access = self._control_node.access()
        backend_taken = virtual_camera_backend_taken(self._backend, access)
        platform_refusal = backend_refusal_for_the_platform_or_none(self._camera_name, backend_taken)
        if platform_refusal is not None:
            self._refuse_to_open(platform_refusal, access)
        if backend_taken in TATO_STUDIO_CAMERA_BACKENDS:
            self._open_the_host_camera(module_host_table, backend_taken, access, None)
            return
        loopback_refusal = loopback_backend_refusal_or_none(self._camera_name, access)
        if backend_taken == "v4l2loopback":
            if loopback_refusal is not None:
                self._refuse_to_open(loopback_refusal, access)
            self._device = create_or_reclaim_device_then(
                self._control_node, self._camera_name, self._open_the_created_device
            )
            return
        self._open_the_host_camera(module_host_table, backend_taken, access, loopback_refusal)

    def _open_the_host_camera(
        self,
        module_host_table: object,
        backend_taken: VirtualCameraBackendTaken,
        access: ControlNodeAccess,
        loopback_refusal: "DeviceRefused | None",
    ) -> None:
        if backend_taken in TATO_STUDIO_CAMERA_BACKENDS:
            self._camera_name = configured_name_or_tato_studio_camera(self._configured_name)
        try:
            host_camera_backend = HostCameraBackend(module_host_table, self._camera_name)
        except DeviceRefused as host_refusal:
            if self._backend == "auto" and loopback_refusal is not None:
                self._refuse_to_open(
                    neither_backend_opens_refusal(
                        self._camera_name, loopback_refusal, str(host_refusal)
                    ),
                    access,
                )
            self._refuse_to_open(host_refusal, access)
        except RuntimeError as host_failure:
            self._refuse_to_open(str(host_failure), access)
        self._host_camera = HostCameraPresentation(
            host_camera_backend,
            color_without_a_label_of
            if backend_taken == WINDOWS_BACKEND
            else yuyv_picture_color_of,
        )
        self._host_backend_taken = backend_taken
        if backend_taken in TATO_STUDIO_CAMERA_BACKENDS:
            reason = f"{backend_taken} is this platform's one backend"
        elif self._backend == backend_taken:
            reason = f"backend is {backend_taken}"
        else:
            reason = f"{V4L2LOOPBACK_CONTROL_NODE_PATH} is {access.value}, so auto took PipeWire"
        log.info(
            f"{VIRTUAL_CAMERA_SINK_NODE_NAME}: camera created",
            camera=self._camera_name,
            backend=backend_taken,
            reason=reason,
        )

    def _refuse_to_open(
        self, refusal: "str | DeviceRefused", access: ControlNodeAccess
    ) -> NoReturn:
        """Log `refusal` and raise it: a device's refusal as itself, so the node shows the
        device's kind, and any other as the sink's own error."""
        log.error(
            str(refusal),
            camera=self._camera_name,
            backend=self._backend,
            control_node=access.value,
        )
        if isinstance(refusal, DeviceRefused):
            raise refusal
        raise RuntimeError(refusal)

    def present(self, ctx: RuntimeContextLimitedAccess, frame: Texture) -> None:
        """Present one frame as the camera's next picture; a closed camera drops it."""
        with self._lock:
            if self._host_camera is None and self._device is None:
                return
            self._present_under_the_lock(ctx, frame)

    def _present_under_the_lock(self, ctx: RuntimeContextLimitedAccess, frame: Texture) -> None:
        if self._latched_refusal is not None:
            self._frames_dropped_under_refusal += 1
            self._show_the_pictures_lost()
            return
        try:
            if self._host_camera is not None:
                self._present_one_frame_to_the_host_camera(ctx, self._host_camera, frame)
            else:
                self._present_one_frame(ctx, frame)
        except _LatchedRefusal as refusal:
            self._latched_refusal = str(refusal)
            self._frames_dropped_under_refusal += 1
            self._show_the_pictures_lost()
            log.error(
                f"{VIRTUAL_CAMERA_SINK_NODE_NAME}: every later frame is dropped: {refusal}",
                camera=self._camera_name,
            )

    def close(self) -> None:
        """Remove the camera; a second close does nothing."""
        with self._lock:
            self._close_under_the_lock()

    def _close_under_the_lock(self) -> None:
        host_camera = self._host_camera
        self._host_camera = None
        if host_camera is not None:
            host_camera.close()
            log.info(
                f"{VIRTUAL_CAMERA_SINK_NODE_NAME}: close — camera removed",
                camera=self._camera_name,
                backend=self._host_backend_taken,
                frames_written=self._frames_written,
                frames_dropped_no_consumer_is_watching=self._frames_dropped_no_consumer_is_watching,
                frames_dropped_every_buffer_queued=self._frames_dropped_every_buffer_queued,
                frames_dropped_under_refusal=self._frames_dropped_under_refusal,
                frames_that_failed_to_write=self._frames_that_failed_to_write,
            )
            return
        device = self._device
        self._device = None
        if device is None:
            return
        if self._streaming is not None:
            try:
                device.stop_streaming_and_release_buffers(self._streaming)
            except RuntimeError as refusal:
                log.warn(
                    f"{VIRTUAL_CAMERA_SINK_NODE_NAME}: close — {refusal}",
                    camera=self._camera_name,
                )
            self._streaming = None
        self._close_the_yuyv_pixel_buffer()
        device.close()
        try:
            self._control_node.remove_device(device.device_number)
        except OSError as refusal:
            if removal_was_refused_because_a_reader_holds_the_device(refusal):
                log.warn(
                    f"{VIRTUAL_CAMERA_SINK_NODE_NAME}: close — a reader still holds the "
                    "camera, so the device is left in place and reclaimed by name at the next opening",
                    camera=self._camera_name,
                    device=device.path,
                )
            else:
                log.warn(
                    f"{VIRTUAL_CAMERA_SINK_NODE_NAME}: close — the device could not be "
                    "removed and is left for the next opening to reclaim",
                    camera=self._camera_name,
                    device=device.path,
                    error=str(refusal),
                )
            return
        log.info(
            f"{VIRTUAL_CAMERA_SINK_NODE_NAME}: close — camera removed",
            camera=self._camera_name,
            device=device.path,
            frames_written=self._frames_written,
            frames_dropped_every_buffer_queued=self._frames_dropped_every_buffer_queued,
            frames_dropped_under_refusal=self._frames_dropped_under_refusal,
            frames_that_failed_to_write=self._frames_that_failed_to_write,
        )

    def _open_the_created_device(
        self, device_number: int, reclaimed: bool
    ) -> V4l2LoopbackOutputDevice:
        try:
            device = V4l2LoopbackOutputDevice.open_awaiting_udev_grant(device_number)
        except OSError as refusal:
            raise raised_as_its_errno_says(
                f'{VIRTUAL_CAMERA_SINK_NODE_NAME} "{self._camera_name}": /dev/video{device_number} '
                f"was created but could not be opened within {UDEV_GRANT_DEADLINE_SECONDS:g} s: "
                f"{refusal}",
                refusal,
            ) from refusal
        log.info(
            f"{VIRTUAL_CAMERA_SINK_NODE_NAME}: camera created",
            camera=self._camera_name,
            backend="v4l2loopback",
            reason=(
                "a device carrying this camera's name was left behind and is reclaimed"
                if reclaimed
                else "the control node is writable, so the sink created its own device"
            ),
            device=device.path,
            driver=device.driver_name() or "?",
            module_version=self._control_node.module_version() or "?",
        )
        return device

    def _present_one_frame(
        self, ctx: RuntimeContextLimitedAccess, frame: Texture
    ) -> None:
        if yuyv_picture_byte_count_or_none(frame.width, frame.height) is None:
            raise _LatchedRefusal(
                f"a {frame.width}x{frame.height} frame cannot be a YUYV camera picture — the "
                "width must be even and both dimensions non-zero, within a frame the device "
                "can size"
            )
        device = self._device
        if device is None:
            return
        streaming = self._streaming_format_for(ctx, device, frame)
        if streaming is None:
            return
        device.reclaim_dequeued_buffers(streaming)
        buffer = streaming.next_free_buffer()
        if buffer is None:
            self._count_a_frame_dropped_with_every_buffer_queued()
            return
        try:
            self._write_the_frame_into(ctx, streaming, buffer.address, frame)
            device.queue_buffer(streaming, buffer, frame.timestamp_ns)
        except RuntimeError as failure:
            self._count_a_frame_that_failed_to_write(failure)
            return
        self._count_a_written_frame(frame)

    def _show_the_pictures_lost(self) -> None:
        performance.report_value(
            PICTURES_LOST,
            self._frames_dropped_every_buffer_queued
            + self._frames_that_failed_to_write
            + self._frames_dropped_under_refusal,
        )

    def _count_a_frame_dropped_with_every_buffer_queued(self) -> None:
        self._frames_dropped_every_buffer_queued += 1
        self._show_the_pictures_lost()
        if (
            self._frames_dropped_every_buffer_queued - 1
        ) % DROPPED_FRAMES_BETWEEN_REPORTS == 0:
            log.warn(
                f"{VIRTUAL_CAMERA_SINK_NODE_NAME}: a frame arrived with every buffer queued",
                camera=self._camera_name,
                frames_dropped_every_buffer_queued=self._frames_dropped_every_buffer_queued,
            )

    def _count_a_frame_that_failed_to_write(self, failure: RuntimeError) -> None:
        self._frames_that_failed_to_write += 1
        self._show_the_pictures_lost()
        if (
            self._frames_that_failed_to_write - 1
        ) % DROPPED_FRAMES_BETWEEN_REPORTS == 0:
            log.warn(
                f"{VIRTUAL_CAMERA_SINK_NODE_NAME}: a frame could not be written to the camera",
                camera=self._camera_name,
                frames_that_failed_to_write=self._frames_that_failed_to_write,
                error=str(failure),
            )

    def _present_one_frame_to_the_host_camera(
        self,
        ctx: RuntimeContextLimitedAccess,
        host_camera: HostCameraPresentation,
        frame: Texture,
    ) -> None:
        if yuyv_picture_byte_count_or_none(frame.width, frame.height) is None:
            raise _LatchedRefusal(
                f"a {frame.width}x{frame.height} frame cannot be a YUYV camera picture — the "
                "width must be even and both dimensions non-zero"
            )
        failure = host_camera.failure_that_ended_the_camera()
        if failure is not None:
            raise _LatchedRefusal(f"the camera went away: {failure}")
        previous_extent = host_camera.offered_extent
        try:
            if (
                host_camera.offer_the_extent_of(ctx, frame)
                and previous_extent is not None
            ):
                log.info(
                    f"{VIRTUAL_CAMERA_SINK_NODE_NAME}: upstream extent changed — the camera "
                    "offers the new one; readers re-negotiate",
                    camera=self._camera_name,
                    from_extent=f"{previous_extent[0]}x{previous_extent[1]}",
                    to_extent=f"{frame.width}x{frame.height}",
                )
        except RuntimeError as refusal:
            raise _LatchedRefusal(
                f"the camera could not be configured for the frame: {refusal}"
            ) from refusal
        try:
            presentation = host_camera.present(ctx, frame)
        except RuntimeError as failure_to_write:
            self._count_a_frame_that_failed_to_write(failure_to_write)
            return
        if presentation == "published":
            self._count_a_written_frame(frame)
        elif presentation == "no_consumer_is_watching":
            self._frames_dropped_no_consumer_is_watching += 1
            performance.report_value(
                PICTURES_NOBODY_WATCHED, self._frames_dropped_no_consumer_is_watching
            )
        else:
            self._count_a_frame_dropped_with_every_buffer_queued()

    def _streaming_format_for(
        self,
        ctx: RuntimeContextLimitedAccess,
        device: V4l2LoopbackOutputDevice,
        frame: Texture,
    ) -> "StreamingOutputFormat | None":
        streaming = self._streaming
        if streaming is not None and streaming.matches(frame.width, frame.height):
            return streaming
        if streaming is not None:
            log.info(
                f"{VIRTUAL_CAMERA_SINK_NODE_NAME}: upstream extent changed — re-negotiating the "
                "device format; readers reopen as for a camera re-plugged",
                camera=self._camera_name,
                from_extent=f"{streaming.width}x{streaming.height}",
                to_extent=f"{frame.width}x{frame.height}",
            )
            self._streaming = None
            self._close_the_yuyv_pixel_buffer()
            try:
                device.stop_streaming_and_release_buffers(streaming)
            except RuntimeError as refusal:
                raise _LatchedRefusal(
                    f"the device could not be reconfigured: {refusal}"
                ) from refusal
        first_frame = self._first_frame_awaiting_its_rate
        if first_frame is None or not first_frame.is_the_extent_of(frame.width, frame.height):
            self._first_frame_awaiting_its_rate = FirstFrameOfAnExtentAwaitingItsRate(
                frame.width, frame.height, frame.timestamp_ns
            )
            return None
        self._first_frame_awaiting_its_rate = None
        frames_per_second = frames_per_second_between(
            first_frame.timestamp_ns, frame.timestamp_ns
        )
        try:
            streaming = device.negotiate_format_and_start_streaming(
                frame.width,
                frame.height,
                frames_per_second,
                yuyv_picture_color_of(frame.color),
                self._camera_name,
            )
            self._yuyv_pixel_buffer = ctx.gpu_limited_access.acquire_pixel_buffer(
                frame.width, frame.height, "yuyv"
            )
        except RuntimeError as refusal:
            raise _LatchedRefusal(
                f"the device could not be configured for the frame: {refusal}"
            ) from refusal
        self._streaming = streaming
        return streaming

    def _write_the_frame_into(
        self,
        ctx: RuntimeContextLimitedAccess,
        streaming: StreamingOutputFormat,
        device_buffer_address: int,
        frame: Texture,
    ) -> None:
        yuyv_pixel_buffer = self._yuyv_pixel_buffer
        if yuyv_pixel_buffer is None:
            raise RuntimeError("no YUYV pixel buffer is held for the device's format")
        ctx.gpu_limited_access.convert_surface_into(
            frame.surface_id, yuyv_pixel_buffer, streaming.yuyv_picture_color
        )
        yuyv_pixel_buffer.lock(read_only=True)
        try:
            pixel_buffer_address = yuyv_pixel_buffer.base_address
            if pixel_buffer_address is None:
                raise RuntimeError("the YUYV pixel buffer opened no host mapping")
            copy_rows_between(
                source_address=pixel_buffer_address,
                source_bytes_per_row=yuyv_pixel_buffer.bytes_per_row,
                destination_address=device_buffer_address,
                destination_bytes_per_row=streaming.bytesperline,
                row_byte_count=streaming.width * YUYV_BYTES_PER_PIXEL,
                row_count=streaming.height,
            )
        finally:
            yuyv_pixel_buffer.unlock()

    def _count_a_written_frame(self, frame: Texture) -> None:
        self._frames_written += 1
        performance.report_value(PICTURES_WRITTEN, self._frames_written)
        if self._frames_written == 1:
            log.info(
                f"{VIRTUAL_CAMERA_SINK_NODE_NAME}: first frame presented",
                camera=self._camera_name,
                width=frame.width,
                height=frame.height,
            )
        elif self._frames_written % FRAMES_BETWEEN_PROGRESS_REPORTS == 0:
            log.info(
                f"{VIRTUAL_CAMERA_SINK_NODE_NAME}: progress",
                camera=self._camera_name,
                frames_written=self._frames_written,
                frames_dropped_every_buffer_queued=self._frames_dropped_every_buffer_queued,
            )

    def _close_the_yuyv_pixel_buffer(self) -> None:
        if self._yuyv_pixel_buffer is not None:
            self._yuyv_pixel_buffer.close()
            self._yuyv_pixel_buffer = None


@node.meta(
    description=(
        "Presents video frames as a virtual camera any application can select: on Linux one "
        "v4l2loopback or PipeWire camera per instance, created when the node starts and removed "
        "when it stops; on macOS Tato Studio Camera, or a camera of the instance's name; on "
        "Windows Tato Studio Camera"
    ),
)
@node(scheduling="high")
def VirtualCameraSink(
    *,
    name: Input[
        Annotated[
            str | None,
            Description(
                "The camera's name in every picker. Unset: on Linux `StreamLib Camera` plus a "
                "short id that is unique per node and project and stable across runs of the "
                "project; on macOS and Windows Tato Studio Camera, the only name Windows has."
            ),
        ]
    ] = Input(None),
    backend: Input[
        Annotated[
            VirtualCameraBackendName,
            FormerlyNamed("door"),
            Description(
                "How the camera is delivered: `v4l2loopback` a `/dev/video*` camera every application "
                "sees, `pipewire` a PipeWire camera portal-based applications select, "
                "`coremediaio` Tato Studio Camera on macOS, `directshow` Tato Studio Camera on "
                "Windows, `auto` the platform's: on Linux the "
                "loopback backend where it is permitted and PipeWire otherwise."
            ),
        ]
    ] = Input("auto"),
    video: InputPin[
        Annotated[
            Texture,
            StreamDelivery("newest"),
            PinControl("preview"),
            Description("Video frames to present as the camera's picture"),
        ]
    ],
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Each frame's picture, converted to YUYV, as the camera's next picture.

    The open camera is a computed value: a change to the name or the backend removes the camera
    and creates it again while the project plays. A camera that fails to open shows on the
    node, and frames are dropped until the next change.

    The camera's format follows the extent and color of the first frame of
    each extent, and its frame interval follows the interval from that frame to
    the next, so a loopback camera starts on the second frame. An extent change
    re-negotiates the format, which readers see as the camera re-plugged.
    A frame of odd width, or one the camera refuses to be configured for,
    drops every later frame. A loopback device a reader still holds when the camera is
    removed is left in place and reclaimed by its name when it is next created.
    """
    named_for = TheNodeAVirtualCameraIsNamedFor(
        project_directory=ctx.project_directory,
        project_id=ctx.project_id,
        node_name=ctx.node_name or VIRTUAL_CAMERA_SINK_NODE_NAME,
    )
    module_host_table = ctx.open_module_host_table()
    control_node = V4l2LoopbackControlNodeOnDisk()
    open_now: "list[VirtualCamera]" = []

    def open_the_camera() -> VirtualCamera:
        # The camera this one replaces is removed first, so a loopback device carrying its
        # name is never reclaimed while the old camera still writes to it.
        while open_now:
            open_now.pop().close()
        camera = VirtualCamera(name.get(), backend.get(), named_for, module_host_table, control_node)
        open_now.append(camera)
        return camera

    camera = computed(open_the_camera)

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        frame = video.read()
        if frame is None:
            return
        camera.get().present(ctx, frame)

    return each_frame


def copy_rows_between(
    *,
    source_address: int,
    source_bytes_per_row: int,
    destination_address: int,
    destination_bytes_per_row: int,
    row_byte_count: int,
    row_count: int,
) -> None:
    """Copy `row_count` rows of `row_byte_count` bytes, in one move where both sides are packed alike."""
    if source_bytes_per_row == destination_bytes_per_row == row_byte_count:
        ctypes.memmove(destination_address, source_address, row_byte_count * row_count)
        return
    for row_index in range(row_count):
        ctypes.memmove(
            destination_address + row_index * destination_bytes_per_row,
            source_address + row_index * source_bytes_per_row,
            row_byte_count,
        )
