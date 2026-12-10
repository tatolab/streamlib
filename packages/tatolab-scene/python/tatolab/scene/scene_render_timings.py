# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The timings Scene Render reports for each frame: its whole time and each part's."""

from __future__ import annotations

import time
from contextlib import contextmanager
from typing import Iterator

from tatolab.stream import RuntimeContextLimitedAccess


SCENE_RENDER_TIMED_PARTS = (
    "take_up",
    "copies",
    "cards",
    "view and index buffer",
    "frame passes",
    "shadows",
    "card shadows",
    "depth and normals",
    "instances",
    "occlusion",
    "occlusion smoothing",
    "colour",
    "anti-aliasing",
    "bloom",
    "light wrap",
    "tone map",
    "editor view",
)
"""The parts of a frame Scene Render reports a timing for, beside `whole frame`: taking up a
changed scene, placing the instanced objects' copies, taking up the cards' pictures, laying out the view and its index buffer and taking
this frame's targets, drawing the frame's passes in one submission as the CPU waits on it, the
time the GPU spent on each of those passes by its name (the shadows only in a frame that draws
them again, and every pass's draws of the instanced objects' copies together as `instances`),
and drawing the editor view."""


@contextmanager
def timed(ctx: RuntimeContextLimitedAccess, part: str) -> Iterator[None]:
    """Report the time the `with` block takes as the timing `part`, unless it raises."""
    began = time.perf_counter()
    yield
    ctx.report_timing(part, (time.perf_counter() - began) * 1000.0)
