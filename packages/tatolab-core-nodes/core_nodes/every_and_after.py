# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Every and After, which fire a trigger on a schedule of project time."""

from __future__ import annotations

from collections.abc import Callable
from typing import Annotated

from tatolab.sdk import (
    Description,
    Input,
    Label,
    NumberRange,
    NumberUnit,
    OutputPin,
    RuntimeContextLimitedAccess,
    Trigger,
    node,
)

NANOSECONDS_PER_SECOND = 1_000_000_000


def _project_time_of(ctx: RuntimeContextLimitedAccess) -> int:
    """The project time this run was due at, the same however late it started."""
    return ctx.time if ctx.tick is None else ctx.tick.time_ns


@node.meta(
    category="Logic",
    description="Fires a trigger every `seconds` of project time, starting `seconds` in. Wire it into a node that should run on a schedule rather than on every frame.",
)
@node(execution="continuous")
def Every(
    *,
    seconds: Input[
        Annotated[
            float,
            NumberRange(minimum=0.001),
            NumberUnit("s"),
            Description("Project time from one firing to the next"),
        ]
    ] = Input(1.0),
    fired: OutputPin[Annotated[Trigger, Description("Fires once each time `seconds` go by")]],
    skipped: OutputPin[
        Annotated[
            int,
            Description(
                "How many firings were due and never sent, in all, because the project fell behind or `seconds` is shorter than its beat"
            ),
        ]
    ],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Fires on the first tick at or after each whole number of `seconds` since the first tick.

    A tick fires once at most: firings that came due before it, after a stall or on a schedule
    shorter than the project's beat, are counted on `skipped` and never sent late in a burst. A
    change of `seconds` counts from the last firing that was due.
    """
    last_due_at_ns: "int | None" = None
    skipped_in_all = 0

    def each_tick(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal last_due_at_ns, skipped_in_all
        now_ns = _project_time_of(ctx)
        if last_due_at_ns is None:
            last_due_at_ns = now_ns
            skipped.write(skipped_in_all, now_ns)
        period_ns = max(round(seconds.get() * NANOSECONDS_PER_SECOND), 1)
        came_due = (now_ns - last_due_at_ns) // period_ns
        if came_due < 1:
            return
        last_due_at_ns += came_due * period_ns
        if came_due > 1:
            skipped_in_all += came_due - 1
            skipped.write(skipped_in_all, now_ns)
        fired.write(True, now_ns)

    return each_tick


@node.meta(
    category="Logic",
    description="Fires a trigger once, `seconds` of project time after the project starts or after reset was last on.",
)
@node(execution="continuous")
def After(
    *,
    seconds: Input[
        Annotated[
            float,
            NumberRange(minimum=0.0),
            NumberUnit("s"),
            Description("Project time to wait before firing"),
        ]
    ] = Input(1.0),
    reset: Input[
        Annotated[
            bool,
            Label("Reset"),
            Description("While on, holds the wait at its start; once off, waits and fires again"),
        ]
    ] = Input(False),
    fired: OutputPin[Annotated[Trigger, Description("Fires once, when `seconds` have gone by")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Fires on the first tick at or after `seconds` since the first tick, or since the last one `reset` was on."""
    waiting_since_ns: "int | None" = None
    has_fired = False

    def each_tick(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal waiting_since_ns, has_fired
        now_ns = _project_time_of(ctx)
        if waiting_since_ns is None or reset.get():
            waiting_since_ns, has_fired = now_ns, False
        if has_fired or reset.get():
            return
        if now_ns - waiting_since_ns >= round(seconds.get() * NANOSECONDS_PER_SECOND):
            has_fired = True
            fired.write(True, now_ns)

    return each_tick
