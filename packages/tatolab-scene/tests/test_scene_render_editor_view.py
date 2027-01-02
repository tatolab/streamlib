# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The frame program a Scene Render draws its editor view as: declared once, and run each frame from what
that frame changes, whichever way the editor looks."""

from __future__ import annotations

from pathlib import Path
from typing import Any

from scene_render_stand_ins import EditorViewInputs, a_camera_at, a_scene_render, kernel_labeled
from tatolab.scene.scene_state import AddedLight, SceneState
from tatolab.sdk import Vector3
from test_scene_render_cameras import a_scene_of_two_cameras

THE_EDITOR_VIEWS_PROGRAM = "scene render of the editor view"


def an_editor_view_of_everything(tmp_path: Path) -> "tuple[EditorViewInputs, Any, Any]":
    """A Scene Render whose editor view shows its grid and outlines."""
    editor = EditorViewInputs()
    editor.camera.value = a_camera_at((0.0, 3.0, 3.0), (0.0, 0.0, 0.0))
    editor.ground_grid.value = editor.outlines.value = True
    each_frame, ctx, states, _, _ = a_scene_render(editor=editor)
    states.waiting.append(SceneState(a_scene_of_two_cameras(tmp_path).source, lights=(AddedLight("Lamp", "sphere"),)))
    return editor, lambda: each_frame(ctx), ctx


def test_an_editor_view_that_turns_and_grows_is_declared_once_and_sends_no_pass_list(tmp_path: Path):
    editor, draw_a_frame, ctx = an_editor_view_of_everything(tmp_path)
    draw_a_frame()
    gpu, grid = ctx.gpu_limited_access, kernel_labeled(ctx, "scene-render-ground-grid")
    lists, pass_list = [], gpu.pass_list
    gpu.pass_list = lambda: lists.append(1) or pass_list()

    for step in range(1, 6):
        editor.camera.value = a_camera_at((0.5 * step, 3.0, 3.0), (0.0, 0.0, 0.0))
        editor.width.value = 48 + 2 * step
        draw_a_frame()

    assert len(gpu.frame_programs[THE_EDITOR_VIEWS_PROGRAM].declarations) == 1
    assert lists == [], "what a frame changes reaches the engine through shared memory alone"
    assert len({draw["push_constants"] for draw in grid.draws}) == 6, "each seen from where the editor looks"
    sizes = [(write.width, write.height) for write in editor.editor_view.writes]
    assert sizes == [(48 + 2 * step, 36) for step in range(6)]


def test_another_prim_looked_through_is_outlined_without_declaring_the_program_again(tmp_path: Path):
    editor, draw_a_frame, ctx = an_editor_view_of_everything(tmp_path)
    draw_a_frame()
    editor.through_camera.value = "/Wide"
    draw_a_frame()

    every, fewer = (draw["instance_count"] for draw in kernel_labeled(ctx, "scene-render-outlines").draws)
    assert 0 < fewer < every, "the camera looked through has no outline"
    assert len(ctx.gpu_limited_access.frame_programs[THE_EDITOR_VIEWS_PROGRAM].declarations) == 1


def test_a_pick_draws_over_a_depth_of_its_own(tmp_path: Path):
    editor, draw_a_frame, ctx = an_editor_view_of_everything(tmp_path)
    editor.pick_at.value = Vector3(10.0, 10.0, 1.0)
    draw_a_frame()

    (meshes,) = ctx.gpu_full_access.kernels[2].draws
    (outlines,) = kernel_labeled(ctx, "scene-render-outlines-pick").draws
    assert meshes["depth_target"] is outlines["depth_target"]
    assert (meshes["depth_target"].width, meshes["depth_target"].height) == (48, 36)
    assert "keep" not in meshes, "cleared, then drawn into"
    assert meshes["depth_target"] is not kernel_labeled(ctx, "scene-render-ground-grid").draws[-1]["depth_target"]
