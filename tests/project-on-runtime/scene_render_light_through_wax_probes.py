# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The node of the light through wax test that reports the color of the two slabs Scene Render draws."""

import json
import traceback
from typing import Annotated, Callable

from scene_render_frame_program_probes import pixels_once_drawn
from tatolab.sdk import InputPin, RuntimeContextLimitedAccess, StreamDelivery, Texture, log, node


@node(execution="reactive")
def ReportsTheColorOfEachHalf(
    *,
    picture: InputPin[Annotated[Texture, StreamDelivery("newest")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Reports the average red, green and blue, from 0 to 255, of a patch in the middle of each half of
    the picture, each time they change."""
    reported: "dict | None" = None

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal reported
        frame = picture.read()
        if frame is None or (reported is not None and "failure" in reported):
            return
        try:
            held = pixels_once_drawn(frame)
            height, width = held.shape[:2]
            rows = slice(height // 2 - 4, height // 2 + 4)
            colors = [
                held[rows, middle - 4 : middle + 4, :3].reshape(-1, 3).mean(axis=0).round(1).tolist()
                for middle in (width // 4, 3 * width // 4)
            ]
            seen = {"left": colors[0], "right": colors[1]}
        except BaseException:  # noqa: BLE001 — reported for the asserting test
            seen = {"failure": traceback.format_exc()}
        if seen != reported:
            reported = seen
            log.info("MARKER:PROBE_RESULT " + json.dumps(seen))

    return each_frame
