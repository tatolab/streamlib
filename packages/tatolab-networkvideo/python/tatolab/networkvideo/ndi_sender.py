# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""One named NDI source on the local network, and the pictures it is sent."""

from __future__ import annotations

import ctypes
from typing import Any

from .ndi_runtime_library import (
    FOUR_CHARACTER_CODE_UYVY,
    FRAME_FORMAT_PROGRESSIVE,
    SYNTHESIZE_THE_TIMECODE,
    NdiSenderSettings,
    NdiVideoFrame,
)


class NdiSender:
    """A source other machines list by name, from its creation to its close."""

    def __init__(self, library: Any, source_name: str) -> None:
        self._library = library
        # Frames keep the project's own pace, so NDI is asked to hold none back.
        settings = NdiSenderSettings(
            ndi_name=source_name.encode("utf-8"), groups=None, clock_video=False, clock_audio=False
        )
        self._instance: "int | None" = library.NDIlib_send_create(ctypes.byref(settings))
        if not self._instance:
            raise RuntimeError(f"NDI could not create a source named {source_name!r}")
        source = library.NDIlib_send_get_source_name(self._instance)
        self.name_on_the_network: str = (
            source.contents.ndi_name.decode("utf-8", "replace") if source else source_name
        )
        """The source's whole name as receivers list it, this machine's name first."""
        self._being_read: "NdiVideoFrame | None" = None

    def receiver_count(self) -> int:
        """How many receivers are connected now."""
        return self._library.NDIlib_send_get_no_connections(self._instance, 0)

    def send_uyvy_picture(
        self,
        *,
        rows_address: int,
        bytes_per_row: int,
        width: int,
        height: int,
        frame_rate: "tuple[int, int]",
        metadata: bytes,
    ) -> None:
        """Start sending the picture at `rows_address`, waiting first for the one before it.

        NDI reads the rows, and the frame naming them with its metadata, until the next call of
        this or of `wait_until_nothing_is_read`.
        """
        picture = NdiVideoFrame(
            width=width,
            height=height,
            four_character_code=FOUR_CHARACTER_CODE_UYVY,
            frame_rate_numerator=frame_rate[0],
            frame_rate_denominator=frame_rate[1],
            picture_aspect_ratio=0.0,
            frame_format=FRAME_FORMAT_PROGRESSIVE,
            timecode=SYNTHESIZE_THE_TIMECODE,
            rows=rows_address,
            bytes_per_row=bytes_per_row,
            metadata=metadata,
            timestamp=0,
        )
        self._library.NDIlib_send_send_video_async_v2(self._instance, ctypes.byref(picture))
        self._being_read = picture

    def wait_until_nothing_is_read(self) -> None:
        """Return once NDI reads no picture it was handed."""
        self._library.NDIlib_send_send_video_async_v2(self._instance, None)
        self._being_read = None

    def close(self) -> None:
        """Take the source off the network; a second close does nothing."""
        if self._instance is None:
            return
        self.wait_until_nothing_is_read()
        self._library.NDIlib_send_destroy(self._instance)
        self._instance = None
