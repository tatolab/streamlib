# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Probes that say, as they go, that a device node's frames keep reaching the next node.

Each logs one marker line every so many frames it reads, so a test reads frames still flowing
after a device switch off the markers that come after it.
"""

from typing import Annotated, Callable

from tatolab.stream import (
    Audio,
    InputPin,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    Texture,
    log,
    node,
)

VIDEO_FRAMES_READ_MARKER = "MARKER:VIDEO_FRAMES_READ "
AUDIO_BLOCKS_READ_MARKER = "MARKER:AUDIO_BLOCKS_READ "

#: A third of a second at 30 frames a second.
VIDEO_FRAMES_A_MARKER = 10
#: About a fifth of a second of 10 ms blocks.
AUDIO_BLOCKS_A_MARKER = 20


@node(execution="reactive")
def CountsTheVideoFramesItReads(
    *,
    video_from_upstream: InputPin[Annotated[Texture, StreamDelivery("newest")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Logs how many frames it has read, every `VIDEO_FRAMES_A_MARKER` of them."""

    frames_read = 0

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal frames_read
        if video_from_upstream.read() is None:
            return
        frames_read += 1
        if frames_read % VIDEO_FRAMES_A_MARKER == 0:
            log.info(VIDEO_FRAMES_READ_MARKER + str(frames_read))

    return each_frame


@node(execution="reactive")
def CountsTheAudioBlocksItReads(
    *,
    audio_from_upstream: InputPin[Annotated[Audio, StreamDelivery("ordered")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Logs how many blocks it has read, every `AUDIO_BLOCKS_A_MARKER` of them."""

    blocks_read = 0

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal blocks_read
        # Drained to the end, so a backlog never stands in for blocks still arriving.
        while audio_from_upstream.read() is not None:
            blocks_read += 1
            if blocks_read % AUDIO_BLOCKS_A_MARKER == 0:
                log.info(AUDIO_BLOCKS_READ_MARKER + str(blocks_read))

    return each_frame
