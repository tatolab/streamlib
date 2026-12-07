# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Scene Render draws a stage's see-through meshes farthest from each view's eye first, so each
is laid over the ones behind it from wherever it is seen, and draws a double-sided one's faces
turned away from the eye before those turned toward it."""

from __future__ import annotations

from pathlib import Path

import numpy
from scene_render_stand_ins import EditorViewInputs, a_camera_at, a_scene_render
from tatolab.scene import SceneState
from tatolab.scene.scene_render import VERTEX_INPUT
from tatolab.scene.scene_render_see_through import corners_back_to_front
from tatolab.scene.scene_render_shaders import SCENE_RENDER_VERTEX_SLANG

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


def test_a_drawing_without_see_through_meshes_is_drawn_in_the_order_it_is_laid_out():
    indices = corners_back_to_front(6, [], a_view_from((0, 0, 5), (0, 0, -1)))

    assert numpy.frombuffer(indices, dtype="<u4").tolist() == list(range(6))


def test_see_through_meshes_are_drawn_farthest_from_the_eye_first_after_the_rest():
    see_through = [(6, 3, (0.0, 0.0, 0.0)), (9, 6, (0.0, 0.0, -3.0))]

    from_the_front = corners_back_to_front(15, see_through, a_view_from((0, 0, 5), (0, 0, -1)))
    from_behind = corners_back_to_front(15, see_through, a_view_from((0, 0, -8), (0, 0, 1)))

    assert numpy.frombuffer(from_the_front, dtype="<u4").tolist() == [*range(6), *range(9, 15), *range(6, 9)]
    assert numpy.frombuffer(from_behind, dtype="<u4").tolist() == list(range(15))


def test_see_through_meshes_as_far_as_each_other_keep_their_stage_order():
    see_through = [(0, 3, (-1.0, 0.0, 0.0)), (3, 3, (1.0, 0.0, 0.0))]

    indices = corners_back_to_front(6, see_through, a_view_from((0, 0, 5), (0, 0, -1)))

    assert numpy.frombuffer(indices, dtype="<u4").tolist() == list(range(6))


def test_distance_is_taken_along_the_view_axis_not_from_the_eye():
    # The second is nearer the eye, yet farther along the axis the depth buffer measures.
    see_through = [(0, 3, (0.0, 0.0, -2.0)), (3, 3, (0.5, 0.0, -2.5))]

    indices = corners_back_to_front(6, see_through, a_view_from((3, 0, 0), (0, 0, -1)))

    assert numpy.frombuffer(indices, dtype="<u4").tolist() == [3, 4, 5, 0, 1, 2]


def test_the_render_and_the_editor_view_each_draw_the_veils_farthest_from_their_own_eye_first(tmp_path: Path):
    scene = tmp_path / "veils.usda"
    scene.write_text(TWO_VEILS_USDA)
    editor = EditorViewInputs()
    each_frame, ctx, states, _, _ = a_scene_render(editor=editor)
    states.waiting.append(SceneState(str(scene)))
    editor.camera.value = a_camera_at((0.0, 0.5, -8.0), (0.0, 0.5, 0.0))
    each_frame(ctx)

    colour_kernel, depth_kernel, _ = ctx.gpu_full_access.kernels
    rendered, in_the_editor = colour_kernel.draws
    order = lambda draw: numpy.frombuffer(bytes(draw["index_buffer"].data), dtype="<u4").tolist()
    assert order(rendered) == [*range(6), 9, 10, 11, 6, 7, 8], "the far veil first, seen from the front"
    assert order(in_the_editor) == list(range(12)), "the near veil first, seen from behind"
    (depth_drawn,) = depth_kernel.draws
    assert depth_drawn["index_buffer"] is rendered["index_buffer"]


def test_each_corner_tells_the_shaders_which_of_its_meshs_faces_it_draws():
    (binding,) = VERTEX_INPUT
    faces = [attribute for attribute in binding["attributes"] if attribute["location"] == 5]

    assert faces == [{"location": 5, "format": "r32_float", "offset": 48}]
    assert "[[vk::location(5)]] float faces : FACES;" in SCENE_RENDER_VERTEX_SLANG
    assert "output.faces = corner.faces;" in SCENE_RENDER_VERTEX_SLANG
