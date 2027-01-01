# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The blocks and values `tatolab.sdk.performance` hands to the runtime from a node.

What a recording draws of them is tested against the runtime.
"""

from __future__ import annotations

import asyncio
from typing import Any

import pytest

from tatolab.sdk import performance


class BlockStandIn:
    def __init__(self, marked: "list[tuple[Any, ...]]", name: object) -> None:
        self.marked = marked
        self.name = name

    def __enter__(self) -> None:
        self.marked.append(("begin", self.name))

    def __exit__(self, raised_type: Any, raised: Any, traceback: Any, /) -> None:
        self.marked.append(("finish" if raised_type is None else "raised", self.name))

    def __call__(self, function: Any, /) -> Any:
        return performance.timed_at_each_call(str(self.name), function)


class SinkStandIn:
    """Notes what this process marks, in order."""

    def __init__(self) -> None:
        self.marked: "list[tuple[Any, ...]]" = []

    def timed_block(self, name: object) -> BlockStandIn:
        return BlockStandIn(self.marked, name)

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


def test_a_block_and_a_function_a_module_names_as_it_is_imported_are_timed_once_a_helper_takes_them(
    monkeypatch: pytest.MonkeyPatch,
):
    """Fail-without-fix: a node's module is imported before its helper takes any block."""
    find = performance.timed_block("find")

    @performance.timed_block("add")
    def add(left: int, right: int) -> int:
        return left + right

    with find:
        assert add(1, 2) == 3
    sink = SinkStandIn()
    monkeypatch.setattr(performance, "_helper_process_sink", sink)
    with find:
        assert add(1, 2) == 3
    assert sink.marked == [("begin", "find"), ("begin", "add"), ("finish", "add"), ("finish", "find")]


def test_a_value_too_large_or_that_is_no_number_is_told_apart(sink: SinkStandIn):
    performance.report_value("people", 10**400)
    assert sink.marked == [], "left out"
    with pytest.raises(TypeError):
        performance.report_value("people", None)  # pyright: ignore[reportArgumentType]
