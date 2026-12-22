# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Canonical monotonic-clock timestamp source and drift-free periodic timer.

Use [`monotonic_now_ns`] for any timestamp that needs to be compared across
processes on one machine — frame stamps, log correlation tokens, anything that
crosses a process boundary. It reads the engine's media clock: on Linux
`clock_gettime(CLOCK_MONOTONIC)`, what `time.clock_gettime_ns(time.CLOCK_MONOTONIC)`
reads; on macOS `mach_absolute_time`, what
`time.clock_gettime_ns(time.CLOCK_UPTIME_RAW)` reads, which stops while the
machine sleeps. Every process on one machine, and every stamp the engine
takes, reads the one clock that machine's boot started.

That epoch is the machine's own boot, so a reading from another machine is a
reading of an unrelated clock and subtracting the two means nothing.

Wall-clock APIs (`time.time`, `datetime.now`, `time.time_ns`) are NOT
comparable across processes — they drift under NTP and reflect different
epochs. Use them only when human-readable wall-clock time is genuinely
required (e.g. ISO8601 log formatting).

[`start_monotonic_timer`] starts a drift-free periodic timer on that same
clock — a `timerfd` on Linux, a kqueue timer on macOS. The first deadline is
`now + interval` and every one after it is absolute, so ticks never accumulate
drift. Use the [`MonotonicTimer`] it returns as a context manager;
`wait(timeout_ms=...)` bounds teardown latency:

    with start_monotonic_timer(interval_ns) as timer:
        while timer.wait(timeout_ms=100) >= 0:
            ...

Both functions reach the runtime, which lends `tatolab.runtime` to the
interpreter it starts for a node; where nothing is lent they raise
`RuntimeError` naming themselves. Both stay on the machine's clock whatever
clock a project runs on.

A project names the clock all its comps run on as `clock` in
`tatolab-project.json`: real time unless it names another. A node reads the
project's time as `ctx.time` and which clock it is as `ctx.project_clock`, a
[`ProjectClockReading`].

A continuous node reads the tick its run is for as `ctx.tick`, a [`TickOfARun`]:
the tick's exact project time and `dt`, the time since the node's previous run
was due. `ctx.time` is when the node reads the clock, which wobbles from run to
run; move by `ctx.tick.dt` so motion stays even and lands in the same place
whether or not a frame was dropped.

A node that runs work on the GPU outside the engine, a model in torch, reads where the
project's renders stand on the GPU as `ctx.render_submissions`, a
[`RenderSubmissionsReading`], to run that work while the GPU is free of them.
"""

from __future__ import annotations

from types import TracebackType
from typing import Literal, Protocol

from ._runtime_lend import runtime_backed_function, runtime_backed_protocol

__all__ = [
    "ProjectClockReading",
    "RenderSubmissionsReading",
    "TickOfARun",
    "MonotonicTimer",
    "monotonic_now_ns",
    "start_monotonic_timer",
]


@runtime_backed_protocol
class MonotonicTimer(Protocol):
    """Drift-free periodic timer on the clock `monotonic_now_ns` reads.

    A `timerfd` on Linux, a kqueue timer on macOS. The first deadline is
    `now + interval` and every one after it is absolute, so ticks never
    accumulate drift.
    """

    @property
    def interval_ns(self) -> int: ...
    def wait(self, timeout_ms: int = 100) -> int:
        """Wait up to `timeout_ms` for the next tick.

        Returns a positive expiration count when a tick fired, 0 on timeout,
        -1 once closed.
        """
        ...

    def close(self) -> None:
        """Release the timer's file descriptor. Idempotent."""
        ...

    def __enter__(self) -> MonotonicTimer: ...
    def __exit__(
        self,
        exception_type: type[BaseException] | None = None,
        exception: BaseException | None = None,
        traceback: TracebackType | None = None,
    ) -> Literal[False]: ...


@runtime_backed_function()
def monotonic_now_ns() -> int:
    """Current monotonic time in nanoseconds, on the engine's media clock.

    `CLOCK_MONOTONIC` on Linux; `mach_absolute_time` on macOS, which is
    `time.CLOCK_UPTIME_RAW` and stops while the machine sleeps.
    """
    ...


@runtime_backed_function(native_callable_name="MonotonicTimer")
def start_monotonic_timer(interval_ns: int) -> MonotonicTimer:
    """Start a drift-free timer ticking every `interval_ns`, first at `now + interval_ns`."""
    ...


@runtime_backed_protocol
class ProjectClockReading(Protocol):
    """Which clock a node's project runs on and where it stands, as `ctx.project_clock` reads it."""

    @property
    def mode(self) -> Literal["real", "scaled", "stepped"]:
        """The clock's mode."""
        ...

    @property
    def scale(self) -> float:
        """Project seconds per machine second; 1.0 when real."""
        ...

    @property
    def step_ns(self) -> int | None:
        """Project nanoseconds per step, or `None` when the clock does not step: real,
        or scaled at or under 1×."""
        ...

    @property
    def step_index(self) -> int | None:
        """The step open now, or `None` when the clock does not step or none is open."""
        ...


@runtime_backed_protocol
class TickOfARun(Protocol):
    """The tick a continuous node's run is for, as `ctx.tick` reads it: the same for every node
    on the tick."""

    @property
    def index(self) -> int:
        """Which tick: the beat's tick index, the step's index when the clock steps, or the run's
        count on an interval of the node's own."""
        ...

    @property
    def time_ns(self) -> int:
        """The project time the run was due at, in nanoseconds, however late the node started;
        where project time was held, for a run due while it is held."""
        ...

    @property
    def dt_ns(self) -> int:
        """Nanoseconds since this node's previous run was due, skipped ticks included; one period
        for its first run. Counted at the project's pace, so it goes on while project time is
        held."""
        ...

    @property
    def dt(self) -> float:
        """`dt_ns` in seconds, for moving by a speed: `position += velocity * ctx.tick.dt`."""
        ...

    @property
    def ticks_skipped(self) -> int:
        """Ticks of the project's beat skipped just before this run, because the run before it
        went past them."""
        ...


@runtime_backed_protocol
class RenderSubmissionsReading(Protocol):
    """The GPU submissions of a project's renders, the frames its nodes draw through a frame
    program, as the engine last published them and `ctx.render_submissions` reads them. Every
    time is on the clock `monotonic_now_ns` reads.

    The GPU is expected to be free of the renders from `gpu_free_of_the_renders_at_ns` until
    about `newest_submitted_at_ns + newest_render_cadence_ns`, when the next is due."""

    @property
    def submissions_published(self) -> int:
        """How many render submissions the engine published; 0 before the first."""
        ...

    @property
    def newest_submitted_at_ns(self) -> int:
        """When the newest went to the GPU's queue."""
        ...

    @property
    def newest_render_cadence_ns(self) -> int:
        """How long after the same render's submission before it the newest went; 0 for a
        render's first."""
        ...

    @property
    def newest_gpu_execution_ns(self) -> int:
        """How long the GPU is expected to take on the newest: its time on the latest of the
        render's submissions whose times came back; 0 before any did."""
        ...

    @property
    def gpu_free_of_the_renders_at_ns(self) -> int:
        """When the GPU is expected to have finished every render submission published."""
        ...

    @property
    def frames_in_flight_at_the_newest(self) -> int:
        """The frames of the newest's render still on the GPU when it went, the newest
        included."""
        ...
