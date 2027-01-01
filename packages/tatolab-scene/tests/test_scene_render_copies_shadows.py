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
from tatolab.scene.scene_render_shadows import SHADOW_ATLAS_BINDING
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
        states.waiting.append(with_dots(room, tmp_path, [[3 * frame, 0, 0], [1, 0, 0]]))
        each_frame(ctx)
        assert where_the_copies_are(copies.draws[-1]) == [[3 * frame, 0, 0], [1, 0, 0]]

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
