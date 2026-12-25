# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The native half of `tatolab-camera`, as the wheel's Python sees it."""

import sys
from typing import final

if sys.platform == "linux":
    __all__ = [
        "CameraCaptureClosed",
        "V4l2ZeroCopyCameraCapture",
        "list_v4l2_capture_devices",
        "monotonic_now_ns",
        "refuse_a_color_space_the_table_lacks",
    ]

    @final
    class V4l2ZeroCopyCameraCapture:
        """A camera publishing Image frames on a lent output port from a thread this wheel owns.

        Opening a camera another capture in this process holds closes that capture first.
        """

        def __new__(
            cls,
            module_host_table: object,
            video_output_port: str,
            device_path: str | None,
            max_width: int,
            max_height: int,
            output_pool_rotation_depth: int,
            input_color_space: str | None = None,
        ) -> V4l2ZeroCopyCameraCapture:
            """Open the camera and adopt its buffers; publishing on `video_output_port` waits for `start`.

            `module_host_table` is what `ctx.open_module_host_table(output_ports=[video_output_port])`
            returns.
            """
        @property
        def device_path(self) -> str: ...
        @property
        def card_name(self) -> str: ...
        @property
        def fourcc(self) -> str:
            """`NV12` or `YUYV`."""
        @property
        def width(self) -> int: ...
        @property
        def height(self) -> int: ...
        @property
        def bytes_per_line(self) -> int: ...
        @property
        def nominal_frames_per_second(self) -> int | None: ...
        @property
        def colour_primaries(self) -> str | None: ...
        @property
        def color_transfer(self) -> str | None: ...
        @property
        def color_matrix(self) -> str | None: ...
        @property
        def color_range(self) -> str | None: ...
        def start(self) -> None:
            """Stream on and publish every frame from the capture thread.

            Raises `CameraCaptureClosed` once closed, or once a later capture of the camera took
            it over.
            """
        def close(self) -> None:
            """Stop streaming and release the device. Idempotent."""

    def list_v4l2_capture_devices() -> list[tuple[str, str]]:
        """Every `/dev/video*` node that reports video capture, as `(path, card name)`."""

if sys.platform == "darwin":
    __all__ = [
        "AvFoundationZeroCopyCameraCapture",
        "CameraCaptureClosed",
        "list_avfoundation_capture_devices",
        "monotonic_now_ns",
        "refuse_a_color_space_the_table_lacks",
    ]

    @final
    class AvFoundationZeroCopyCameraCapture:
        """A camera publishing Image frames on a lent output port from AVFoundation's own queues.

        Opening a camera another capture in this process holds closes that capture first.
        """

        def __new__(
            cls,
            module_host_table: object,
            video_output_port: str,
            device_id: str | None,
            max_width: int,
            max_height: int,
            output_pool_rotation_depth: int,
            input_color_space: str | None = None,
        ) -> AvFoundationZeroCopyCameraCapture:
            """Open the camera and settle camera access; publishing waits for `start`.

            Asks the user without waiting when macOS has never asked. A camera
            macOS refuses, or one nobody was asked for when the runtime
            re-loaded the project on its own, raises `OSError` naming what to
            change.
            """
        @property
        def device_id(self) -> str:
            """The camera's AVFoundation `uniqueID`."""
        @property
        def device_name(self) -> str: ...
        @property
        def fourcc(self) -> str:
            """`420v` or `420f`."""
        @property
        def width(self) -> int: ...
        @property
        def height(self) -> int: ...
        @property
        def nominal_frames_per_second(self) -> int | None: ...
        def start(self) -> None:
            """Start the session, or start it once the user grants camera access."""
        def close(self) -> None:
            """Stop the session and give its surfaces back. Idempotent."""

    def list_avfoundation_capture_devices() -> list[tuple[str, str]]:
        """Every camera AVFoundation lists, as `(unique id, name)`: built-in cameras first."""

if sys.platform == "win32":
    __all__ = [
        "CameraCaptureClosed",
        "MediaFoundationCameraCapture",
        "list_media_foundation_capture_devices",
        "monotonic_now_ns",
        "refuse_a_color_space_the_table_lacks",
    ]

    @final
    class MediaFoundationCameraCapture:
        """A camera publishing Image frames on a lent output port from a thread this wheel owns.

        Opening a camera another capture in this process holds closes that capture first.
        """

        def __new__(
            cls,
            module_host_table: object,
            video_output_port: str,
            device_id: str | None,
            max_width: int,
            max_height: int,
            output_pool_rotation_depth: int,
            input_color_space: str | None = None,
        ) -> MediaFoundationCameraCapture:
            """Open the camera; publishing on `video_output_port` waits for `start`.

            A camera that is not attached or that Windows' privacy settings block
            raises `OSError` naming it and what to change. One in use may do so
            only once it starts, which ends the node's value instead.
            """
        @property
        def device_id(self) -> str:
            """The camera's symbolic link."""
        @property
        def device_name(self) -> str: ...
        @property
        def fourcc(self) -> str:
            """What the camera sends before Windows decodes it, such as `NV12` or `MJPG`."""
        @property
        def width(self) -> int: ...
        @property
        def height(self) -> int: ...
        @property
        def nominal_frames_per_second(self) -> int | None: ...
        def start(self) -> None:
            """Start the camera and publish every frame from the capture thread.

            Raises `CameraCaptureClosed` once closed, or once a later capture of the camera took
            it over.
            """
        def close(self) -> None:
            """Stop the camera and release it. Idempotent."""

    def list_media_foundation_capture_devices() -> list[tuple[str, str]]:
        """Every camera Windows lists, as `(symbolic link, name)`."""

class CameraCaptureClosed(OSError):
    """A capture was started after it was closed, or after a later capture took its camera over."""

def monotonic_now_ns() -> int:
    """Nanoseconds on the clock capture timestamps are on."""

def refuse_a_color_space_the_table_lacks(name: str | None = None) -> None:
    """Raises `ValueError` for a color-space name the module SDK's table lacks; a blank name or
    `None` names none."""
