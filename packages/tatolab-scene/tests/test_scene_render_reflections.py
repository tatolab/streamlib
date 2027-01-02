# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render finds the scene's reflections after its depth and normals pass, from the frame
before's light its finish keeps, and the color pass takes them in place of the dome's; turned
off, in the editor view, or on a first frame, the dome's reflected light is left whole."""

from __future__ import annotations

import math
import shutil
import struct
import subprocess
from pathlib import Path
from typing import Any

import numpy
import pytest
from scene_render_stand_ins import (
    EditorViewInputs,
    ValueInput,
    a_camera_at,
    a_scene_render,
    kernel_labeled,
    matte_kernel,
    the_room,
)
from tatolab.scene import SceneState, scene_render_reflections
from tatolab.scene.scene_render_reflections import (
    FARTHEST_REFLECTED,
    REFLECTIONS_FORMAT,
    REFLECTIONS_LIGHT_THE_FRAME_BEFORE_BINDING,
    REFLECTIONS_NEARNESS_BINDING,
    REFLECTIONS_NORMALS_BINDING,
    REFLECTIONS_SMOOTHING_FRAGMENT_SLANG,
    REFLECTIONS_SPARSE_NEARNESS_BINDING,
    REFLECTIONS_SPARSE_NEARNESS_FRAGMENT_SLANG,
    REFLECTIONS_SPARSE_TRACE_FRAGMENT_SLANG,
    REFLECTIONS_TRACE_FRAGMENT_SLANG,
    REFLECTIONS_TRACED_BINDING,
    REFLECTIONS_VIEW_BINDING,
    REFLECTIONS_VIEW_FORMAT,
    SCENE_REFLECTIONS_BINDING,
    SCENE_REFLECTIONS_NEARNESS_BINDING,
    reflections_view,
)
from tatolab.scene.scene_render_shaders import (
    SCENE_RENDER_COLOR_FRAGMENT_SLANG,
    SCENE_RENDER_DEPTH_FRAGMENT_SLANG,
)

NEAR, FAR = 0.5, 40.0
TRACE = "scene-render-reflections"
SMOOTHING = "scene-render-reflections-smoothing"
SPARSE_TRACE = "scene-render-reflections-sparse"
SPARSE_NEARNESS_PASS = "scene-render-reflections-sparse-nearness"
#: Where the block's last row starts: the picture's size, how far a ray is followed and the phase.
LAST_ROW = 16 + 24 + 16


def a_perspective_view(eye: "numpy.ndarray") -> tuple:
    """A view from `eye` looking along -Z, 60 degrees tall and 16:9, as `DrawingTextures.view`
    hands it back."""
    focal = 1.0 / math.tan(math.radians(30.0))
    clip = numpy.array(
        [
            [focal * 9 / 16, 0.0, 0.0, 0.0],
            [0.0, focal, 0.0, 0.0],
            [0.0, 0.0, FAR / (NEAR - FAR), NEAR * FAR / (NEAR - FAR)],
            [0.0, 0.0, -1.0, 0.0],
        ]
    ) @ numpy.vstack([numpy.hstack([numpy.eye(3), -eye.reshape(3, 1)]), [0.0, 0.0, 0.0, 1.0]])
    return (list(clip.reshape(-1)), tuple(eye), (0.0, 0.0, -1.0), NEAR, FAR, False)


def block_of(draw: "dict[str, Any]") -> "tuple[float, ...]":
    return struct.unpack(REFLECTIONS_VIEW_FORMAT, draw["bindings"][REFLECTIONS_VIEW_BINDING])


def test_the_trace_reads_this_frames_clip_matrix_and_the_frame_befores_in_one_block():
    view = a_perspective_view(numpy.zeros(3))
    before = a_perspective_view(numpy.array([0.5, 0.0, 0.0]))

    block = struct.unpack(REFLECTIONS_VIEW_FORMAT, reflections_view(view, before, (1920, 1080), 11))

    assert block[:16] == pytest.approx(tuple(view[0]))
    assert block[16 + 24 : LAST_ROW] == pytest.approx(tuple(before[0]))
    assert block[LAST_ROW : LAST_ROW + 4] == (1920.0, 1080.0, FARTHEST_REFLECTED, 3.0)
    assert block[16 + 4 + 3] == NEAR and block[16 + 8 + 3] == FAR
    assert block[16 + 12 + 3] == 1.0, "a perspective view"


def test_a_first_frame_has_no_frame_before_and_reflects_only_the_dome(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)

    assert kernel_labeled(ctx, TRACE).draws == []
    stand_in = matte_kernel(ctx).draws[-1]["bindings"][SCENE_REFLECTIONS_BINDING]
    assert (stand_in.width, stand_in.height) == (1, 1)


def test_each_frame_traces_from_its_depth_and_normals_and_the_light_kept_from_the_frame_before(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    each_frame(ctx)
    surfaces, depth_kernel = matte_kernel(ctx), ctx.gpu_full_access.kernels[1]

    nearness, normals, _ = depth_kernel.draws[-1]["color_targets"]
    (trace,) = kernel_labeled(ctx, TRACE).draws
    kept = trace["bindings"][REFLECTIONS_LIGHT_THE_FRAME_BEFORE_BINDING]
    assert trace["bindings"][REFLECTIONS_NEARNESS_BINDING] is nearness
    assert trace["bindings"][REFLECTIONS_NORMALS_BINDING] is normals
    assert trace["vertex_count"] == 3 and trace["extent"] == (64, 32)
    assert REFLECTIONS_SPARSE_NEARNESS_BINDING not in trace["bindings"], "a small picture's whole depth is read"
    assert kernel_labeled(ctx, SPARSE_NEARNESS_PASS).draws == []
    (traced,) = trace["color_targets"]
    assert traced.format == REFLECTIONS_FORMAT
    smoothing = kernel_labeled(ctx, SMOOTHING).draws[-1]
    assert smoothing["bindings"] == {
        REFLECTIONS_NEARNESS_BINDING: nearness,
        REFLECTIONS_NORMALS_BINDING: normals,
        REFLECTIONS_TRACED_BINDING: traced,
    }
    (smoothed,) = smoothing["color_targets"]
    color_bindings = surfaces.draws[-1]["bindings"]
    assert color_bindings[SCENE_REFLECTIONS_BINDING] is smoothed
    assert color_bindings[SCENE_REFLECTIONS_NEARNESS_BINDING] is nearness, "the surface they were traced for"
    # Not anti-aliased, the color pass's own light is what the finish keeps for the next frame.
    color_light = surfaces.draws[-1]["color_targets"][0]
    assert kept.copied_from == color_light.surface_id
    assert block_of(trace)[16 + 24 : LAST_ROW] == pytest.approx(block_of(trace)[:16]), (
        "the frame before's view, a still camera's"
    )


def test_a_large_pictures_trace_marches_through_a_quarter_size_one_of_the_same_frames_depth(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    monkeypatch.setattr(scene_render_reflections, "MOST_PIXELS_MARCHED_WHOLE", 32 * 16)
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    each_frame(ctx)

    (sparse,) = kernel_labeled(ctx, SPARSE_NEARNESS_PASS).draws
    (trace,) = kernel_labeled(ctx, SPARSE_TRACE).draws
    assert kernel_labeled(ctx, TRACE).draws == []
    assert sparse["bindings"] == {REFLECTIONS_NEARNESS_BINDING: trace["bindings"][REFLECTIONS_NEARNESS_BINDING]}
    assert sparse["color_targets"] == [trace["bindings"][REFLECTIONS_SPARSE_NEARNESS_BINDING]]
    assert sparse["extent"] == tuple(side // 4 for side in trace["extent"])


def test_anti_aliased_the_trace_reads_the_history_the_anti_aliasing_drew_the_frame_before(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render(anti_aliasing=ValueInput(True))
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    each_frame(ctx)
    anti_aliasing = kernel_labeled(ctx, "scene-render-anti-aliasing")

    drawn_the_frame_before, _, _ = anti_aliasing.draws[0]["color_targets"]
    (trace,) = kernel_labeled(ctx, TRACE).draws
    assert trace["bindings"][REFLECTIONS_LIGHT_THE_FRAME_BEFORE_BINDING] is drawn_the_frame_before
    assert all(
        destination is not drawn_the_frame_before for _, destination in ctx.gpu_limited_access.copies
    ), "the history is kept already, so no light is copied to keep it"


def test_a_new_size_starts_without_a_frame_before(tmp_path: Path):
    width = ValueInput(64)
    each_frame, ctx, states, _, _ = a_scene_render(width=width)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    each_frame(ctx)

    width.value = 80
    each_frame(ctx)
    traced_by_the_first_frame_at_the_new_size = len(kernel_labeled(ctx, TRACE).draws)
    each_frame(ctx)

    assert traced_by_the_first_frame_at_the_new_size == 1, "light kept at the old size is no frame before"
    assert kernel_labeled(ctx, TRACE).draws[-1]["extent"] == (80, 32)


def test_turned_off_the_reflections_are_not_drawn_their_pictures_let_go_and_the_dome_left_whole(tmp_path: Path):
    turned_on = ValueInput(True)
    each_frame, ctx, states, _, _ = a_scene_render(reflections=turned_on)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    each_frame(ctx)
    surfaces = matte_kernel(ctx)
    (trace,) = kernel_labeled(ctx, TRACE).draws
    (traced,) = trace["color_targets"]
    (smoothed,) = kernel_labeled(ctx, SMOOTHING).draws[-1]["color_targets"]
    kept = trace["bindings"][REFLECTIONS_LIGHT_THE_FRAME_BEFORE_BINDING]
    copies_before = len(ctx.gpu_limited_access.copies)

    turned_on.value = False
    each_frame(ctx)

    assert len(kernel_labeled(ctx, TRACE).draws) == 1 and len(kernel_labeled(ctx, SMOOTHING).draws) == 1
    assert traced.closed and smoothed.closed and kept.closed
    stand_in = surfaces.draws[-1]["bindings"][SCENE_REFLECTIONS_BINDING]
    assert (stand_in.width, stand_in.height) == (1, 1)
    assert all(destination is not kept for _, destination in ctx.gpu_limited_access.copies[copies_before:])


def test_a_gpu_refusing_the_reflections_draws_the_picture_without_them_warning_once(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    warned: "list[str]" = []
    monkeypatch.setattr(scene_render_reflections.log, "warning", lambda message, **attrs: warned.append(message))
    each_frame, ctx, states, render, _ = a_scene_render(ambient_occlusion=ValueInput(False))
    acquire_texture = ctx.gpu_limited_access.acquire_texture
    # The frame's normals, light, video light and card light, then the light kept from the first
    # frame, are the first five of the format at its size.
    granted = [5]

    def refusing_the_reflections(width: int, height: int, texture_format: str, *rest: Any, **keywords: Any) -> Any:
        if (width, height, texture_format) == (64, 32, REFLECTIONS_FORMAT):
            if granted[0] == 0:
                raise RuntimeError(f"the GPU refused a {texture_format} texture")
            granted[0] -= 1
        return acquire_texture(width, height, texture_format, *rest, **keywords)

    monkeypatch.setattr(ctx.gpu_limited_access, "acquire_texture", refusing_the_reflections)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    for _ in range(3):
        each_frame(ctx)

    assert len(render.writes) == 3, "the picture is still drawn"
    assert kernel_labeled(ctx, TRACE).draws == []
    assert matte_kernel(ctx).draws[-1]["bindings"][SCENE_REFLECTIONS_BINDING].width == 1
    assert warned == ["Scene Render draws without reflections at 64x32: the GPU refused a rgba16_float texture"]


def test_the_editor_view_leaves_the_domes_reflection_whole(tmp_path: Path):
    editor = EditorViewInputs()
    each_frame, ctx, states, _, _ = a_scene_render(editor=editor)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    editor.camera.value = a_camera_at((0.0, 2.0, 4.0), (0.0, 0.0, 0.0))
    each_frame(ctx)
    each_frame(ctx)

    *_, frame_draw, editor_draw = matte_kernel(ctx).draws
    assert frame_draw["bindings"][SCENE_REFLECTIONS_BINDING].width == 64
    assert editor_draw["bindings"][SCENE_REFLECTIONS_BINDING].width == 1
    assert editor_draw["bindings"][SCENE_REFLECTIONS_NEARNESS_BINDING].width == 1


@pytest.mark.parametrize("anti_aliased", [True, False])
def test_the_marchs_offsets_move_each_frame_only_while_the_anti_aliasing_averages_them(
    tmp_path: Path, anti_aliased: bool
):
    each_frame, ctx, states, _, _ = a_scene_render(anti_aliasing=ValueInput(anti_aliased))
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    for _ in range(4):
        each_frame(ctx)

    phases = [block_of(draw)[LAST_ROW + 3] for draw in kernel_labeled(ctx, TRACE).draws]

    assert phases == ([1.0, 2.0, 3.0] if anti_aliased else [0.0, 0.0, 0.0])


def test_the_light_kept_is_let_go_once_the_picture_is_anti_aliased(tmp_path: Path):
    anti_aliasing = ValueInput(False)
    each_frame, ctx, states, _, _ = a_scene_render(anti_aliasing=anti_aliasing)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    each_frame(ctx)
    (trace,) = kernel_labeled(ctx, TRACE).draws
    kept = trace["bindings"][REFLECTIONS_LIGHT_THE_FRAME_BEFORE_BINDING]

    anti_aliasing.value = True
    each_frame(ctx)

    assert kept.closed, "the anti-aliasing's history is the frame before from now on"


@pytest.mark.parametrize(
    "fragment",
    [
        REFLECTIONS_SPARSE_NEARNESS_FRAGMENT_SLANG,
        REFLECTIONS_SPARSE_TRACE_FRAGMENT_SLANG,
        REFLECTIONS_TRACE_FRAGMENT_SLANG,
        REFLECTIONS_SMOOTHING_FRAGMENT_SLANG,
        SCENE_RENDER_COLOR_FRAGMENT_SLANG,
        SCENE_RENDER_DEPTH_FRAGMENT_SLANG,
    ],
    ids=["sparse nearness", "sparse trace", "trace", "smoothing", "color", "depth and normals"],
)
def test_the_fragments_the_reflections_add_to_compile(tmp_path: Path, fragment: str):
    slangc = shutil.which("slangc")
    if slangc is None:
        pytest.skip("slangc is not on PATH to compile the fragment with")
    (tmp_path / "fragment.slang").write_text(fragment)
    compiled = subprocess.run(
        [slangc, "fragment.slang", "-entry", "main", "-stage", "fragment", "-target", "spirv", "-o", "fragment.spv"],
        cwd=tmp_path,
        capture_output=True,
        text=True,
    )
    assert compiled.returncode == 0, compiled.stderr
