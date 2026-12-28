# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Scene Render looks through the camera its `camera` input names, the scene's first where it
names none, and reports each camera to an editor."""

from __future__ import annotations

import struct
from pathlib import Path
from typing import Any

import pytest

import tatolab.scene.scene_render_cameras as cameras_module
from tatolab.scene.scene_state import SceneState
from scene_render_stand_ins import EditorViewInputs, a_camera_at, a_scene_render
from test_scene_node import ValueInput

TWO_CAMERAS = """#usda 1.0
def Mesh "Floor"
{
    int[] faceVertexCounts = [3]
    int[] faceVertexIndices = [0, 1, 2]
    point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
}
def Camera "Wide"
{
    float focalLength = 10
    float horizontalAperture = 20
    float verticalAperture = 10
    double3 xformOp:translate = (0, 0, 5)
    uniform token[] xformOpOrder = ["xformOp:translate"]
}
def Camera "Flat"
{
    token projection = "orthographic"
    float horizontalAperture = 40
    float verticalAperture = 40
    double3 xformOp:translate = (3, 0, 9)
    uniform token[] xformOpOrder = ["xformOp:translate"]
}
def Camera "Hidden"
{
    token visibility = "invisible"
}
"""


def a_scene_of_two_cameras(tmp_path: Path) -> SceneState:
    scene = tmp_path / "scene.usda"
    scene.write_text(TWO_CAMERAS)
    return SceneState(str(scene))


def eye_of_the_picture(ctx: Any) -> "tuple[float, ...]":
    """Where the picture's color pass was last drawn from."""
    push_constants = ctx.gpu_full_access.kernels[0].draws[-1]["push_constants"]
    return tuple(round(number, 3) for number in struct.unpack_from("<3f", push_constants, 64))


def test_the_picture_looks_through_the_camera_named_and_changes_with_the_name(tmp_path: Path, monkeypatch: Any):
    warned: "list[str]" = []
    monkeypatch.setattr(cameras_module.log, "warning", lambda message, **attrs: warned.append(message))
    camera = ValueInput("")
    each_frame, ctx, states, _, _ = a_scene_render(camera=camera)
    states.waiting.append(a_scene_of_two_cameras(tmp_path))
    seen = {}

    for name in ("", "/Flat", "/Wide", "/Hidden", "/Hidden"):
        camera.value = name
        each_frame(ctx)
        seen[name] = eye_of_the_picture(ctx)

    assert seen == {"": (0.0, 0.0, 5.0), "/Flat": (3.0, 0.0, 9.0), "/Wide": (0.0, 0.0, 5.0), "/Hidden": (0.0, 0.0, 5.0)}
    (warning,) = warned
    assert "/Hidden" in warning and "/Wide, /Flat" in warning, "one it cannot look through is warned about once"


def test_the_editor_view_reports_each_camera_and_the_one_looked_through(tmp_path: Path):
    editor = EditorViewInputs()
    editor.camera.value = a_camera_at((0.0, 3.0, 3.0), (0.0, 0.0, 0.0))
    camera = ValueInput("/Flat")
    each_frame, ctx, states, _, _ = a_scene_render(editor=editor, camera=camera)
    states.waiting.append(a_scene_of_two_cameras(tmp_path))
    each_frame(ctx)

    wide, flat = ctx.contents_reports[-1][0]["properties"]["cameras"]

    assert (wide["path"], wide["pivot"], wide["orthographic"], wide["looked_through"]) == ("/Wide", [0.0, 0.0, 5.0], False, False)
    assert (flat["path"], flat["pivot"], flat["orthographic"], flat["looked_through"]) == ("/Flat", [3.0, 0.0, 9.0], True, True)
    # The picture is twice as wide as it is high.
    assert wide["sees"] == pytest.approx([1.0, 0.5]) and flat["sees"] == pytest.approx([4.0, 2.0])

    camera.value = ""
    each_frame(ctx)
    assert [each["looked_through"] for each in ctx.contents_reports[-1][0]["properties"]["cameras"]] == [True, False]
