# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The Python probe nodes of a reactive node following the project's beat: two continuous nodes
on the beat, one slower than the other, feeding a reactive node that reports each of its runs."""

import json
import time
from typing import Annotated, Callable, Optional

from tatolab.sdk import (
    InputPin,
    OutputPin,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    log,
    node,
)


def report(marker_name: str, payload: "dict[str, object]") -> None:
    log.info(f"MARKER:{marker_name} {json.dumps(payload)}")


@node(execution="continuous")
def WritesItsTickOnTheBeat(
    *, ticks: OutputPin[int]
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Writes the tick of each of its runs, once on each tick of the beat."""

    def each_tick(ctx: RuntimeContextLimitedAccess) -> None:
        if ctx.tick is not None:
            ticks.write(ctx.tick.index)

    return each_tick


@node(execution="continuous")
def WritesItsTickOnTheBeatAfterAPause(
    *, ticks: OutputPin[int]
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Writes the tick of each of its runs a few milliseconds into it, so its message arrives
    after the other upstream's on every tick."""

    def each_tick(ctx: RuntimeContextLimitedAccess) -> None:
        time.sleep(0.003)
        if ctx.tick is not None:
            ticks.write(ctx.tick.index)

    return each_tick


@node(execution="reactive")
def ReportsTheTickOfEachRun(
    *,
    quicker: InputPin[Annotated[int, StreamDelivery("newest")]],
    slower: InputPin[Annotated[int, StreamDelivery("newest")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Reports each run: the tick it ran on, and the tick each upstream wrote what it read."""

    def each_run(ctx: RuntimeContextLimitedAccess) -> None:
        tick: Optional[int] = ctx.tick.index if ctx.tick is not None else None
        report(
            "FOLLOWER_RAN",
            {"tick": tick, "quicker": quicker.read(), "slower": slower.read()},
        )

    return each_run
