# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The Python probe nodes of a camera driving the project's beat: a continuous node on the beat
and a reactive node following it, each reporting the frame it read on each of its runs."""

import json
from typing import Annotated, Callable, Optional

from tatolab.sdk import (
    InputPin,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    Texture,
    log,
    node,
)

NewestFrame = InputPin[Annotated[Texture, StreamDelivery("newest")]]


def report_the_frame_read(
    marker_name: str, ctx: RuntimeContextLimitedAccess, frame: Optional[Texture]
) -> None:
    tick = ctx.tick
    log.info(
        f"MARKER:{marker_name} "
        + json.dumps(
            {
                "tick": tick.index if tick is not None else None,
                "tick_ns": tick.time_ns if tick is not None else None,
                "ticks_skipped": tick.ticks_skipped if tick is not None else None,
                "frame_tick": frame.beat_tick if frame is not None else None,
                "frame_ns": frame.timestamp_ns if frame is not None else None,
            }
        )
    )


@node(execution="continuous")
def ReportsTheFrameEachTickReads(
    *, frames: NewestFrame
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Reads the newest frame on each tick of the beat and reports it with the tick."""

    def each_tick(ctx: RuntimeContextLimitedAccess) -> None:
        report_the_frame_read("CONTINUOUS_READ", ctx, frames.read())

    return each_tick


@node(execution="reactive")
def ReportsTheFrameItFollows(
    *, frames: NewestFrame
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Follows the beat its camera drives and reports the frame each run reads with its tick."""

    def each_run(ctx: RuntimeContextLimitedAccess) -> None:
        report_the_frame_read("FOLLOWER_READ", ctx, frames.read())

    return each_run
