# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The blocks and values `tatolab.sdk.performance` hands to the runtime from a node.

What a recording draws of them is tested against the runtime.
"""

from __future__ import annotations

import asyncio
import sys
import threading
from concurrent.futures import ThreadPoolExecutor
from typing import Any

import pytest

from tatolab.sdk import performance


class SinkStandIn:
    """Notes what this process marks, in order, each block a number of its own."""

    def __init__(self) -> None:
        self.marked: "list[tuple[Any, ...]]" = []
        self.async_task_of_each_block: "dict[object, int | None]" = {}
        self.blocks_begun = 0
        #: Whether a block is its name rather than its number.
        self.blocks_are_named = True

    def begin_a_timed_block(
        self, name: object, *, async_task: "int | None"
    ) -> object:
        self.marked.append(("begin", name))
        self.async_task_of_each_block[name] = async_task
        self.blocks_begun += 1
        return name if self.blocks_are_named else self.blocks_begun

    def finish_a_timed_block(self, block: Any, *, raised: bool) -> None:
        self.marked.append(("raised" if raised else "finish", block))

    def report_a_value(self, name: object, value: float) -> None:
        self.marked.append(("value", name, value))


@pytest.fixture
def sink(monkeypatch: pytest.MonkeyPatch) -> SinkStandIn:
    stand_in = SinkStandIn()
    monkeypatch.setattr(performance, "_helper_process_sink", stand_in)
    return stand_in


def test_outside_a_node_a_block_and_a_value_do_nothing():
    @performance.timed_block("add")
    def add(left: int, right: int) -> int:
        return left + right

    with performance.timed_block("find people"):
        performance.report_value("people", 3)
    assert add(1, 2) == 3


def test_blocks_close_innermost_first_and_one_that_raises_is_marked_and_raises_on(sink: SinkStandIn):
    with pytest.raises(KeyError, match="nobody"):
        with performance.timed_block("find people"):
            with performance.timed_block("run the model"):
                performance.report_value("people", 2)
            raise KeyError("nobody")
    assert sink.marked == [
        ("begin", "find people"),
        ("begin", "run the model"),
        ("value", "people", 2.0),
        ("finish", "run the model"),
        ("raised", "find people"),
    ]


def test_a_function_and_a_coroutine_function_are_timed_at_each_call(sink: SinkStandIn):
    @performance.timed_block("count down")
    def count_down(left: int) -> int:
        """Counts."""
        return left if left == 0 else count_down(left - 1)

    @performance.timed_block("ask")
    async def ask() -> str:
        await asyncio.sleep(0)
        return "answered"

    assert count_down.__doc__ == "Counts."
    assert count_down(1) == 0
    assert asyncio.run(ask()) == "answered"
    assert sink.marked == [
        *[("begin", "count down")] * 2,
        *[("finish", "count down")] * 2,
        ("begin", "ask"),
        ("finish", "ask"),
    ]
    assert sink.async_task_of_each_block["count down"] is None
    assert sink.async_task_of_each_block["ask"] is not None


def test_each_async_task_is_told_apart(sink: SinkStandIn):
    async def hold(name: str) -> None:
        with performance.timed_block(name):
            await asyncio.sleep(0)

    async def hold_both() -> None:
        await asyncio.gather(hold("left"), hold("right"))

    asyncio.run(hold_both())
    assert sink.marked[:2] == [("begin", "left"), ("begin", "right")], "they overlap"
    tasks = sink.async_task_of_each_block
    assert tasks["left"] != tasks["right"]


def test_one_object_used_by_two_tasks_at_once_finishes_each_ones_own_block(sink: SinkStandIn):
    """Fail-without-fix: with one stack for the object, the first to leave finishes the other's."""
    sink.blocks_are_named = False
    find = performance.timed_block("find")

    async def find_and_wait(turns: int, raises: bool) -> None:
        with find:
            for _ in range(turns):
                await asyncio.sleep(0)
            if raises:
                raise ValueError

    async def both() -> None:
        await asyncio.gather(
            find_and_wait(1, raises=True), find_and_wait(3, raises=False), return_exceptions=True
        )

    asyncio.run(both())
    assert sink.marked[2:] == [("raised", 1), ("finish", 2)]


def test_threads_sharing_one_object_each_finish_their_own_blocks_and_none_raises(
    sink: SinkStandIn, monkeypatch: pytest.MonkeyPatch
):
    """Fail-without-fix: one that leaves as another does finds its block gone, and the node fails."""
    finished: "list[tuple[int, object]]" = []
    monkeypatch.setattr(
        sink, "begin_a_timed_block", lambda name, *, async_task: threading.get_ident()
    )
    monkeypatch.setattr(
        sink,
        "finish_a_timed_block",
        lambda block, *, raised: finished.append((threading.get_ident(), block)),
    )
    step = performance.timed_block("step")
    blocks_of_each_thread = 5_000

    def mark() -> None:
        for _ in range(blocks_of_each_thread):
            with step:
                pass

    switch_interval = sys.getswitchinterval()
    sys.setswitchinterval(1e-6)
    try:
        with ThreadPoolExecutor(4) as threads:
            for marked in [threads.submit(mark) for _ in range(4)]:
                marked.result()
    finally:
        sys.setswitchinterval(switch_interval)
    assert len(finished) == 4 * blocks_of_each_thread
    assert all(thread == block for thread, block in finished)


def test_a_block_left_on_another_thread_than_it_began_on_is_finished(sink: SinkStandIn):
    find = performance.timed_block("find")
    find.__enter__()
    with ThreadPoolExecutor(1) as another_thread:
        another_thread.submit(find.__exit__, None, None, None).result()
    find.__exit__(None, None, None)
    assert sink.marked == [("begin", "find"), ("finish", "find")]


def test_a_block_is_not_finished_once_its_process_hands_its_blocks_to_nobody(sink: SinkStandIn):
    with performance.timed_block("fork"):
        performance.install_helper_process_sink(None)
    assert sink.marked == [("begin", "fork")]


def test_a_value_too_large_or_that_is_no_number_is_told_apart(sink: SinkStandIn):
    performance.report_value("people", 10**400)
    assert sink.marked == [], "left out"
    with pytest.raises(TypeError):
        performance.report_value("people", None)  # pyright: ignore[reportArgumentType]
