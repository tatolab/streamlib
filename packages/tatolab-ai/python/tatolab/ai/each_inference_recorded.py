# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The debug record a model node writes of each frame's inference while it is asked to."""

from __future__ import annotations

from collections.abc import Iterator
from contextlib import contextmanager

from tatolab.stream import log, monotonic_now_ns

#: What a model node's `record_each_inference` input does.
RECORD_EACH_INFERENCE_DESCRIPTION = (
    "Write a debug record of each frame's inference to the log: when it began and ended on the "
    "engine's monotonic clock, its frame's results written, so a trace can lay it beside the "
    "render's work."
)

#: The message of each inference's record.
INFERENCE_RECORD_MESSAGE = "A model ran on a frame"


@contextmanager
def each_inference_recorded(model: str, record_each_inference: bool) -> Iterator[None]:
    """Record the `with` block as `model`'s inference on one frame, from its start to its end on
    the engine's monotonic clock, while `record_each_inference`; nothing for a block that
    raises."""
    if not record_each_inference:
        yield
        return
    began_ns = monotonic_now_ns()
    yield
    log.debug(
        INFERENCE_RECORD_MESSAGE,
        model=model,
        began_ns=began_ns,
        ended_ns=monotonic_now_ns(),
    )
