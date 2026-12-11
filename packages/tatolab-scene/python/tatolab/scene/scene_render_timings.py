# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The timings Scene Render reports for each frame: its whole time and each part's."""

from __future__ import annotations

import time
from contextlib import contextmanager
from typing import Iterator

from tatolab.stream import RuntimeContextLimitedAccess, log

from .scene_render_frame_passes import GPU_WAIT_TIMING, PassesDrawn


SCENE_RENDER_TIMED_PARTS = (
    "take_up",
    "cards",
    "view and index buffer",
    "frame passes",
    "shadows",
    "card shadows",
    "depth and normals",
    "occlusion",
    "reflections",
    "color",
    "anti-aliasing",
    "bloom",
    "light wrap",
    "tone map",
    "editor view",
    "materialx",
    GPU_WAIT_TIMING,
)
"""The parts of a frame Scene Render reports a timing for, beside `whole frame`: taking up a
changed scene, taking up the cards' pictures, placing the instanced objects' copies and laying
out the view and its index buffer and taking this frame's targets, drawing the frame's passes in
one submission as the CPU waits on it, the
time the GPU spent on each of those passes by its name (the shadows only in a frame that draws
them again, and each pass's draws of the instanced objects' copies with it), and drawing the
editor view, the MaterialX pass's GPU time, and how long the frame's submission waited on the
GPU. A node reports at most 24 named timings, `whole frame` among them."""


@contextmanager
def timed(ctx: RuntimeContextLimitedAccess, part: str) -> Iterator[None]:
    """Report the time the `with` block takes as the timing `part`, unless it raises."""
    began = time.perf_counter()
    yield
    ctx.report_timing(part, (time.perf_counter() - began) * 1000.0)


#: What Scene Render's `record_each_frame` input does.
RECORD_EACH_FRAME_DESCRIPTION = (
    "Write a debug record of each frame drawn to the log: how long it took, how long after the "
    "frame before it began, how long it waited on the GPU and the GPU's time on its passes. A "
    "playing camera records each frame either way."
)


class EachFrameRecorded:
    """The debug record Scene Render writes of each frame it publishes while it is asked to, or
    while its camera plays, so a run's frames can be read back from its log one by one: how
    long the frame took, how long after the frame before it began, how long its submission's
    CPU work and wait on the GPU took, and the GPU's time on its passes, with the time code its
    camera was drawn at while it plays. Nothing otherwise, as each record crosses to the
    runtime."""

    def __init__(self) -> None:
        self._began_before: "float | None" = None
        self._passes: "PassesDrawn | None" = None

    def drawn(self, passes: PassesDrawn) -> None:
        """Note how the frame being drawn's passes went, for its record."""
        self._passes = passes

    def published(self, began: float, time_code: "float | None", record_each_frame: bool) -> None:
        """Record the frame that began at `began`, a `time.perf_counter()`, while
        `record_each_frame` or while `time_code` says the camera plays."""
        began_before, self._began_before = self._began_before, began
        passes, self._passes = self._passes, None
        if not record_each_frame and time_code is None:
            return
        attributes: "dict[str, float]" = {"whole_frame_ms": (time.perf_counter() - began) * 1000.0}
        if began_before is not None:
            attributes["frame_period_ms"] = (began - began_before) * 1000.0
        if passes is not None:
            if passes.cpu_ms_through_the_submit is not None:
                attributes["cpu_ms_through_the_submit"] = passes.cpu_ms_through_the_submit
            if passes.gpu_wait_ms is not None:
                attributes["gpu_wait_ms"] = passes.gpu_wait_ms
            if passes.gpu_time_of_each_pass:
                attributes["gpu_ms"] = sum(milliseconds for _, milliseconds in passes.gpu_time_of_each_pass)
        if time_code is not None:
            attributes["time_code"] = time_code
        log.debug("Scene Render drew a frame", **attributes)
