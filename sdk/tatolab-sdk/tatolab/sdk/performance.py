# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What a node measures of its own code, shown in a recording of its project.

    with performance.timed_block("find people"):
        people = model.find(picture)
    performance.report_value("people", len(people))

Both work from any thread of a node. Outside the interpreter the runtime starts for a node they
do nothing, and no name they are given ever raises.
"""

from __future__ import annotations

import functools
import inspect
import sys
from types import TracebackType
from typing import Any, Callable, Optional, Protocol, TypeVar, cast

__all__ = ["report_value", "timed_block"]

_Function = TypeVar("_Function", bound="Callable[..., Any]")


class HelperProcessPerformanceSink(Protocol):
    """Takes this process's blocks and values to its parent."""

    def begin_a_timed_block(
        self, name: object, *, async_task: "Optional[int]", also_a_timing: bool
    ) -> "Optional[Any]": ...

    def finish_a_timed_block(self, block: Any, *, raised: bool) -> None: ...

    def report_a_value(self, name: object, value: float) -> None: ...


_helper_process_sink: "Optional[HelperProcessPerformanceSink]" = None


def install_helper_process_sink(sink: HelperProcessPerformanceSink) -> None:
    """Hand this process's blocks and values to its parent. Called only by the helper."""
    global _helper_process_sink
    _helper_process_sink = sink


def _async_task_running() -> "Optional[int]":
    """The number of the async task this thread is running, if any."""
    asyncio = sys.modules.get("asyncio")
    if asyncio is None:
        return None
    try:
        task = asyncio.current_task()
    except (AttributeError, RuntimeError):
        # No loop runs on this thread, or asyncio is still importing.
        return None
    return None if task is None else id(task)


class timed_block:
    """Time a block of a node's own code, as `with timed_block(name):` or `@timed_block(name)` on a
    function or coroutine function.

    A recording of the node's project draws the block inside the node's run, and inside the block
    around it on the same thread or async task. One that raises is marked, and what it raised goes
    on. The graph shows the name's average as it does those of `ctx.report_timing`, while the node
    has room for another timing.

    A name is cut to 64 bytes of UTF-8. Past 256 names the node's others go by `other names`, so
    name what the code does, not what it does it to.
    """

    __slots__ = ("_name", "_under_way")

    def __init__(self, name: str) -> None:
        self._name = name
        self._under_way: "list[tuple[HelperProcessPerformanceSink, Any]]" = []

    def __enter__(self) -> None:
        sink = _helper_process_sink
        if sink is not None:
            block = sink.begin_a_timed_block(
                self._name, async_task=_async_task_running(), also_a_timing=True
            )
            self._under_way.append((sink, block))

    def __exit__(
        self,
        raised_type: "Optional[type[BaseException]]",
        raised: "Optional[BaseException]",
        raised_from: "Optional[TracebackType]",
    ) -> None:
        if self._under_way:
            sink, block = self._under_way.pop()
            if block is not None:
                sink.finish_a_timed_block(block, raised=raised_type is not None)

    def __call__(self, function: _Function) -> _Function:
        name = self._name
        if inspect.iscoroutinefunction(function):

            @functools.wraps(function)
            async def timed_coroutine(*args: Any, **keywords: Any) -> Any:
                with timed_block(name):
                    return await function(*args, **keywords)

            return cast(_Function, timed_coroutine)

        @functools.wraps(function)
        def timed(*args: Any, **keywords: Any) -> Any:
            with timed_block(name):
                return function(*args, **keywords)

        return cast(_Function, timed)


def report_value(name: str, value: float) -> None:
    """Report that what `name` names is `value` now, such as how many people a node found.

    A recording of the node's project draws the values of each name as a stepped line. A value that
    is infinite or not a number is left out. Names are as `timed_block`'s.
    """
    number = float(value)
    sink = _helper_process_sink
    if sink is not None:
        sink.report_a_value(name, number)
