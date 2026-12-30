# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Scene Render playing its camera's time samples moves the camera one time code a frame
drawn, from its first sample to its last and again, and stands it at its default values while
it does not play."""

from __future__ import annotations

from pathlib import Path
from types import SimpleNamespace
from typing import Any

import pytest
import tatolab.scene.scene_render
import tatolab.scene.scene_render_timings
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


@pytest.fixture
def frames_logged(monkeypatch: pytest.MonkeyPatch) -> "list[dict[str, Any]]":
    logged: "list[dict[str, Any]]" = []
    monkeypatch.setattr(
        tatolab.scene.scene_render_timings.log,
        "debug",
        lambda message, **attrs: logged.append(attrs),
    )
    return logged


def test_a_playing_camera_moves_one_time_code_a_frame_and_starts_again_after_its_last(
    tmp_path: Path, frames_logged: "list[dict[str, Any]]"
):
    each_frame, ctx, states, _, _ = a_scene_render(play_camera_time_samples=ValueInput(True))
    states.waiting.append(SceneState(str(a_room_seen_through(tmp_path, A_CAMERA_PANNING_OVER_THREE_TIME_CODES))))
    for _ in range(4):
        each_frame(ctx)

    at_0, at_1, at_2, at_0_again = push_constants_of_each_color_draw(ctx)
    assert len({at_0, at_1, at_2}) == 3, "each time code stands the camera somewhere else"
    assert at_0_again == at_0, "after its last time code it plays from the first again"
    assert [record["time_code"] for record in frames_logged] == [0.0, 1.0, 2.0, 0.0]
    assert all(record["whole_frame_ms"] >= 0.0 for record in frames_logged)


def test_a_camera_that_does_not_play_stands_at_its_default_values_and_logs_no_frame(
    tmp_path: Path, frames_logged: "list[dict[str, Any]]"
):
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
    assert [record["time_code"] for record in frames_logged] == [0.0, 1.0, 0.0]


def test_a_camera_without_time_samples_stands_still_while_playing(
    tmp_path: Path, frames_logged: "list[dict[str, Any]]"
):
    still = 'def Camera "Shot"\n{\n    double3 xformOp:translate = (0, 1, 4)\n    uniform token[] xformOpOrder = ["xformOp:translate"]\n}\n'
    each_frame, ctx, states, _, _ = a_scene_render(play_camera_time_samples=ValueInput(True))
    states.waiting.append(SceneState(str(a_room_seen_through(tmp_path, still))))
    each_frame(ctx)
    each_frame(ctx)

    first, second = push_constants_of_each_color_draw(ctx)
    assert first == second
    assert frames_logged == []


def test_a_frame_that_is_not_published_keeps_its_time_code_and_logs_nothing(
    tmp_path: Path, frames_logged: "list[dict[str, Any]]"
):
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

    assert [record["time_code"] for record in frames_logged] == [0.0, 1.0]


def test_a_span_ending_between_time_codes_plays_its_last_sample_before_starting_again(
    tmp_path: Path, frames_logged: "list[dict[str, Any]]"
):
    camera = A_CAMERA_PANNING_OVER_THREE_TIME_CODES.replace("2: (1, 1, 4)", "1.5: (1, 1, 4)")
    each_frame, ctx, states, _, _ = a_scene_render(play_camera_time_samples=ValueInput(True))
    states.waiting.append(SceneState(str(a_room_seen_through(tmp_path, camera))))
    for _ in range(4):
        each_frame(ctx)

    assert [record["time_code"] for record in frames_logged] == [0.0, 1.0, 1.5, 0.0]


def test_asked_to_record_each_frame_a_still_camera_records_its_period_wait_earlier_gpu_time_and_submission_split(
    tmp_path: Path, frames_logged: "list[dict[str, Any]]"
):
    each_frame, ctx, states, _, _ = a_scene_render(record_each_frame=ValueInput(True))
    states.waiting.append(SceneState(str(a_room_seen_through(tmp_path, ""))))
    for _ in range(3):
        each_frame(ctx)

    first, *later = frames_logged
    assert len(later) == 2
    assert "frame_period_ms" not in first, "the first frame has none before it"
    assert all(record["frame_period_ms"] > 0.0 for record in later)
    assert "gpu_ms" not in first and "gpu_execution_ms" not in first, (
        "the first frame's GPU times arrive with the next frame's submission"
    )
    for record in later:
        assert record["gpu_ms"] > 0.0 and record["gpu_ms"] % PassListStandIn.DRAW_MS == 0.0
        assert record["gpu_execution_ms"] == PassListStandIn.GPU_EXECUTION_MS
    for record in frames_logged:
        assert "time_code" not in record, "no camera plays"
        assert record["whole_frame_ms"] >= 0.0
        assert record["gpu_wait_ms"] == PassListStandIn.GPU_WAIT_MS
        assert record["cpu_ms_through_the_submit"] == PassListStandIn.THROUGH_THE_SUBMIT_MS
        assert record["recording_ms"] == PassListStandIn.THROUGH_THE_SUBMIT_MS
        assert record["wire_ms"] == PassListStandIn.WIRE_MS
        assert record["parent_decode_ms"] == PassListStandIn.PARENT_DECODE_MS
        assert record["binding_resolution_ms"] == PassListStandIn.BINDING_RESOLUTION_MS
        assert record["parent_other_ms"] == PassListStandIn.PARENT_OTHER_MS
        assert "queue_wait_ms" not in record, "a submission returns at its submit, queued for nothing"
        assert record["pass_building_ms"] >= PassListStandIn.BUILDING_MS, "the list's time and the batch's"
        assert record["submission_began_ns"] == PassListStandIn.SENT_NS
        assert record["submission_ended_ns"] == PassListStandIn.RETURNED_NS


def test_each_frame_reports_how_it_was_handed_over_without_being_asked_to_record_it(tmp_path: Path):
    anti_aliasing = ValueInput(False)
    each_frame, ctx, states, _, _ = a_scene_render(anti_aliasing=anti_aliasing)
    states.waiting.append(SceneState(str(a_room_seen_through(tmp_path, ""))))
    each_frame(ctx)

    assert ctx.values["pass building ms"] >= PassListStandIn.BUILDING_MS, "the list's time and the batch's"
    assert {name: ctx.values[name] for name in ctx.values if name.startswith("submission")} == {
        "submission ms": (PassListStandIn.RETURNED_NS - PassListStandIn.SENT_NS) / 1e6,
        "submission, on the wire ms": PassListStandIn.WIRE_MS,
        "submission, decoding ms": PassListStandIn.PARENT_DECODE_MS,
        "submission, resolving bindings ms": PassListStandIn.BINDING_RESOLUTION_MS,
        "submission, recording commands ms": PassListStandIn.THROUGH_THE_SUBMIT_MS,
        "submission, other work ms": PassListStandIn.PARENT_OTHER_MS,
        "submission, blocked on the GPU ms": 0.125,
    }
    assert (ctx.values["frame program ticks"], ctx.values["frame program declarations"]) == (1, 1)
    anti_aliasing.value = True
    each_frame(ctx)
    assert (ctx.values["frame program ticks"], ctx.values["frame program declarations"]) == (2, 2)


def test_a_frame_of_more_passes_than_the_engine_times_records_its_whole_gpu_time(
    tmp_path: Path, frames_logged: "list[dict[str, Any]]", monkeypatch: pytest.MonkeyPatch
):
    monkeypatch.setattr(PassListStandIn, "PASSES_WITHOUT_A_TIME", 9)
    each_frame, ctx, states, _, _ = a_scene_render(record_each_frame=ValueInput(True))
    states.waiting.append(SceneState(str(a_room_seen_through(tmp_path, ""))))
    for _ in range(2):
        each_frame(ctx)

    assert "gpu_ms" not in frames_logged[0]
    assert frames_logged[1]["gpu_ms"] == PassListStandIn.GPU_EXECUTION_MS, "not the sum of the passes timed"


def test_a_frame_two_earlier_frames_times_arrive_with_records_both(
    tmp_path: Path, frames_logged: "list[dict[str, Any]]", monkeypatch: pytest.MonkeyPatch
):
    passes_drawn_of_a_frame = tatolab.scene.scene_render.passes_drawn_of_a_frame

    def with_an_older_frames_times(frame: Any, *arguments: Any) -> Any:
        frame.gpu_times_of_completed_ticks = [
            SimpleNamespace(gpu_time_of_each_pass=[("one", 3.0), ("two", 1.0)], passes_without_a_time=0, gpu_execution_ms=4.5),
            *frame.gpu_times_of_completed_ticks,
        ]
        return passes_drawn_of_a_frame(frame, *arguments)

    each_frame, ctx, states, _, _ = a_scene_render(record_each_frame=ValueInput(True))
    states.waiting.append(SceneState(str(a_room_seen_through(tmp_path, ""))))
    each_frame(ctx)
    monkeypatch.setattr(tatolab.scene.scene_render, "passes_drawn_of_a_frame", with_an_older_frames_times)
    each_frame(ctx)

    first, second = frames_logged
    assert "gpu_ms_of_the_frames_before_the_latest" not in first
    assert second["gpu_ms_of_the_frames_before_the_latest"] == [4.0]
    assert second["gpu_ms"] % PassListStandIn.DRAW_MS == 0.0, "the latest frame's own"
