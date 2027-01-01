# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Copies that move cast their shadows where they are now while the scene's own shadows, held
apart, are drawn again only when the scene changes."""

from __future__ import annotations

from pathlib import Path
from typing import Any

import numpy
import pytest
from scene_render_frame_program_stand_in import FrameDroppedStandIn
from scene_render_stand_ins import a_scene_render, kernel_labeled
from tatolab.scene import scene_render_shadows
from tatolab.scene.instances import scene_with_the_copies
from tatolab.scene.scene_render_copies_shadows import (
    COPIES_ROWS_BINDING,
    COPIES_SHADOWS_VERTEX_SLANG,
    TEXELS_PER_COPY,
    VERTICES_PER_TILE,
    texels_of_the_rows,
)
from tatolab.scene.scene_render_instances import FLOATS_DRAWN_PER_ROW
from tatolab.scene.scene_render_shadows import FIRST_TILE_AFTER_THE_LIGHTS, SHADOW_ATLAS_BINDING, SHADOW_VIEWS_BINDING
from tatolab.scene.scene_state import AddedObject, SceneState
from test_scene_render_instances import copies_of, corners_drawn_by, draws_through, with_dots
from test_scene_render_shadows import matte_kernel, the_lit_room

#: The lit room's bulb casts its shadows through six views.
TILES = 6


SMOOTH_SQUARE = """#usda 1.0
(defaultPrim = "Square")
def Xform "Square"
{
    def Mesh "Mesh"
    {
        int[] faceVertexCounts = [4]
        int[] faceVertexIndices = [0, 1, 2, 3]
        point3f[] points = [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0)]
        normal3f[] normals = [(0, 0, 1), (0, 0, 1), (0, 0, 1), (0, 0, 1)] (interpolation = "vertex")
        uniform token subdivisionScheme = "none"
    }
}
"""


def the_copies_kernels(ctx: Any) -> "tuple[Any, Any, Any]":
    return tuple(
        kernel_labeled(ctx, label)
        for label in ("scene-render-shadows", "scene-render-scene-shadows-laid-in", "scene-render-copies-shadows")
    )


def where_the_copies_are(cast: "dict[str, Any]") -> "list[list[float]]":
    """Where the rows `cast` reads place the copies it draws."""
    texels = numpy.asarray(cast["bindings"][COPIES_ROWS_BINDING].pixels).reshape(-1, 4)
    assert texels[0, 0] == TILES, "the first texel says how many tiles each copy is drawn into"
    copies = cast["instance_count"] // TILES
    first = 1 + cast["first_instance"] // TILES * TEXELS_PER_COPY
    return texels[first : first + copies * TEXELS_PER_COPY : TEXELS_PER_COPY, :3].tolist()


def test_the_copies_shadows_are_drawn_over_the_scenes_in_an_atlas_of_their_own(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(with_dots(the_lit_room(tmp_path), tmp_path, [[0, 0, 0], [1, 0, 0]]))
    each_frame(ctx)
    each_frame(ctx)

    scene, laid_in, copies = (kernel.draws for kernel in the_copies_kernels(ctx))
    assert (len(scene), len(laid_in), len(copies)) == (1, 1, 1), "once until something changes"
    (of_the_scene,), (with_copies,) = scene[0]["color_targets"], laid_in[0]["color_targets"]
    assert of_the_scene is not with_copies
    assert laid_in[0]["bindings"][SHADOW_ATLAS_BINDING] is of_the_scene
    assert (laid_in[0]["vertex_count"], laid_in[0]["instance_count"]) == (VERTICES_PER_TILE, TILES)
    assert copies[0]["color_targets"] == [with_copies] and copies[0]["keep"] == [with_copies]
    assert copies[0]["instance_count"] == 2 * TILES, "both copies into each tile"
    assert "depth_target" not in copies[0], "the nearest caster is kept by blending"
    assert where_the_copies_are(copies[0]) == [[0, 0, 0], [1, 0, 0]]
    surfaces = matte_kernel(ctx).draws[-1]
    assert surfaces["bindings"][SHADOW_ATLAS_BINDING] is with_copies


def test_copies_that_move_leave_the_scenes_shadows_as_they_are(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    room = the_lit_room(tmp_path)
    states.waiting.append(with_dots(room, tmp_path, [[0, 0, 0], [1, 0, 0]]))
    each_frame(ctx)
    scene, laid_in, copies = the_copies_kernels(ctx)

    for frame in range(1, 4):
        states.waiting.append(with_dots(room, tmp_path, [[-frame / 8, 0, 0], [1, 0, 0]]))
        each_frame(ctx)
        assert where_the_copies_are(copies.draws[-1]) == [[-frame / 8, 0, 0], [1, 0, 0]]

    assert len(scene.draws) == 1, "the scene did not change"
    assert len(laid_in.draws) == len(copies.draws) == 4, "each move lays the scene's in and draws the copies'"


def test_copies_that_moved_in_a_dropped_frame_cast_their_shadows_in_the_next(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    room = the_lit_room(tmp_path)
    states.waiting.append(with_dots(room, tmp_path, [[0, 0, 0], [1, 0, 0]]))
    each_frame(ctx)
    _, _, copies = the_copies_kernels(ctx)

    states.waiting.append(with_dots(room, tmp_path, [[3, 0, 0], [1, 0, 0]]))
    ctx.gpu_limited_access.refusing = "past the budget"
    with pytest.raises(FrameDroppedStandIn):
        each_frame(ctx)
    assert len(copies.draws) == 1, "the dropped frame draws nothing"
    each_frame(ctx)

    assert len(copies.draws) == 2
    assert where_the_copies_are(copies.draws[-1]) == [[3, 0, 0], [1, 0, 0]]


def test_a_scene_without_instanced_objects_holds_one_atlas(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    room = the_lit_room(tmp_path)
    states.waiting.append(with_dots(room, tmp_path, [[0, 0, 0]]))
    each_frame(ctx)
    scene, laid_in, copies = the_copies_kernels(ctx)
    (with_copies,) = laid_in.draws[-1]["color_targets"]

    states.waiting.append(SceneState(room))
    each_frame(ctx)

    assert len(laid_in.draws) == len(copies.draws) == 1
    surfaces = matte_kernel(ctx).draws[-1]
    assert surfaces["bindings"][SHADOW_ATLAS_BINDING] is scene.draws[-1]["color_targets"][0]
    assert with_copies.closed


def test_a_refused_second_atlas_draws_the_copies_without_shadows_and_warns_once(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    warnings: "list[str]" = []
    monkeypatch.setattr(scene_render_shadows.log, "warning", warnings.append)
    made: "list[Any]" = []
    whole = scene_render_shadows.Shadows._an_atlas

    def only_the_first(gpu: Any) -> Any:
        if made:
            raise RuntimeError("the GPU refused a second atlas")
        made.append(whole(gpu))
        return made[0]

    monkeypatch.setattr(scene_render_shadows.Shadows, "_an_atlas", staticmethod(only_the_first))
    each_frame, ctx, states, _, _ = a_scene_render()
    room = the_lit_room(tmp_path)
    for place in (0, 1):
        states.waiting.append(with_dots(room, tmp_path, [[place, 0, 0]]))
        each_frame(ctx)

    _, laid_in, copies = the_copies_kernels(ctx)
    assert laid_in.draws == copies.draws == []
    surfaces = matte_kernel(ctx).draws[-1]
    assert surfaces["bindings"][SHADOW_ATLAS_BINDING] is made[0]
    assert warnings == ["Scene Render draws its copies without their shadows: the GPU refused a second atlas"]


def test_the_rows_fill_whole_rows_of_their_texture():
    rows = numpy.arange(3 * FLOATS_DRAWN_PER_ROW, dtype="<f4").reshape(3, FLOATS_DRAWN_PER_ROW)
    texels = numpy.frombuffer(texels_of_the_rows(rows, 5), dtype="<f4").reshape(-1, 4)
    assert len(texels) == 4096 and texels[0].tolist() == [5, 0, 0, 0]
    assert numpy.array_equal(texels[1 : 1 + 3 * TEXELS_PER_COPY].reshape(3, -1), rows)
    many = numpy.zeros((3000, FLOATS_DRAWN_PER_ROW), dtype="<f4")
    assert len(texels_of_the_rows(many, 5)) == 4 * 4096 * 16, "9,001 texels, in the next power of two of rows"


def test_the_copies_shadows_vertex_stage_reads_no_instance_attributes():
    assert "corner.copy_" not in COPIES_SHADOWS_VERTEX_SLANG and "location(7)" not in COPIES_SHADOWS_VERTEX_SLANG


def test_each_objects_copies_draw_a_point_its_triangles_share_once(tmp_path: Path):
    smooth = tmp_path / "smooth.usda"
    smooth.write_text(SMOOTH_SQUARE)
    scene = with_dots(the_lit_room(tmp_path), tmp_path, [[0, 0, 0], [1, 0, 0]])
    added = AddedObject("Squares", str(smooth), None, instanced=True)
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(scene_with_the_copies(scene, added, copies_of("Squares", [[0, 0, 0]])))
    each_frame(ctx)

    for label in ("scene-render-depth", "scene-render-color", "scene-render-copies-shadows"):
        dots, squares = map(corners_drawn_by, draws_through(kernel_labeled(ctx, label)))
        assert (len(dots), len(set(dots))) == (3, 3), label
        assert (len(squares), len(set(squares))) == (6, 4), f"{label} places each of the square's corners once"


#: A floor two wide under a sun straight over it: the sphere around it reaches the square root of 2.
A_SUNLIT_FLOOR_USDA = """#usda 1.0
(upAxis = "Y")
def Xform "World"
{
    def Mesh "Floor"
    {
        int[] faceVertexCounts = [4]
        int[] faceVertexIndices = [0, 1, 2, 3]
        point3f[] points = [(-1, 0, -1), (1, 0, -1), (1, 0, 1), (-1, 0, 1)]
    }
    def DistantLight "Sun"
    {
        float inputs:intensity = 10
        float3 xformOp:rotateXYZ = (-90, 0, 0)
        uniform token[] xformOpOrder = ["xformOp:rotateXYZ"]
    }
}
"""
NOTHING_BUT_A_SUN_USDA = A_SUNLIT_FLOOR_USDA.replace("def Mesh", "def Scope").replace("[4]", "[]").replace(
    "[0, 1, 2, 3]", "[]"
).replace("[(-1, 0, -1), (1, 0, -1), (1, 0, 1), (-1, 0, 1)]", "[]")


def a_stage(tmp_path: Path, usda: str) -> str:
    stage = tmp_path / "stage.usda"
    stage.write_text(usda)
    return str(stage)


def in_the_suns_view(ctx: Any, point: "list[float]") -> bool:
    """Whether the sun's one tile, as the surfaces read its view, has `point` in it."""
    surfaces = matte_kernel(ctx).draws[-1]
    texels = numpy.asarray(surfaces["bindings"][SHADOW_VIEWS_BINDING].pixels).reshape(-1, 4)
    assert texels[0, 0] == 0, "the stage's one light casts through the first tile"
    first = 1 + FIRST_TILE_AFTER_THE_LIGHTS
    x, y, z, w = texels[first : first + 4] @ numpy.array([*point, 1.0])
    return bool(w == 1.0 and abs(x) <= 1.0 and abs(y) <= 1.0 and 0.0 <= z <= 1.0)


@pytest.mark.parametrize("usda", [A_SUNLIT_FLOOR_USDA, NOTHING_BUT_A_SUN_USDA], ids=["a floor", "nothing else"])
def test_copies_outside_the_scene_are_in_the_suns_view_in_the_frame_they_come(tmp_path: Path, usda: str):
    each_frame, ctx, states, _, _ = a_scene_render()
    stage = a_stage(tmp_path, usda)
    for outside in ([6.0, 0.0, 0.0], [0.0, 7.0, -2.0]):
        states.waiting.append(with_dots(stage, tmp_path, [[0, 0, 0], outside]))
        each_frame(ctx)
        assert in_the_suns_view(ctx, outside)
        scene, _, copies = the_copies_kernels(ctx)
        assert scene.draws and copies.draws[-1]["instance_count"] == 2


def test_copies_that_move_past_the_scene_draw_its_shadows_again_only_as_they_pass_a_step(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    stage = a_stage(tmp_path, A_SUNLIT_FLOOR_USDA)
    scene, _, copies = the_copies_kernels(ctx)

    def scene_draws_while_a_copy_is_at(places: "numpy.ndarray") -> int:
        before = len(scene.draws)
        for x in places.tolist():
            states.waiting.append(with_dots(stage, tmp_path, [[x, 0, 0]]))
            each_frame(ctx)
            assert in_the_suns_view(ctx, [x, 0, 0])
        return len(scene.draws) - before

    assert scene_draws_while_a_copy_is_at(numpy.linspace(-0.3, -0.1, 5)) == 1
    assert scene_draws_while_a_copy_is_at(numpy.linspace(-0.1, 8.0, 60)) == 6, "a step is the square root of 2"
    assert scene_draws_while_a_copy_is_at(numpy.tile([6.5, 8.0], 10)) == 0, "to and fro across a step"
    assert len(copies.draws) == 84, "its own shadow is drawn each time it moves"
    assert scene_draws_while_a_copy_is_at(numpy.array([-0.4, -0.5])) == 1, "back on the floor, the views narrow again"


def test_a_copy_that_falls_without_end_leaves_the_scenes_shadows_sharp(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    stage = a_stage(tmp_path, A_SUNLIT_FLOOR_USDA)
    for fallen in (0.0, 5.0, 1000.0):
        states.waiting.append(with_dots(stage, tmp_path, [[0, -fallen, 0], [1.5, 0, 0]]))
        each_frame(ctx)
    assert in_the_suns_view(ctx, [1.5, 0, 0]), "the copy beside the floor still counts"
    assert not in_the_suns_view(ctx, [5, 0, 0]), "the one that fell out of reach does not"


def test_of_nothing_but_copies_one_that_falls_without_end_does_not_blur_the_rest(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    stage = a_stage(tmp_path, NOTHING_BUT_A_SUN_USDA)
    states.waiting.append(with_dots(stage, tmp_path, [[40, 0, 0], [-40, 0, 0], [0, 0, 40], [0, -100000, 0]]))
    each_frame(ctx)
    assert all(in_the_suns_view(ctx, place) for place in ([40, 0, 0], [-40, 0, 0], [0, 0, 40]))
    assert not in_the_suns_view(ctx, [0, 0, 1000])


def test_a_copy_to_and_fro_across_the_farthest_reached_does_not_draw_the_scenes_shadows_again(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    stage = a_stage(tmp_path, A_SUNLIT_FLOOR_USDA)
    scene, _, _ = the_copies_kernels(ctx)
    for x in [10.0, *[10.5, 9.5] * 4]:
        states.waiting.append(with_dots(stage, tmp_path, [[x, 0, 0]]))
        each_frame(ctx)
    assert len(scene.draws) == 1


@pytest.mark.parametrize("place", [[numpy.nan, 0, 0], [0, numpy.inf, 0]], ids=["not a number", "infinite"])
@pytest.mark.parametrize("usda", [A_SUNLIT_FLOOR_USDA, NOTHING_BUT_A_SUN_USDA], ids=["a floor", "nothing else"])
def test_a_copy_placed_at_no_finite_place_leaves_the_views_as_they_are(tmp_path: Path, usda: str, place: "list[float]"):
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(with_dots(a_stage(tmp_path, usda), tmp_path, [place, [3, 0, 0]]))
    each_frame(ctx)
    assert in_the_suns_view(ctx, [3, 0, 0])


def pixel_buffer_refused(shadows: Any, gpu: Any, monkeypatch: pytest.MonkeyPatch) -> None:
    fill = shadows._views_filled_through.fill

    def refused(*arguments: Any) -> None:
        monkeypatch.setattr(shadows._views_filled_through, "fill", fill)
        raise RuntimeError("the GPU refused a pixel buffer")

    monkeypatch.setattr(shadows._views_filled_through, "fill", refused)


def submission_dropped(shadows: Any, gpu: Any, monkeypatch: pytest.MonkeyPatch) -> None:
    submit = shadows._copies.submit

    def dropped(gpu: Any) -> None:
        monkeypatch.setattr(shadows._copies, "submit", submit)
        gpu.refusing = "fill past the budget"
        submit(gpu)

    monkeypatch.setattr(shadows._copies, "submit", dropped)


def run_dropped(shadows: Any, gpu: Any, monkeypatch: pytest.MonkeyPatch) -> None:
    gpu.refusing = "past the budget"


@pytest.mark.parametrize("lost", [pixel_buffer_refused, submission_dropped, run_dropped])
def test_a_frame_lost_as_the_views_widen_has_them_widened_in_the_next(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, lost: Any
):
    made: "list[Any]" = []
    whole = scene_render_shadows.Shadows.__init__

    def noting(shadows: Any, *arguments: Any, **named: Any) -> None:
        made.append(shadows)
        whole(shadows, *arguments, **named)

    monkeypatch.setattr(scene_render_shadows.Shadows, "__init__", noting)
    each_frame, ctx, states, _, _ = a_scene_render()
    stage = a_stage(tmp_path, A_SUNLIT_FLOOR_USDA)
    states.waiting.append(with_dots(stage, tmp_path, [[0, 0, 0]]))
    each_frame(ctx)
    states.waiting.append(with_dots(stage, tmp_path, [[6, 0, 0]]))
    lost(made[0], ctx.gpu_limited_access, monkeypatch)
    with pytest.raises((RuntimeError, FrameDroppedStandIn)):
        each_frame(ctx)
    each_frame(ctx)
    assert in_the_suns_view(ctx, [6, 0, 0])
    assert len(the_copies_kernels(ctx)[0].draws) == 2
