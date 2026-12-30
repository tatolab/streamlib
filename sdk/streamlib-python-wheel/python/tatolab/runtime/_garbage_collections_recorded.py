# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Python's garbage collections as blocks in a recording, so a frame one held up says so."""

from __future__ import annotations

import gc
from typing import Any, Optional

from tatolab.sdk.performance import HelperProcessPerformanceSink


def record_this_processes_garbage_collections(sink: HelperProcessPerformanceSink) -> None:
    """Hand `sink` each collection from here on as a block of the thread it stopped."""
    under_way: "Optional[Any]" = None

    def note(phase: str, info: "dict[str, int]") -> None:
        # Python runs one collection at a time.
        nonlocal under_way
        if phase == "start":
            under_way = sink.begin_a_timed_block(
                f"garbage collection of generation {info['generation']}",
                async_task=None,
                also_a_timing=False,
            )
        elif under_way is not None:
            finished, under_way = under_way, None
            sink.finish_a_timed_block(finished, raised=False)

    gc.callbacks.append(note)
