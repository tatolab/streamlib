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
from types import TracebackType
from typing import Any, Callable, Optional, Protocol, TypeVar, cast

__all__ = ["TimedBlock", "report_value", "timed_block"]

_Function = TypeVar("_Function", bound="Callable[..., Any]")


class TimedBlock(Protocol):
    """What `timed_block` gives: it times the `with` block it is used for, or as a decorator each
    call of a function. Several threads and async tasks may use one at once."""

    def __enter__(self) -> None: ...

    def __exit__(
        self,
        raised_type: "Optional[type[BaseException]]",
        raised: "Optional[BaseException]",
        traceback: "Optional[TracebackType]",
        /,
    ) -> None: ...

    def __call__(self, function: _Function, /) -> _Function: ...


class HelperProcessPerformanceSink(Protocol):
    """Takes this process's blocks and values to its parent."""

    def timed_block(self, name: Any) -> TimedBlock: ...

    def report_a_value(self, name: Any, value: float) -> None: ...


_helper_process_sink: "Optional[HelperProcessPerformanceSink]" = None


def install_helper_process_sink(sink: "Optional[HelperProcessPerformanceSink]") -> None:
    """Hand this process's blocks and values to its parent, or to nobody. Called only by the
    helper."""
    global _helper_process_sink
    _helper_process_sink = sink


def timed_block(name: str) -> TimedBlock:
    """Time a block of a node's own code, as `with timed_block(name):` or `@timed_block(name)` on a
    function or coroutine function; a generator function is timed only as it makes its generator.

    A recording of the node's project draws the block inside the node's run, and inside the block
    around it on the same thread or async task. One that raises is marked, and what it raised goes
    on. Recorded or not, the graph shows the name's average as it does those of `ctx.report_timing`.

    A name is cut to 64 bytes of UTF-8. Past 256 names the node's others go by `other names`, so
    name what the code does, not what it does it to.
    """
    sink = _helper_process_sink
    return _TimedBlockBeforeAHelper(name) if sink is None else sink.timed_block(name)


class _TimedBlockBeforeAHelper:
    """A block named while no helper took any, as a node's module does as it is imported: timed from
    when one does."""

    __slots__ = ("_name", "_told")

    def __init__(self, name: str) -> None:
        self._name = name
        self._told: "Optional[TimedBlock]" = None

    def __enter__(self) -> None:
        sink = _helper_process_sink
        if self._told is None and sink is not None:
            self._told = sink.timed_block(self._name)
        if self._told is not None:
            self._told.__enter__()

    def __exit__(
        self,
        raised_type: "Optional[type[BaseException]]",
        raised: "Optional[BaseException]",
        traceback: "Optional[TracebackType]",
        /,
    ) -> None:
        if self._told is not None:
            self._told.__exit__(raised_type, raised, traceback)

    def __call__(self, function: _Function, /) -> _Function:
        return timed_at_each_call(self._name, function)


def timed_at_each_call(name: str, function: _Function) -> _Function:
    """`function`, each call of it timed as the block `name`."""
    if inspect.iscoroutinefunction(function):

        @functools.wraps(function)
        async def timed_coroutine(*args: Any, **keywords: Any) -> Any:
            with timed_block(name):
                return await function(*args, **keywords)

        return cast(_Function, timed_coroutine)

    # One block for every call, as making one costs a quarter of what timing it does.
    block: "Optional[TimedBlock]" = None
    told_to: "Optional[HelperProcessPerformanceSink]" = None

    @functools.wraps(function)
    def timed(*args: Any, **keywords: Any) -> Any:
        nonlocal block, told_to
        block_now = block
        if block_now is None or told_to is not _helper_process_sink:
            sink = _helper_process_sink
            block = block_now = timed_block(name)
            told_to = sink
        with block_now:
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
