# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Scene Render node's `face_points`: the points a Face landmarks node hands on are bound to
the vertex stage where they are on the GPU, counted in the push constants, and kept until new
ones arrive; points it cannot read are warned of once."""

from __future__ import annotations

import struct
from pathlib import Path
from typing import Any

import pytest
import tatolab.scene.scene_render_face_points
from scene_render_stand_ins import EditorViewInputs, StatesArriving, a_camera_at, a_scene_render, the_room
from tatolab.scene import SceneState
from tatolab.scene.scene_render_shaders import (
    FACE_POINT_COUNT_SHIFT,
    FLAG_Z_UP,
    SCENE_RENDER_PUSH_CONSTANT_FORMAT,
)
from tatolab.sdk import Tensor

#: Where `flags` is among the push constants.
FLAGS_AT = 16 + 3 + 1 + 3 + 1 + 1 + 1 + 1


class GpuPoints:
    """A GPU attribute of a Tensor: a tensor surface, as Face landmarks writes its points."""

    def __init__(self, surface_id: str, shape: "tuple[int, ...]" = (478, 3), dtype: str = "float32") -> None:
        self.surface_id, self.shape, self.dtype = surface_id, shape, dtype


class CpuPoints:
    """A CPU attribute of a Tensor, which has no surface to bind."""

    def __init__(self) -> None:
        self.shape, self.dtype = (478, 3), "float32"


def face_points_of(attributes: "dict[str, Any]") -> Tensor:
    return Tensor(attributes, timestamp_ns=0)


def flags_drawn(draw: "dict[str, Any]") -> int:
    return struct.unpack(SCENE_RENDER_PUSH_CONSTANT_FORMAT, draw["push_constants"])[FLAGS_AT]


def drawn_with(tmp_path: Path, *arriving: "Tensor | None") -> "tuple[list[dict[str, Any]], Any]":
    """Each color draw of a room, a frame for each Tensor arriving, `None` for a frame with none."""
    face_points = StatesArriving()
    each_frame, ctx, states, _, _ = a_scene_render(face_points=face_points)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    for tensor in arriving:
        face_points.waiting = [tensor] if tensor is not None else []
        each_frame(ctx)
    return ctx.gpu_full_access.kernels[0].draws, ctx


def test_with_no_points_wired_the_draw_binds_a_buffer_of_none_and_counts_none(tmp_path: Path):
    draws, ctx = drawn_with(tmp_path, None, None)

    (nothing_held,) = [buffer for buffer in ctx.gpu_limited_access.storage_buffers if buffer.shape[1] == 3]
    assert (nothing_held.shape, nothing_held.dtype) == ([1, 3], "float32")
    for draw in draws:
        assert draw["bindings"]["face_points"] is nothing_held
        assert flags_drawn(draw) >> FACE_POINT_COUNT_SHIFT == 0


def test_points_on_the_gpu_are_bound_where_they_are_and_counted(tmp_path: Path):
    draws, _ = drawn_with(tmp_path, face_points_of({"points": GpuPoints("points-1")}))

    (draw,) = draws
    assert draw["bindings"]["face_points"] == "points-1"
    assert flags_drawn(draw) >> FACE_POINT_COUNT_SHIFT == 478
    assert flags_drawn(draw) & FLAG_Z_UP == 0, "the count leaves the other flags as they are"


def test_the_last_points_stay_bound_until_new_ones_arrive(tmp_path: Path):
    draws, _ = drawn_with(
        tmp_path,
        face_points_of({"points": GpuPoints("points-1")}),
        None,
        face_points_of({"points": GpuPoints("points-2", shape=(468, 3))}),
    )

    assert [draw["bindings"]["face_points"] for draw in draws] == ["points-1", "points-1", "points-2"]
    assert [flags_drawn(draw) >> FACE_POINT_COUNT_SHIFT for draw in draws] == [478, 478, 468]


@pytest.mark.parametrize(
    ("attributes", "refusal"),
    [
        ({"boxes": GpuPoints("boxes")}, "the Tensor holds no `points`, only ['boxes']"),
        ({"points": CpuPoints()}, "its `points` are on the CPU, not the GPU"),
        ({"points": GpuPoints("flat", shape=(1434,))}, "its `points` are float32[1434], not float32[n, 3]"),
        ({"points": GpuPoints("halves", dtype="float16")}, "its `points` are float16[478, 3], not float32[n, 3]"),
        (
            {"points": GpuPoints("cloud", shape=(1025, 3))},
            "it holds 1025 points, more than the 1024 it draws a face from",
        ),
    ],
)
def test_points_the_vertex_stage_cannot_read_are_warned_of_once_and_leave_the_points_held(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, attributes: "dict[str, Any]", refusal: str
):
    warnings: "list[str]" = []
    monkeypatch.setattr(tatolab.scene.scene_render_face_points.log, "warning", warnings.append)
    unreadable = face_points_of(attributes)
    draws, _ = drawn_with(
        tmp_path, face_points_of({"points": GpuPoints("points-1")}), unreadable, unreadable
    )

    assert [draw["bindings"]["face_points"] for draw in draws] == ["points-1"] * 3
    assert warnings == [f"Scene Render draws no live face from the face points wired in: {refusal}"]


def test_points_arriving_run_from_the_program_declared_once(tmp_path: Path):
    arriving = [face_points_of({"points": GpuPoints(f"points-{number}")}) for number in range(1, 6)]
    draws, ctx = drawn_with(tmp_path, None, arriving[0], None, *arriving[1:], None)

    (program,) = ctx.gpu_limited_access.frame_programs.values()
    assert len(program.declarations) == 1, "declared at the first frame; points arriving declare nothing"
    assert [draw["bindings"]["face_points"] for draw in draws[1:]] == [
        "points-1", "points-1", "points-2", "points-3", "points-4", "points-5", "points-5",
    ], "each frame imports the points held"


def test_the_editor_view_binds_the_points_held_themselves(tmp_path: Path):
    face_points = StatesArriving()
    editor = EditorViewInputs()
    each_frame, ctx, states, _, _ = a_scene_render(face_points=face_points, editor=editor)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    editor.camera.value = a_camera_at((0.0, 2.0, 4.0), (0.0, 0.0, 0.0))
    face_points.waiting = [face_points_of({"points": GpuPoints("points-1")})]
    each_frame(ctx)

    frame_draw, editor_draw = ctx.gpu_full_access.kernels[0].draws
    assert frame_draw["bindings"]["face_points"] == editor_draw["bindings"]["face_points"] == "points-1"


def test_the_points_are_imported_of_their_shape_and_another_count_declares_again(tmp_path: Path):
    draws, ctx = drawn_with(
        tmp_path,
        face_points_of({"points": GpuPoints("points-1")}),
        face_points_of({"points": GpuPoints("points-2")}),
        face_points_of({"points": GpuPoints("points-3", shape=(468, 3))}),
    )

    (program,) = ctx.gpu_limited_access.frame_programs.values()
    assert [[(each.kind, each.shape) for each in declared.imports if each.name == "face points"]
            for declared in program.declarations] == [
        [("storage_buffer", [478, 3])],
        [("storage_buffer", [468, 3])],
    ], "Face landmarks' 478 points, then 468, each declared once"
    assert [draw["bindings"]["face_points"] for draw in draws] == ["points-1", "points-2", "points-3"]
