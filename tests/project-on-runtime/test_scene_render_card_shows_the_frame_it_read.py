# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Scene Render camera card keeps each video frame under the time of the frame its pixels are of,
though the GPU still writes a frame as Scene Render reads it.

The video plays on an interval of its own, and the GPU finishes one of its frames several ticks of
the beat after it is written. Scene Render draws the frame before meanwhile. A mask then arrives
carrying the held-back frame's time, and the card shows the video frame kept under that time.
"""

import sys
from collections.abc import Callable
from pathlib import Path

import pytest

from conftest import TatolabdUnderTest
from project_runs_on_tatolabd import write_a_one_comp_project_of_a_suite_comp_function
from scene_render_card_held_back_probes import CARD_COLOR_MARKER, HELD_FRAME_MARKER
from scene_render_frame_program_projects import (
    the_stand_in_scene_with_a_held_back_frame_in_its_camera_card,
    write_the_stand_in_scene_seen_from_a_still_camera,
)
from test_moq_gateway_nodes import set_input_values_while_playing

pytestmark = [
    pytest.mark.requires_gpu,
    # A device exporting none finishes a frame before it answers the draw, so it holds none back.
    pytest.mark.rig_only_capability(reason="timeline semaphore export"),
    pytest.mark.skipif(
        sys.platform == "darwin",
        reason="a Mac's engine hands a frame on once the GPU has finished it, so none is held back",
    ),
]

#: Longest the scene may take to load and be drawn, and the video to play through once asked.
FIRST_PICTURE_TIMEOUT_SECONDS = 600.0
PLAYED_THROUGH_TIMEOUT_SECONDS = 60.0
#: The shortest hold that proves anything: two ticks of a 60 Hz beat.
SHORTEST_HOLD_MS = 34.0


def test_a_mask_shows_the_frame_it_was_found_in_though_the_gpu_held_that_frame_back(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
    tmp_path: Path,
):
    """Mental-revert: keep each copy under the time of the frame named and name each frame once,
    and the mask shows the color from before the held-back frame, whose pixels were copied under
    its time."""
    project_directory = tmp_path / "held-back"
    run = write_a_one_comp_project_of_a_suite_comp_function(
        project_directory, the_stand_in_scene_with_a_held_back_frame_in_its_camera_card
    )
    write_the_stand_in_scene_seen_from_a_still_camera(project_directory, with_a_camera_card=True)
    tatolabd = start_tatolabd_running_project(run)
    project_id = tatolabd.await_the_latest_project_loaded()
    first = tatolabd.await_marker(CARD_COLOR_MARKER, timeout=FIRST_PICTURE_TIMEOUT_SECONDS)
    assert first["color"] == "before"

    set_input_values_while_playing(tatolabd.local_api_client(), project_id, [("video", "hold_a_frame", True)])
    held = tatolabd.await_marker(HELD_FRAME_MARKER, timeout=PLAYED_THROUGH_TIMEOUT_SECONDS)
    assert "failure" not in held, held["failure"]
    assert held["held_ms_past_its_write"] >= SHORTEST_HOLD_MS, (
        f"the GPU held the frame back over ticks of the beat: {held}"
    )
    colors = [first["color"]]
    while colors[-1] != "after":
        turned_to = tatolabd.await_marker(
            CARD_COLOR_MARKER, timeout=PLAYED_THROUGH_TIMEOUT_SECONDS, occurrence=len(colors) + 1
        )
        colors.append(turned_to["color"])
    # The card shows the last frame, so what it turns to next is what the mask chose.
    set_input_values_while_playing(tatolabd.local_api_client(), project_id, [("video", "write_the_mask", True)])
    once_masked = tatolabd.await_marker(
        CARD_COLOR_MARKER, timeout=PLAYED_THROUGH_TIMEOUT_SECONDS, occurrence=len(colors) + 1
    )
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    assert once_masked["color"] == "held", (
        f"the mask carries the held-back frame's time, and the card turned to the frame kept under it: "
        f"{[*colors, once_masked['color']]}"
    )
