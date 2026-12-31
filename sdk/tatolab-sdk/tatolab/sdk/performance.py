# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What a node measures of its own code, shown as its project runs and in a recording of it.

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
import threading
from types import TracebackType
from typing import Any, Callable, Optional, Protocol, Tuple, TypeVar, cast

__all__ = ["report_value", "timed_block"]

_Function = TypeVar("_Function", bound="Callable[..., Any]")


class HelperProcessPerformanceSink(Protocol):
    """Takes this process's blocks and values to its parent."""

    def begin_a_timed_block(
        self, name: object, *, async_task: "Optional[int]"
    ) -> "Optional[Any]": ...

    def finish_a_timed_block(self, block: Any, *, raised: bool) -> None: ...

    def report_a_value(self, name: object, value: float) -> None: ...


#: The sink a block was begun on, the block, and the thread and async task that began it.
_BlockBegun = Tuple[HelperProcessPerformanceSink, Any, int, Optional[int]]

_helper_process_sink: "Optional[HelperProcessPerformanceSink]" = None


def install_helper_process_sink(sink: "Optional[HelperProcessPerformanceSink]") -> None:
    """Hand this process's blocks and values to its parent, or to nobody. Called only by the
    helper."""
    global _helper_process_sink
    _helper_process_sink = sink


def _async_task_running() -> "Optional[int]":
    """The number of the async task this thread is running, if any."""
    asyncio = sys.modules.get("asyncio")
    if asyncio is None:
        return None
    try:
        # `current_task()` alone raises where no loop runs, which takes longer than all the rest.
        loop = asyncio._get_running_loop()
        task = None if loop is None else asyncio.current_task(loop)
    except AttributeError:
        # asyncio is still importing.
        return None
    return None if task is None else id(task)


class timed_block:
    """Time a block of a node's own code, as `with timed_block(name):` or `@timed_block(name)` on a
    function or coroutine function; a generator function is timed only as it makes its generator.

    A recording of the node's project draws the block inside the node's run, and inside the block
    around it on the same thread or async task. One that raises is marked, and what it raised goes
    on. Recorded or not, the graph shows the name's average as it does those of `ctx.report_timing`.

    A name is cut to 64 bytes of UTF-8. Past 256 names the node's others go by `other names`, so
    name what the code does, not what it does it to.
    """

    __slots__ = ("_name", "_under_way")

    def __init__(self, name: str) -> None:
        self._name = name
        # One object may be used by several threads and async tasks at once, each finishing its own.
        self._under_way: "list[_BlockBegun]" = []

    def __enter__(self) -> None:
        sink = _helper_process_sink
        if sink is not None:
            async_task = _async_task_running()
            block = sink.begin_a_timed_block(self._name, async_task=async_task)
            self._under_way.append((sink, block, threading.get_ident(), async_task))

    def __exit__(
        self,
        raised_type: "Optional[type[BaseException]]",
        raised: "Optional[BaseException]",
        traceback: "Optional[TracebackType]",
    ) -> None:
        under_way = self._under_way
        if not under_way:
            return
        try:
            # Another thread may add one meanwhile, after it.
            begun = under_way.pop(0) if len(under_way) == 1 else self._take_the_block_begun_last()
        except (IndexError, ValueError):
            # One that began none took it first.
            return
        sink, block, _, _ = begun
        # A process forked inside the block has a copy of it that is not its to finish.
        if block is not None and sink is _helper_process_sink:
            sink.finish_a_timed_block(block, raised=raised_type is not None)

    def _take_the_block_begun_last(self) -> _BlockBegun:
        """The block this thread or async task began last, or where it began none, as a generator
        begun on one thread and closed on another did, the last of another."""
        thread, async_task = threading.get_ident(), _async_task_running()
        for begun in reversed(list(self._under_way)):
            if begun[2] == thread and begun[3] == async_task:
                self._under_way.remove(begun)
                return begun
        return self._under_way.pop()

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

    Studio shows the last value of each name as the project runs, and a recording draws them as a
    stepped line. A value that is infinite, not a number or too large for a float is left out. Names
    are as `timed_block`'s.
    """
    try:
        number = float(value)
    except OverflowError:
        return
    sink = _helper_process_sink
    if sink is not None:
        sink.report_a_value(name, number)
