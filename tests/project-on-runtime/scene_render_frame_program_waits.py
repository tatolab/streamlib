# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The waits of Scene Render's runtime tests for what it draws once the MaterialX kernel of every
Preview Surface is ready, which it builds behind the picture while it draws them matte."""

import time
from collections.abc import Callable
from typing import TypeVar

from runtime_process_under_test import RuntimeProcessUnderTest
from scene_render_frame_program_probes import DIFFERING_PICTURES_MARKER, STEADY_PICTURE_MARKER
from scene_render_frame_program_records import (
    frames_since_every_preview_surface_kernel_is_ready,
    steady_pictures_drawn_through_every_preview_surface_kernel,
    why_the_measured_frames_cannot_come,
)

Read = TypeVar("Read")

#: The markers the nodes reading Scene Render's pictures report a failure under, after which they
#: report nothing more.
MARKERS_A_FAILURE_IS_REPORTED_UNDER = (STEADY_PICTURE_MARKER, DIFFERING_PICTURES_MARKER, "PROBE_RESULT")


def _await_read(
    tatolabd: RuntimeProcessUnderTest, read: "Callable[[list[str]], Read | None]", awaited: str, timeout: float
) -> Read:
    """What `read` answers of the lines of standard error, once it answers anything but `None`,
    failing on a failure the node reading the pictures reports."""
    deadline = time.monotonic() + timeout
    while (answer := read(tatolabd.stderr_text.splitlines())) is None:
        refusal = why_the_measured_frames_cannot_come(tatolabd.process, tatolabd.stderr_text, tatolabd.recent_stderr)
        assert refusal is None, refusal
        for marker in MARKERS_A_FAILURE_IS_REPORTED_UNDER:
            for reported in tatolabd.marker_payloads(marker):
                assert "failure" not in reported, reported["failure"]
        assert time.monotonic() < deadline, (
            f"Scene Render did not draw {awaited} after every Preview Surface's MaterialX kernel was "
            f"ready within {timeout}s; standard error:\n{tatolabd.recent_stderr()}"
        )
        time.sleep(1.0)
    return answer


def await_frames_drawn_through_every_kernel(tatolabd: RuntimeProcessUnderTest, count: int, timeout: float) -> None:
    """Wait for the records of `count` frames after the kernel of every Preview Surface is ready."""

    def enough(stderr_lines: "list[str]") -> "bool | None":
        return len(frames_since_every_preview_surface_kernel_is_ready(stderr_lines)) >= count or None

    _await_read(tatolabd, enough, f"{count} frames", timeout)


def await_a_steady_picture_drawn_through_every_kernel(
    tatolabd: RuntimeProcessUnderTest, timeout: float, shape: "list[int] | None" = None
) -> dict:
    """The first steady picture, of `shape` where one is given, drawn after the kernel of every
    Preview Surface is ready."""

    def first(stderr_lines: "list[str]") -> "dict | None":
        for picture in steady_pictures_drawn_through_every_preview_surface_kernel(stderr_lines):
            if "failure" not in picture and (shape is None or picture["shape"] == shape):
                return picture
        return None

    return _await_read(tatolabd, first, "a steady picture", timeout)
