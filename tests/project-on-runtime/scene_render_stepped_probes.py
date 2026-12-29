# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The node of the stepped-clock picture test that hashes the pictures Scene Render draws once its
camera moves, by the project time each carries."""

import hashlib
import json
import os
import traceback
from typing import Annotated, Callable

import numpy
from scene_render_frame_program_probes import PICTURES_IN_A_ROW_FOR_A_STEADY_ONE, STEADY_PICTURE_MARKER
from tatolab.sdk import (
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
    """Hashes the pixels of each picture it receives, with its project time and size, and reports
    the first `PICTURES_HASHED` of them from the first that differs from a picture held steady: how
    many steps pass before the scene arrives, and before Scene Render draws it through the shader it
    builds, differs from run to run. It reports the picture held steady each time
    `PICTURES_IN_A_ROW_FOR_A_STEADY_ONE` more in a row are identical. The fully transparent pictures
    the runtime sends in Scene Render's place until the scene arrives are left out."""
    hashed: "list[dict]" = []
    newest: "str | None" = None
    in_a_row = 0
    held_steady = False
    reported = False

    def report(observation: dict, marker: str = RESULT_MARKER) -> None:
        log.info(marker + json.dumps({"probe": "picture hashes", "pid": os.getpid(), **observation}))

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal reported, newest, in_a_row, held_steady
        frame = picture.read()
        if frame is None or reported:
            return
        try:
            with frame.cpu() as pixels:
                held = numpy.ascontiguousarray(pixels)
                if newest is None and not held.any():
                    return
                sha256 = hashlib.sha256(held.tobytes()).hexdigest()
                seen = {"project_time_ns": frame.timestamp_ns, "shape": list(held.shape), "sha256": sha256}
        except BaseException:  # noqa: BLE001 — reported for the asserting test
            reported = True
            report({"failure": traceback.format_exc()})
            return
        in_a_row = in_a_row + 1 if sha256 == newest else 1
        newest = sha256
        if in_a_row >= PICTURES_IN_A_ROW_FOR_A_STEADY_ONE:
            held_steady = True
            hashed.clear()
            if in_a_row % PICTURES_IN_A_ROW_FOR_A_STEADY_ONE == 0:
                report({"shape": seen["shape"], "sha256": sha256}, f"MARKER:{STEADY_PICTURE_MARKER} ")
            return
        if held_steady:
            hashed.append(seen)
        if len(hashed) == PICTURES_HASHED:
            reported = True
            report({"pictures": hashed})

    return each_frame
