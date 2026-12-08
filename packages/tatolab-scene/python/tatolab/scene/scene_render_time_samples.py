# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render's camera played through its transform's time samples, one time code a frame."""

from __future__ import annotations

import math
import time
from typing import Any

from tatolab.stream import log


class CameraTimeSamplesPlayed:
    """Where a stage's camera stands at each frame drawn while its time samples play.

    Frame N of the play draws the camera at time code `first + N`, from the first time sample
    of its transform to the last and then again from the first; a span that ends between two
    whole time codes plays its last sample too. It counts frames published, not time passing,
    so a slow or refused frame never skips a time code and captured frame N is always time code
    `first + N`."""

    def __init__(self) -> None:
        # What is playing: the stage, the camera's path and its span, and the frames drawn of it.
        self._playing: "tuple[Any, str, tuple[float, float]] | None" = None
        self._frames_drawn = 0
        self.time_code: "float | None" = None
        """The time code the last frame was drawn at, or `None` when nothing plays."""

    def stop(self) -> None:
        """Play from the first time code again when next asked."""
        self._playing, self._frames_drawn, self.time_code = None, 0, None

    def camera_world_for_this_frame(
        self, playing: bool, stage: Any, camera_path: "str | None"
    ) -> "list[float] | None":
        """The camera's world transform at this frame's time code, as a Transform's sixteen
        numbers row by row, or `None` while not `playing` and for a stage with no camera or one
        whose transform holds no time samples, which is drawn as it stands."""
        if not playing or camera_path is None:
            self.stop()
            return None
        span = stage.transform_time_span_of(camera_path)
        if span is None:
            self.stop()
            return None
        if (
            self._playing is None
            or self._playing[0] is not stage
            or self._playing[1:] != (camera_path, span)
        ):
            self._playing, self._frames_drawn = (stage, camera_path, span), 0
        first, last = span
        whole_steps = math.floor(last - first)
        ends_between_time_codes = first + whole_steps < last
        step = self._frames_drawn % (whole_steps + 1 + ends_between_time_codes)
        self.time_code = first + step if step <= whole_steps else last
        return stage.world_transform_at(camera_path, self.time_code)

    def the_frame_was_published(self, began: float) -> None:
        """Move on to the next time code once this frame's picture is published, and while the
        camera plays write one debug record for the frame that began at `began`, a
        `time.perf_counter()`: how long it took and the time code it was drawn at, so a
        captured run's frame times and its frames' time codes can be read back from its log.
        Nothing while it does not play, as each record crosses to the runtime."""
        if self.time_code is None:
            return
        self._frames_drawn += 1
        log.debug(
            "Scene Render drew a frame",
            whole_frame_ms=(time.perf_counter() - began) * 1000.0,
            time_code=self.time_code,
        )
