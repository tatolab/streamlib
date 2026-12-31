# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render hands on what its camera has in focus, and how fast its lens blurs the rest, as a Depth
Of Field node takes them."""

from __future__ import annotations

from pathlib import Path

import pytest
from scene_render_stand_ins import ValueInput, a_scene_render
from tatolab.scene import SceneState
from tatolab.scene.scene_render_cameras import CamerasOfTheScene

A_LENS = """#usda 1.0
( metersPerUnit = 1 )
def Mesh "Wall"
{
    int[] faceVertexCounts = [3]
    int[] faceVertexIndices = [0, 1, 2]
    point3f[] points = [(-1, 0, 0), (1, 0, -20), (0, 1, 0)]
}
def Camera "Lens"
{
    float focalLength = 0.5
    float horizontalAperture = 0.4
    float verticalAperture = 0.2
    float fStop = 2
    float focusDistance = 4
    double3 xformOp:translate = (0, 0, 2)
    uniform token[] xformOpOrder = ["xformOp:translate"]
}
"""


def disc_at(distance: float, focus: "tuple[float, float]", view: "tuple") -> float:
    """How large a disc a point `distance` away covers by what is handed on, above 0 behind the focus."""
    in_focus, blur = focus
    near, far = view[3], view[4]
    nearness = (1 / distance - 1 / far) / (1 / near - 1 / far)
    return (in_focus - nearness) * blur


def test_a_disc_is_as_large_as_a_lens_makes_it(tmp_path: Path):
    from tatolab.scene._native import SceneStage

    scene = tmp_path / "lens.usda"
    scene.write_text(A_LENS)
    drawing = SceneStage(scene, "", tmp_path).drawing_textures()
    view = drawing.view(200, 100)

    focus = CamerasOfTheScene().focus(drawing, (200, 100), "/Lens", view, None)
    # An opening of 25 mm, seen from a point 4 m away, against the 40 cm a meter away the picture shows.
    for distance in (2.5, 4.0, 9.0, 21.0):
        assert disc_at(distance, focus, view) == pytest.approx(0.025 * (1 / 4 - 1 / distance) / 0.4, abs=1e-5)
    pulled = CamerasOfTheScene().focus(drawing, (200, 100), "/Lens", view, 9.0)
    assert disc_at(9.0, pulled, view) == pytest.approx(0.0, abs=1e-6) and disc_at(4.0, pulled, view) < 0.0


@pytest.mark.parametrize("without", ["float fStop = 2", "float focusDistance = 4"])
def test_a_lens_that_focuses_everything_blurs_nothing(tmp_path: Path, without: str):
    each_frame, ctx, states, _, _ = a_scene_render()
    scene = tmp_path / "lens.usda"
    scene.write_text(A_LENS.replace(without, ""))
    states.waiting.append(SceneState(str(scene)))
    each_frame(ctx)
    assert ctx.lens_blur.writes[-1] == 0.0


def test_the_focus_is_pulled_by_a_number(tmp_path: Path):
    focus_distance = ValueInput(None)
    each_frame, ctx, states, _, _ = a_scene_render(focus_distance=focus_distance)
    scene = tmp_path / "lens.usda"
    scene.write_text(A_LENS)
    states.waiting.append(SceneState(str(scene)))
    each_frame(ctx)
    focus_distance.value = 12.0
    each_frame(ctx)
    near, far = ctx.depth_in_focus.writes[-2:]
    assert near > far > 0.0
    assert ctx.lens_blur.writes[-1] == ctx.lens_blur.writes[-2] > 0.0
