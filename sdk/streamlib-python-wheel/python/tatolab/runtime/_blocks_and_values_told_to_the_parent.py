# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What this helper's node measures of its own code, told to its parent, with Python's garbage
collections and its waits for the engine among it, so a frame one held up says so."""

from __future__ import annotations

import gc
import os
from typing import Optional

from tatolab.sdk import performance

from tatolab.runtime._engine import BlocksAndValuesOfThisHelpersNode, GarbageCollectionUnderWay


def tell_the_parent_the_blocks_and_values_of_this_helpers_node(
    sink: BlocksAndValuesOfThisHelpersNode,
) -> None:
    """Hand `sink` each block and value the node marks, each garbage collection and each request to the
    engine from here on. A process the node forks tells nobody: what its parent reads has one writer."""
    collection_under_way: "Optional[GarbageCollectionUnderWay]" = None

    def note_a_garbage_collection(phase: str, info: "dict[str, int]") -> None:
        # Python runs one collection at a time.
        nonlocal collection_under_way
        if phase == "start":
            collection_under_way = sink.begin_a_garbage_collection(info["generation"])
        elif collection_under_way is not None:
            finished, collection_under_way = collection_under_way, None
            sink.finish_a_garbage_collection(finished)

    def tell_nobody() -> None:
        sink.tell_nobody()
        performance.install_helper_process_sink(None)
        if note_a_garbage_collection in gc.callbacks:
            gc.callbacks.remove(note_a_garbage_collection)

    performance.install_helper_process_sink(sink)
    sink.take_each_request_to_the_engine()
    gc.callbacks.append(note_a_garbage_collection)
    if hasattr(os, "register_at_fork"):
        os.register_at_fork(after_in_child=tell_nobody)
