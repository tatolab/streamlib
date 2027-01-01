# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The waits of Scene Render's runtime tests for what it draws once it has taken up every
kernel of its surfaces: those of their MaterialX shaders, which it builds behind the picture while it
draws them matte, and those with the values of materials that rested built in."""

import time
from collections.abc import Callable
from typing import TypeVar

from runtime_process_under_test import RuntimeProcessUnderTest
from scene_render_frame_program_probes import DIFFERING_PICTURES_MARKER, STEADY_PICTURE_MARKER
from scene_render_frame_program_records import (
    lines_since_every_surface_kernel_is_taken_up,
    steady_pictures_drawn_through_every_surface_kernel,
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
            f"Scene Render did not draw {awaited} within {timeout}s; standard error:\n{tatolabd.recent_stderr()}"
        )
        time.sleep(1.0)
    return answer


def await_every_surface_kernel(tatolabd: RuntimeProcessUnderTest, timeout: float) -> None:
    """Wait until every kernel of the surfaces is taken up."""

    def ready(stderr_lines: "list[str]") -> "bool | None":
        return lines_since_every_surface_kernel_is_taken_up(stderr_lines) is not None or None

    _await_read(tatolabd, ready, "through every kernel of its surfaces", timeout)


def await_a_steady_picture_drawn_through_every_kernel(
    tatolabd: RuntimeProcessUnderTest, timeout: float, shape: "list[int] | None" = None
) -> dict:
    """The first steady picture, of `shape` where one is given, drawn after every kernel of the
    surfaces is taken up."""

    def first(stderr_lines: "list[str]") -> "dict | None":
        for picture in steady_pictures_drawn_through_every_surface_kernel(stderr_lines):
            if "failure" not in picture and (shape is None or picture["shape"] == shape):
                return picture
        return None

    return _await_read(tatolabd, first, "a steady picture through every kernel of its surfaces", timeout)
