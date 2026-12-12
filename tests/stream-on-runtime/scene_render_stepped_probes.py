# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The node of the stepped-clock picture test that hashes every picture Scene Render draws, by the
stream time it carries."""

import hashlib
import json
import os
import traceback
from typing import Annotated, Callable

import numpy
from tatolab.stream import (
    InputPin,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    Texture,
    log,
    node,
)

RESULT_MARKER = "MARKER:PROBE_RESULT "
#: How many pictures the hasher reads before it reports their hashes.
PICTURES_HASHED = 40


@node(execution="reactive")
def HashesEachPicture(
    *,
    picture: InputPin[Annotated[Texture, StreamDelivery("ordered")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Hashes the pixels of each picture it receives, with its stream time and size, from the first
    one Scene Render drew, and reports the first `PICTURES_HASHED` of them. The fully transparent
    pictures the runtime sends in Scene Render's place until the scene arrives are left out: how
    many steps pass before it arrives differs from run to run."""
    hashed: "list[dict]" = []
    reported = False

    def report(observation: dict) -> None:
        log.info(RESULT_MARKER + json.dumps({"probe": "picture hashes", "pid": os.getpid(), **observation}))

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal reported
        frame = picture.read()
        if frame is None or reported:
            return
        try:
            with frame.cpu() as pixels:
                held = numpy.ascontiguousarray(pixels)
                if not hashed and not held.any():
                    return
                hashed.append(
                    {
                        "stream_time_ns": frame.timestamp_ns,
                        "shape": list(held.shape),
                        "sha256": hashlib.sha256(held.tobytes()).hexdigest(),
                    }
                )
        except BaseException:  # noqa: BLE001 — reported for the asserting test
            reported = True
            report({"failure": traceback.format_exc()})
            return
        if len(hashed) == PICTURES_HASHED:
            reported = True
            report({"pictures": hashed})

    return each_frame
