# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Scene Render draws a stage's see-through meshes farthest from each view's eye first, so each
is laid over the ones behind it from wherever it is seen, and draws a double-sided one's faces
turned away from the eye before those turned toward it."""

from __future__ import annotations

from pathlib import Path
from types import SimpleNamespace

import numpy
import pytest
from scene_render_stand_ins import EditorViewInputs, a_camera_at, a_scene_render, geometry
from tatolab.scene import SceneState
from tatolab.scene.scene_render import VERTEX_INPUT
from tatolab.scene.scene_render_see_through import (
    INDEX_BYTES,
    LaidOverTurn,
    VertexOfEachCorner,
    corners_in_order,
    in_at_most,
    indices_of,
    joined_runs,
    laid_over_in_turn,
    see_through_farthest_first,
    what_changed,
)
from tatolab.scene.scene_render_shaders import SCENE_RENDER_VERTEX_SLANG
from tatolab.sdk import Vector3

#: Two veils of one see-through material, the near one first on the stage, three corners each
#: after a solid floor's six.
TWO_VEILS_USDA = """#usda 1.0
(
    upAxis = "Y"
)

def Xform "World"
{
    def Mesh "Floor"
    {
        int[] faceVertexCounts = [4]
        int[] faceVertexIndices = [0, 1, 2, 3]
        point3f[] points = [(-1, -1, -4), (1, -1, -4), (1, -1, 1), (-1, -1, 1)]
    }

    def Mesh "NearVeil"
    {
        rel material:binding = </Looks/Veil>
        uniform bool doubleSided = 0
        point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
    }

    def Mesh "FarVeil"
    {
        rel material:binding = </Looks/Veil>
        uniform bool doubleSided = 0
        point3f[] points = [(0, 0, -3), (1, 0, -3), (0, 1, -3)]
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
    }
}

def Scope "Looks"
{
    def Material "Veil"
    {
        token outputs:surface.connect = </Looks/Veil/Surface.outputs:surface>

        def Shader "Surface"
        {
            uniform token info:id = "UsdPreviewSurface"
            color3f inputs:diffuseColor = (0.5, 0.5, 0.5)
            float inputs:opacity = 0.3
            token outputs:surface
        }
    }
}
"""


def a_view_from(eye: "tuple[float, float, float]", forward: "tuple[float, float, float]") -> tuple:
    return ((0.0,) * 16, eye, forward, 0.1, 100.0, False)


#: The corners of the veils' floor, whose two triangles share two vertices.
THE_FLOOR = [0, 1, 2, 0, 2, 5]

#: Corners that share no vertex.
EACH_ITS_OWN = numpy.arange(64, dtype="<u4")


def drawn_in(indices: bytes) -> "list[int]":
    return numpy.frombuffer(indices, dtype="<u4").tolist()


def test_see_through_meshes_are_drawn_farthest_from_the_eye_first():
    see_through = [(6, 3, (0.0, 0.0, 0.0)), (9, 6, (0.0, 0.0, -3.0))]

    from_the_front = see_through_farthest_first(see_through, a_view_from((0, 0, 5), (0, 0, -1)))
    from_behind = see_through_farthest_first(see_through, a_view_from((0, 0, -8), (0, 0, 1)))

    assert from_the_front == [(9, 6), (6, 3)]
    assert from_behind == [(6, 3), (9, 6)]


def test_see_through_meshes_as_far_as_each_other_keep_their_stage_order():
    see_through = [(0, 3, (-1.0, 0.0, 0.0)), (3, 3, (1.0, 0.0, 0.0))]

    assert see_through_farthest_first(see_through, a_view_from((0, 0, 5), (0, 0, -1))) == [(0, 3), (3, 3)]


def test_distance_is_taken_along_the_view_axis_not_from_the_eye():
    # The second is nearer the eye, yet farther along the axis the depth buffer measures.
    see_through = [(0, 3, (0.0, 0.0, -2.0)), (3, 3, (0.5, 0.0, -2.5))]

    assert see_through_farthest_first(see_through, a_view_from((3, 0, 0), (0, 0, -1))) == [(3, 3), (0, 3)]


def test_what_the_color_pass_lays_over_is_drawn_in_turn_with_the_preview_surfaces_from_the_farthest():
    # Two veils, a pane, a card, two panes, another card, laid out from corner 6 on.
    in_order = [(18, 3), (6, 6), (12, 3), (21, 6), (15, 3), (27, 3), (30, 3)]
    panes = {12, 15, 27}

    turns = laid_over_in_turn(in_order, panes.__contains__)

    assert turns == [LaidOverTurn((6, 9), [12]), LaidOverTurn((18, 6), [15, 27]), LaidOverTurn((30, 3), [])]
    drawn_by_the_index_buffer = drawn_in(indices_of(corners_in_order(33, in_order), EACH_ITS_OWN))
    assert [drawn_by_the_index_buffer[first] for first, _ in (turn.color for turn in turns)] == [18, 21, 30], (
        "each turn starts at its own mesh in the index buffer"
    )
    assert in_at_most(turns, 3) == turns
    assert in_at_most(turns, 2) == [LaidOverTurn((6, 18), [12, 15, 27]), LaidOverTurn((30, 3), [])]
    assert in_at_most(turns, 1) == [LaidOverTurn((6, 27), [12, 15, 27])]


def test_there_is_a_turn_however_little_is_laid_over():
    assert laid_over_in_turn([], lambda _: False) == [LaidOverTurn(None)]
    only_a_pane = laid_over_in_turn([(6, 3)], lambda _: True)
    assert only_a_pane == [LaidOverTurn(None, [6])]
    a_pane_then_a_card = laid_over_in_turn([(6, 3), (9, 3)], lambda start: start == 6)
    assert in_at_most(a_pane_then_a_card, 1) == [LaidOverTurn((9, 3), [6])]


def test_the_corners_before_the_see_through_meshes_keep_their_order_and_the_rest_follow_it():
    assert drawn_in(indices_of(corners_in_order(6, []), EACH_ITS_OWN)) == list(range(6))
    assert drawn_in(indices_of(corners_in_order(15, [(9, 6), (6, 3)]), EACH_ITS_OWN)) == [*range(6), *range(9, 15), *range(6, 9)]
    assert drawn_in(indices_of(corners_in_order(12, [(6, 3), (3, 3)]), EACH_ITS_OWN)) == [*range(3), 6, 7, 8, 3, 4, 5, 9, 10, 11]


def test_each_corner_is_drawn_as_the_vertex_it_shares():
    shared = VertexOfEachCorner()
    of_two_triangles = SimpleNamespace(vertices_generation=4, vertex_of_each_corner=numpy.array([0, 1, 2, 0, 2, 5], dtype="<u4").tobytes())

    assert shared.take_up(of_two_triangles)
    assert not shared.take_up(of_two_triangles), "the vertices are read once"
    assert drawn_in(indices_of([(3, 3), (0, 3)], shared.vertices)) == [0, 2, 5, 0, 1, 2]
    of_two_triangles.vertices_generation = 5
    assert not shared.take_up(of_two_triangles), "triangles that moved share their vertices as before"
    assert shared.take_up(SimpleNamespace(vertices_generation=6, vertex_of_each_corner=b""))
    assert drawn_in(indices_of([(0, 3)], shared.vertices)) == [0, 1, 2], "an empty scene draws three corners"


@pytest.mark.parametrize(
    ("held", "runs", "written"),
    [
        ([], [(0, 12)], 12),
        ([(0, 12)], [(0, 12)], 0),
        # Two neighbors changing places leave everything ahead of them and behind them.
        ([(0, 12)], [(0, 3), (6, 3), (3, 3), (9, 3)], 6),
        ([(0, 3), (6, 3), (3, 3), (9, 3)], [(0, 3), (9, 3), (6, 3), (3, 3)], 9),
        # Fewer corners, and more of them.
        ([(0, 12)], [(0, 6)], 0),
        ([(0, 12)], [(0, 3), (6, 6)], 6),
        ([(0, 6)], [(0, 12)], 6),
        ([(3, 3), (0, 3)], [(0, 3), (9, 3), (0, 3)], 9),
    ],
)
def test_only_the_indices_another_order_changes_are_written(held: "list[tuple[int, int]]", runs: "list[tuple[int, int]]", written: int):
    buffer = bytearray(48)
    if held:
        buffer[: len(indices_of(held, EACH_ITS_OWN))] = indices_of(held, EACH_ITS_OWN)
    at, changed = what_changed(held, joined_runs(runs))
    indices = indices_of(changed, EACH_ITS_OWN) if changed else b""
    buffer[at * INDEX_BYTES : at * INDEX_BYTES + len(indices)] = indices

    assert bytes(buffer).startswith(indices_of(runs, EACH_ITS_OWN))
    assert len(indices) == written * INDEX_BYTES


def test_the_render_and_the_editor_view_each_draw_the_veils_farthest_from_their_own_eye_first(tmp_path: Path):
    scene = tmp_path / "veils.usda"
    scene.write_text(TWO_VEILS_USDA)
    editor = EditorViewInputs()
    each_frame, ctx, states, _, _ = a_scene_render(editor=editor)
    states.waiting.append(SceneState(str(scene)))
    editor.camera.value = a_camera_at((0.0, 0.5, -8.0), (0.0, 0.5, 0.0))
    each_frame(ctx)

    color_kernel, depth_kernel, _ = ctx.gpu_full_access.kernels[:3]
    rendered, in_the_editor = color_kernel.draws
    order = lambda draw: drawn_in(bytes(draw["index_buffer"].data))
    assert order(rendered) == [*THE_FLOOR, 9, 10, 11, 6, 7, 8], "the far veil first, seen from the front"
    assert order(in_the_editor) == [*THE_FLOOR, *range(6, 12)], "the near veil first, seen from behind"
    (depth_drawn,) = depth_kernel.draws
    assert depth_drawn["index_buffer"] is rendered["index_buffer"]


def test_an_index_buffer_is_written_again_only_when_the_order_it_draws_in_changes(tmp_path: Path):
    scene = tmp_path / "veils.usda"
    scene.write_text(TWO_VEILS_USDA)
    editor = EditorViewInputs()
    each_frame, ctx, states, _, _ = a_scene_render(editor=editor)
    states.waiting.append(SceneState(str(scene)))
    editor.camera.value = a_camera_at((0.0, 0.5, -8.0), (0.0, 0.5, 0.0))
    each_frame(ctx)
    rendered, in_the_editor, *_ = geometry(ctx, "index")
    written = (rendered.writes, in_the_editor.writes)
    editor.camera.value = a_camera_at((0.3, 0.5, -8.0), (0.0, 0.5, 0.0))
    each_frame(ctx)
    unchanged = (rendered.writes, in_the_editor.writes)
    editor.camera.value = a_camera_at((0.0, 0.5, 8.0), (0.0, 0.5, 0.0))
    each_frame(ctx)

    assert unchanged == written, "the same order, from a camera moved a little"
    assert in_the_editor.writes == written[1] + 1, "the order turned, with the camera"
    assert rendered.writes == written[0]
    assert drawn_in(bytes(in_the_editor.data)) == [*THE_FLOOR, 9, 10, 11, 6, 7, 8]


def test_an_index_buffer_whose_write_failed_after_landing_is_written_again(tmp_path: Path):
    scene = tmp_path / "veils.usda"
    scene.write_text(TWO_VEILS_USDA)
    editor = EditorViewInputs()
    each_frame, ctx, states, _, _ = a_scene_render(editor=editor)
    states.waiting.append(SceneState(str(scene)))
    editor.camera.value = a_camera_at((0.0, 0.5, -8.0), (0.0, 0.5, 0.0))
    each_frame(ctx)
    _, in_the_editor, *_ = geometry(ctx, "index")
    as_first_drawn = drawn_in(bytes(in_the_editor.data))
    lands = in_the_editor.write

    def lands_and_fails(data: bytes, offset: int = 0) -> None:
        lands(data, offset)
        raise RuntimeError("the write failed")

    in_the_editor.write = lands_and_fails
    editor.camera.value = a_camera_at((0.0, 0.5, 8.0), (0.0, 0.5, 0.0))
    with pytest.raises(RuntimeError, match="the write failed"):
        each_frame(ctx)
    in_the_editor.write = lands
    assert drawn_in(bytes(in_the_editor.data)) != as_first_drawn
    editor.camera.value = a_camera_at((0.0, 0.5, -8.0), (0.0, 0.5, 0.0))
    each_frame(ctx)

    assert drawn_in(bytes(in_the_editor.data)) == as_first_drawn


def test_moving_an_object_writes_no_index_buffer_while_the_order_stays(tmp_path: Path):
    scene, moved = tmp_path / "veils.usda", tmp_path / "moved.usda"
    scene.write_text(TWO_VEILS_USDA)
    moved.write_text(TWO_VEILS_USDA.replace("(0, 0, -3), (1, 0, -3), (0, 1, -3)", "(0, 0, -2), (1, 0, -2), (0, 1, -2)"))
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(str(scene)))
    each_frame(ctx)
    index_buffers = geometry(ctx, "index")
    written = [buffer.writes for buffer in index_buffers]
    states.waiting.append(SceneState(str(moved)))
    each_frame(ctx)

    assert [buffer.writes for buffer in index_buffers] == written
    assert geometry(ctx, "index") == index_buffers
    assert drawn_in(bytes(index_buffers[0].data)) == [*THE_FLOOR, 9, 10, 11, 6, 7, 8]


def test_a_drawing_whose_veils_turn_solid_is_drawn_in_the_order_it_is_laid_out(tmp_path: Path):
    scene, solid = tmp_path / "veils.usda", tmp_path / "solid.usda"
    scene.write_text(TWO_VEILS_USDA)
    solid.write_text(TWO_VEILS_USDA.replace("inputs:opacity = 0.3", "inputs:opacity = 1.0"))
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(str(scene)))
    each_frame(ctx)
    states.waiting.append(SceneState(str(solid)))
    each_frame(ctx)

    color_kernel = ctx.gpu_full_access.kernels[0]
    assert drawn_in(bytes(color_kernel.draws[-1]["index_buffer"].data)) == [*THE_FLOOR, *range(6, 12)]


def test_the_pick_pass_draws_through_the_editor_views_index_buffer(tmp_path: Path):
    scene = tmp_path / "veils.usda"
    scene.write_text(TWO_VEILS_USDA)
    editor = EditorViewInputs()
    each_frame, ctx, states, _, _ = a_scene_render(editor=editor)
    states.waiting.append(SceneState(str(scene)))
    editor.camera.value = a_camera_at((0.0, 0.5, -8.0), (0.0, 0.5, 0.0))
    editor.pick_at.value = Vector3(24.0, 18.0, 0.0)
    each_frame(ctx)

    color_kernel, _, pick_kernel = ctx.gpu_full_access.kernels[:3]
    (picked,) = pick_kernel.draws
    assert picked["index_buffer"] is color_kernel.draws[-1]["index_buffer"]


def test_each_corner_tells_the_shaders_which_of_its_meshs_faces_it_draws():
    binding, _ = VERTEX_INPUT
    faces = [attribute for attribute in binding["attributes"] if attribute["location"] == 5]

    assert faces == [{"location": 5, "format": "r32_float", "offset": 48}]
    assert "[[vk::location(5)]] float faces : FACES;" in SCENE_RENDER_VERTEX_SLANG
    assert "output.faces = corner.faces;" in SCENE_RENDER_VERTEX_SLANG


def test_a_mesh_whose_triangles_part_is_drawn_from_the_vertices_they_hold_now(tmp_path: Path):
    scene, parted = tmp_path / "veils.usda", tmp_path / "parted.usda"
    scene.write_text(TWO_VEILS_USDA)
    whole = """faceVertexCounts = [4]
        int[] faceVertexIndices = [0, 1, 2, 3]
        point3f[] points = [(-1, -1, -4), (1, -1, -4), (1, -1, 1), (-1, -1, 1)]"""
    assert whole in TWO_VEILS_USDA
    parted.write_text(TWO_VEILS_USDA.replace(whole, """faceVertexCounts = [3, 3]
        int[] faceVertexIndices = [0, 1, 2, 3, 4, 5]
        point3f[] points = [(-1, -1, -4), (1, -1, -4), (1, -1, 1), (-1, -2, -4), (1, -2, 1), (-1, -2, 1)]"""))
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(str(scene)))
    each_frame(ctx)
    states.waiting.append(SceneState(str(parted)))
    each_frame(ctx)

    held, *_ = geometry(ctx, "index")
    assert drawn_in(bytes(held.data)) == [*range(6), 9, 10, 11, 6, 7, 8]
