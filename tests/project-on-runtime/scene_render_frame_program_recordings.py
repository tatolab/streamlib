# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What Scene Render reports of each of its frames, read back from a performance recording of the
project it runs in."""

from __future__ import annotations

import time
from typing import Any

from local_api_client import LocalApiClient

#: The names Scene Render reports each frame's values under.
REQUEST_BYTES = "bytes of requests to the engine"
FACE_POINTS = "face points"
DECLARATIONS = "frame program declarations"
VALUE_BYTES = "frame program value bytes"
CAMERA_TIME_CODE = "camera time code"

#: How long `a_recording_of_frames` records for, each once the one before held too few frames;
#: the longest within the 300 seconds a recording may be.
SECONDS_RECORDED = (10.0, 40.0, 160.0, 290.0)


class SceneRenderFramesRecorded:
    """A performance recording of the project `project_id`, which holds one Scene Render, from now
    until `stop`, or until it is as long as a recording may be."""

    def __init__(self, local_api: LocalApiClient, project_id: str) -> None:
        self._local_api = local_api
        self._recording = {
            "recording_id": local_api.call_tool("start_recording", {"project_id": project_id})["recording_id"]
        }

    def stop(self) -> None:
        """End the recording, after which it says what it holds."""
        self._local_api.call_tool("stop_recording", self._recording)

    def values_of_each_frame(self, name: str) -> "list[int]":
        """What each recorded frame reported as `name`, one of those above, in order."""
        values = self.values_of_each_frame_held(name)
        assert values, f"the recording holds no frame that reported `{name}`"
        return values

    def values_of_each_frame_held(self, name: str) -> "list[int]":
        """`values_of_each_frame`, and nothing of a recording that ended before a frame was drawn."""
        # One text, as a recording answers fewer rows than a long one holds frames.
        [[reported]] = self._ask(
            "select group_concat(value, ' ') from (select counter.value from counter "
            f"join track on counter.track_id = track.id where track.name = '{name}' order by counter.ts)"
        )
        return [int(float(value)) for value in (reported or "").split()]

    def _ask(self, sql: str) -> "list[list[Any]]":
        return self._local_api.call_tool("query_recording", {**self._recording, "sql": sql})["rows"]


def a_recording_of_frames(local_api: LocalApiClient, project_id: str, at_least: int) -> SceneRenderFramesRecorded:
    """A recording, ended, of `at_least` frames or more drawn from now on."""
    held: "list[int]" = []
    for seconds in SECONDS_RECORDED:
        frames = SceneRenderFramesRecorded(local_api, project_id)
        time.sleep(seconds)
        frames.stop()
        held.append(len(frames.values_of_each_frame_held(REQUEST_BYTES)))
        if held[-1] >= at_least:
            return frames
    raise AssertionError(f"Scene Render drew {held} frames in {SECONDS_RECORDED} seconds, not {at_least}")
