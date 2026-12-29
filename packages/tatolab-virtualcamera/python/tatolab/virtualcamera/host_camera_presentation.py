# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The host-opened backend's per-frame path: each frame converted to YUYV on the GPU, then copied once into the buffer the camera the engine opened takes — a PipeWire node's on Linux, Tato Studio Camera's sink on macOS, its shared memory on Windows."""

from __future__ import annotations

from typing import Callable, Literal

from tatolab.sdk import ColorInfo, GpuSurfaceHandle, RuntimeContextLimitedAccess, Texture

from ._virtualcamera_native import HostCameraBackend

HostCameraFramePresentation = Literal[
    "published", "no_consumer_is_watching", "every_buffer_is_held_by_the_consumer"
]


class HostCameraPresentation:
    """One host-opened camera's offered extent and the YUYV pixel buffer each frame is converted into."""

    def __init__(
        self,
        host_camera_backend: HostCameraBackend,
        picture_color_of: "Callable[[ColorInfo | None], ColorInfo]",
    ) -> None:
        self._picture_color_of = picture_color_of
        self._host_camera_backend = host_camera_backend
        self._offered_extent: "tuple[int, int] | None" = None
        self._yuyv_pixel_buffer: "GpuSurfaceHandle | None" = None

    @property
    def offered_extent(self) -> "tuple[int, int] | None":
        """The extent the camera offers, once a frame has set one."""
        return self._offered_extent

    def failure_that_ended_the_camera(self) -> "str | None":
        """Why the camera went away, or `None` while it lives."""
        return self._host_camera_backend.failure_that_ended_the_camera

    def offer_the_extent_of(
        self, ctx: RuntimeContextLimitedAccess, frame: Texture
    ) -> bool:
        """Offer the frame's extent where it differs from the one offered; `True` when it did."""
        extent = (frame.width, frame.height)
        if self._offered_extent == extent:
            return False
        self._close_the_yuyv_pixel_buffer()
        self._offered_extent = None
        self._host_camera_backend.offer_extent(frame.width, frame.height)
        self._yuyv_pixel_buffer = ctx.gpu_limited_access.acquire_pixel_buffer(
            frame.width, frame.height, "yuyv"
        )
        self._offered_extent = extent
        return True

    def present(
        self, ctx: RuntimeContextLimitedAccess, frame: Texture
    ) -> HostCameraFramePresentation:
        """Convert the frame into the held YUYV pixel buffer and hand its rows to the camera."""
        yuyv_pixel_buffer = self._yuyv_pixel_buffer
        if yuyv_pixel_buffer is None:
            raise RuntimeError("no YUYV pixel buffer is held for the offered extent")
        ctx.gpu_limited_access.convert_surface_into(
            frame.surface_id, yuyv_pixel_buffer, self._picture_color_of(frame.color)
        )
        yuyv_pixel_buffer.lock(read_only=True)
        try:
            pixel_buffer_address = yuyv_pixel_buffer.base_address
            if pixel_buffer_address is None:
                raise RuntimeError("the YUYV pixel buffer opened no host mapping")
            bytes_per_row = yuyv_pixel_buffer.bytes_per_row
            return self._host_camera_backend.write_yuyv_frame(
                pixel_buffer_address,
                bytes_per_row * frame.height,
                bytes_per_row,
                frame.timestamp_ns,
            )
        finally:
            yuyv_pixel_buffer.unlock()

    def close(self) -> None:
        """Release the pixel buffer and close the camera."""
        self._close_the_yuyv_pixel_buffer()
        self._host_camera_backend.close()

    def _close_the_yuyv_pixel_buffer(self) -> None:
        if self._yuyv_pixel_buffer is not None:
            self._yuyv_pixel_buffer.close()
            self._yuyv_pixel_buffer = None
