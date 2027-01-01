# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Scene Render playing its camera's time samples moves the camera one time code a frame
drawn, from its first sample to its last and again, and stands it at its default values while
it does not play."""

from __future__ import annotations

from pathlib import Path
from typing import Any

import pytest
from scene_render_stand_ins import A_ROOM_WITH_A_FLOOR_USDA, PassListStandIn, ValueInput, a_scene_render
from tatolab.scene import SceneState

A_CAMERA_PANNING_OVER_THREE_TIME_CODES = """
def Camera "Shot"
{
    double3 xformOp:translate = (0, 3, 4)
    double3 xformOp:translate.timeSamples = {
        0: (-1, 1, 4),
        2: (1, 1, 4),
    }
    uniform token[] xformOpOrder = ["xformOp:translate"]
}
"""


def a_room_seen_through(tmp_path: Path, camera: str) -> Path:
    room = tmp_path / "room.usda"
    room.write_text(A_ROOM_WITH_A_FLOOR_USDA + camera)
    return room


def push_constants_of_each_color_draw(ctx: Any) -> "list[bytes]":
    color_kernel, _, _ = ctx.gpu_full_access.kernels[:3]
    return [draw["push_constants"] for draw in color_kernel.draws]


def test_a_playing_camera_moves_one_time_code_a_frame_and_starts_again_after_its_last(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render(play_camera_time_samples=ValueInput(True))
    states.waiting.append(SceneState(str(a_room_seen_through(tmp_path, A_CAMERA_PANNING_OVER_THREE_TIME_CODES))))
    for _ in range(4):
        each_frame(ctx)

    at_0, at_1, at_2, at_0_again = push_constants_of_each_color_draw(ctx)
    assert len({at_0, at_1, at_2}) == 3, "each time code stands the camera somewhere else"
    assert at_0_again == at_0, "after its last time code it plays from the first again"
    assert ctx.values["camera time code"] == [0.0, 1.0, 2.0, 0.0]


def test_a_camera_that_does_not_play_stands_at_its_default_values_and_reports_no_time_code(tmp_path: Path):
    playing = ValueInput(False)
    each_frame, ctx, states, _, _ = a_scene_render(play_camera_time_samples=playing)
    states.waiting.append(SceneState(str(a_room_seen_through(tmp_path, A_CAMERA_PANNING_OVER_THREE_TIME_CODES))))
    each_frame(ctx)
    playing.value = True
    each_frame(ctx)
    each_frame(ctx)
    playing.value = False
    each_frame(ctx)
    playing.value = True
    each_frame(ctx)

    standing, at_0, at_1, standing_again, at_0_once_more = push_constants_of_each_color_draw(ctx)
    assert standing_again == standing and standing not in (at_0, at_1)
    assert at_0_once_more == at_0, "playing again starts from the first time code"
    assert ctx.values["camera time code"] == [0.0, 1.0, 0.0]


def test_a_camera_without_time_samples_stands_still_while_playing(tmp_path: Path):
    still = 'def Camera "Shot"\n{\n    double3 xformOp:translate = (0, 1, 4)\n    uniform token[] xformOpOrder = ["xformOp:translate"]\n}\n'
    each_frame, ctx, states, _, _ = a_scene_render(play_camera_time_samples=ValueInput(True))
    states.waiting.append(SceneState(str(a_room_seen_through(tmp_path, still))))
    each_frame(ctx)
    each_frame(ctx)

    first, second = push_constants_of_each_color_draw(ctx)
    assert first == second
    assert "camera time code" not in ctx.values


def test_a_frame_that_is_not_published_keeps_its_time_code_and_reports_nothing(tmp_path: Path):
    width = ValueInput(64)
    each_frame, ctx, states, _, _ = a_scene_render(width=width, play_camera_time_samples=ValueInput(True))
    states.waiting.append(SceneState(str(a_room_seen_through(tmp_path, A_CAMERA_PANNING_OVER_THREE_TIME_CODES))))
    each_frame(ctx)
    # The depth targets are refused at the new size, so this frame draws nothing.
    width.value = 65
    ctx.gpu_limited_access.refusing = "depth32_float"
    each_frame(ctx)
    # The batch holding the depth copy is refused, so this frame is never published.
    ctx.gpu_limited_access.refusing = "copy"
    with pytest.raises(RuntimeError):
        each_frame(ctx)
    each_frame(ctx)

    assert ctx.values["camera time code"] == [0.0, 1.0]


def test_a_span_ending_between_time_codes_plays_its_last_sample_before_starting_again(tmp_path: Path):
    camera = A_CAMERA_PANNING_OVER_THREE_TIME_CODES.replace("2: (1, 1, 4)", "1.5: (1, 1, 4)")
    each_frame, ctx, states, _, _ = a_scene_render(play_camera_time_samples=ValueInput(True))
    states.waiting.append(SceneState(str(a_room_seen_through(tmp_path, camera))))
    for _ in range(4):
        each_frame(ctx)

    assert ctx.values["camera time code"] == [0.0, 1.0, 1.5, 0.0]


def test_each_frame_reports_how_it_was_handed_over(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(str(a_room_seen_through(tmp_path, ""))))
    each_frame(ctx)

    assert ctx.values["pass building ms"][0] >= PassListStandIn.BUILDING_MS, "the list's time and the batch's"
    assert {name: ctx.values[name] for name in ctx.values if name.startswith("submission")} == {
        "submission ms": [(PassListStandIn.RETURNED_NS - PassListStandIn.SENT_NS) / 1e6],
        "submission, on the wire ms": [PassListStandIn.WIRE_MS],
        "submission, decoding ms": [PassListStandIn.PARENT_DECODE_MS],
        "submission, resolving bindings ms": [PassListStandIn.BINDING_RESOLUTION_MS],
        "submission, recording commands ms": [PassListStandIn.THROUGH_THE_SUBMIT_MS],
        "submission, other work ms": [PassListStandIn.PARENT_OTHER_MS],
        "submission, blocked on the GPU ms": [0.125],
    }
