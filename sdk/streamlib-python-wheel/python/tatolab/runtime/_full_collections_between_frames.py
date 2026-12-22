# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A helper runs Python's full garbage collections between its node's frames, where its scheduling
loop runs them, and once a tick of its own for a node that runs itself."""

from __future__ import annotations

import gc

# A generation-2 threshold no count reaches, so Python starts no full collection by itself.
NO_FULL_COLLECTION_STARTS_BY_ITSELF = 2**31 - 1

# Every object is scanned again once a quarter more of them are held than after the last time,
# which is how much Python itself lets its oldest objects grow before it scans them.
A_WHOLE_COLLECTION_IS_DUE_AT_ONE_MORE_IN = 4


class FullCollectionsBetweenFrames:
    """Runs the full collections of one helper's process between two of its node's frames.

    Each one that comes due scans only what was made since the one before and sets aside what it
    found alive, so it is short however much the node holds. What was set aside is scanned again,
    all of it, once it grew by a quarter, so a cycle the node lets go of later is still collected.
    Short collections of new objects go on inside a frame as before.
    """

    def __init__(self) -> None:
        self._thresholds_before: "tuple[int, int, int] | None" = None
        self._held_after_the_last_whole_collection = 0
        self._set_aside_since = 0

    def start(self) -> None:
        """Take over the full collections, scanning everything made so far; does nothing for a
        node that turned the collector off, nor on a Python that has no full collections of its own
        and scans its oldest objects a little at a time, as 3.14.0 does: its threshold for them is
        0."""
        if self._thresholds_before is not None or not gc.isenabled():
            return
        youngest, middle, oldest = gc.get_threshold()
        if oldest == 0:
            return
        self._thresholds_before = (youngest, middle, oldest)
        gc.set_threshold(youngest, middle, NO_FULL_COLLECTION_STARTS_BY_ITSELF)
        self._collect_everything()

    def stop(self) -> None:
        """Give the full collections back to Python."""
        if self._thresholds_before is None:
            return
        gc.set_threshold(*self._thresholds_before)
        gc.unfreeze()
        self._thresholds_before = None

    def collect_when_due(self) -> None:
        """Run a full collection if Python would have come to one by now."""
        if self._thresholds_before is None or not gc.isenabled():
            return
        if gc.get_count()[2] <= self._thresholds_before[2]:
            return
        gc.collect()
        self._set_aside_since += len(gc.get_objects(generation=2))
        gc.freeze()
        if not self._grew_by_a_quarter(self._set_aside_since):
            return
        # Some of what was set aside has gone since; counting what is left walks all of it, so it
        # is counted only here.
        self._set_aside_since = max(
            gc.get_freeze_count() - self._held_after_the_last_whole_collection, 0
        )
        if self._grew_by_a_quarter(self._set_aside_since):
            self._collect_everything()

    def _grew_by_a_quarter(self, more_objects: int) -> bool:
        return (
            more_objects * A_WHOLE_COLLECTION_IS_DUE_AT_ONE_MORE_IN
            >= self._held_after_the_last_whole_collection
        )

    def _collect_everything(self) -> None:
        gc.unfreeze()
        gc.collect()
        gc.freeze()
        self._held_after_the_last_whole_collection = gc.get_freeze_count()
        self._set_aside_since = 0
