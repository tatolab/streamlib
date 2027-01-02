# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The node of the World test that watches two worlds run side by side."""

import json
import os
from typing import Annotated, Callable

from tatolab.scene.scene_state import SceneState
from tatolab.sdk import Input, InputPin, RuntimeContextLimitedAccess, StreamDelivery, Trigger, log, node

RESULT_MARKER = "MARKER:PROBE_RESULT "
#: How much project time the watcher counts, from when the steady world has taken its first steps.
SECONDS_WATCHED = 6.0


@node(execution="continuous")
def WatchesTwoWorlds(
    *,
    stage: InputPin[Annotated[SceneState, StreamDelivery("newest")]],
    hit: InputPin[Trigger],
    steady_step: Input[int] = Input(0),
    stalling_step: Input[int] = Input(0),
    score: Input[float] = Input(0.0),
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Counts the steps each world takes over `SECONDS_WATCHED`, and reports them with the steady
    world's score, its hits and where the newest scene places each object."""
    started_at: "tuple[int, int, int] | None" = None
    hits = looks = 0
    newest: "SceneState | None" = None
    reported = False

    def each_look(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal started_at, hits, looks, newest, reported
        while hit.read_message() is not None:
            hits += 1
        arrived = stage.read()
        if isinstance(arrived, SceneState):
            newest = arrived
        now_ns = ctx.time if ctx.tick is None else ctx.tick.time_ns
        steps = steady_step.get(), stalling_step.get()
        if started_at is None:
            if min(steps) > 0:
                started_at = (now_ns, *steps)
            return
        looks += 1
        seconds = (now_ns - started_at[0]) / 1e9
        if seconds < SECONDS_WATCHED or reported or newest is None:
            return
        reported = True
        placed = {object_.part: object_.placement for object_ in newest.added}
        log.info(RESULT_MARKER + json.dumps({
            "probe": "two worlds", "pid": os.getpid(), "seconds": seconds, "looks": looks, "hits": hits,
            "steady_steps": steps[0] - started_at[1], "stalling_steps": steps[1] - started_at[2],
            "score": score.get(), "placed": placed,
        }))

    return each_look
