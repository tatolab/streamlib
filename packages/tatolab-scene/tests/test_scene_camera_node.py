# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Scene Camera node adds its camera to the scene on the scene wire, for a Scene Render to look
through, and passes on what the chain before it added."""

from __future__ import annotations

from dataclasses import replace
from pathlib import Path
from typing import Any

import pytest

from tatolab.scene.scene_camera import SceneCamera, scene_with_the_camera_added
from tatolab.scene.scene_render_opened_stage import OpenedStage
from tatolab.scene.scene_render_shadows import SHADOW_ATLAS_BINDING
from tatolab.scene.scene_state import AddedCamera, AddedLight, SceneState
from scene_render_stand_ins import a_scene_render, kernel_labeled
from test_model_node import FLOOR, MOVED, ArrivingScenes, NamedProjectContext
from test_scene_node import RecordingOutputPin, ValueInput
from test_scene_render_cameras import a_scene_of_two_cameras, eye_of_the_picture
from test_scene_render_shadows import matte_kernel, the_lit_room

SIDE = AddedCamera("Side", tuple(MOVED.numbers))
WHERE_THE_SIDE_STANDS = tuple(MOVED.numbers[index] for index in (3, 7, 11))
ELSEWHERE = (1.0, 0.0, 0.0, 7.0, 0.0, 1.0, 0.0, 8.0, 0.0, 0.0, 1.0, 9.0, 0.0, 0.0, 0.0, 1.0)


def test_a_camera_is_added_to_the_newest_scene_and_follows_its_inputs():
    the_set = SceneState("/scenes/set.usda", lights=(AddedLight("Key", "spot"),))
    place_at, field_of_view, stage = ValueInput(None), ValueInput(40.0), RecordingOutputPin()
    each_look = SceneCamera.__wrapped__(
        scene=ArrivingScenes(the_set, None), place_at=place_at, field_of_view=field_of_view, stage=stage
    )

    each_look(NamedProjectContext({}, "Side"))
    place_at.value, field_of_view.value = MOVED, 25.0
    each_look(NamedProjectContext({}, "Side"))

    first, second = stage.writes
    assert first == replace(the_set, cameras=(AddedCamera("Side", node="the-uuid-of-Side"),))
    assert second == replace(the_set, cameras=(replace(SIDE, field_of_view=25.0, node="the-uuid-of-Side"),))
    assert SceneState.from_bytes(second.to_bytes()) == second


def test_a_camera_of_the_same_name_is_replaced_and_others_are_kept():
    scene = scene_with_the_camera_added(scene_with_the_camera_added(None, SIDE), AddedCamera("Top"))
    assert scene == SceneState("", cameras=(SIDE, AddedCamera("Top")))
    assert scene_with_the_camera_added(scene, AddedCamera("Side")).cameras == (AddedCamera("Top"), AddedCamera("Side"))


def test_a_picture_looks_through_an_added_camera_by_name_or_where_the_scene_has_none(tmp_path: Path):
    camera = ValueInput("")
    each_frame, ctx, states, _, _ = a_scene_render(camera=camera)
    states.waiting.append(replace(a_scene_of_two_cameras(tmp_path), cameras=(SIDE,)))
    each_frame(ctx)
    assert eye_of_the_picture(ctx) == (0.0, 0.0, 5.0), "the scene's own first camera unless one is named"
    camera.value = "/AddedCameras/Side"
    each_frame(ctx)
    assert eye_of_the_picture(ctx) == WHERE_THE_SIDE_STANDS

    floor = tmp_path / "floor.usda"
    floor.write_text(FLOOR)
    camera.value = ""
    states.waiting.append(SceneState(str(floor), cameras=(SIDE,)))
    each_frame(ctx)
    assert eye_of_the_picture(ctx) == WHERE_THE_SIDE_STANDS


def test_a_camera_that_only_moves_is_placed_without_drawing_the_stage_again(tmp_path: Path):
    floor = tmp_path / "floor.usda"
    floor.write_text(FLOOR)
    standing = SceneState(str(floor), cameras=(AddedCamera("Top", ELSEWHERE), SIDE))
    opened = OpenedStage(standing)
    opened.follow(standing)
    drawing = opened.stage.drawing_textures()
    moved = replace(standing, cameras=(standing.cameras[0], replace(SIDE, placement=ELSEWHERE)))

    changed = opened.values_alone_changed_by(moved)
    assert changed == [("/AddedCameras/Side", "xformOp:transform")]
    assert opened.moves_cameras_alone(changed)
    in_a_file_s_own = ("/AddedCameras/Box", "xformOp:transform")
    assert not opened.moves_cameras_alone([*changed, in_a_file_s_own]), "a file's own object casts a shadow"
    opened.follow(moved)
    placed = opened.stage.drawing_textures_with_moved_prims(drawing, changed)

    assert placed is not None, "a camera's move takes no new drawing"
    assert placed.view(64, 32, None, None, "/AddedCameras/Side")[1] == (7.0, 8.0, 9.0)
    assert opened.prims_of_the_nodes[-1] == {"path": "/AddedCameras/Side", "node": "Side", "node_id": "", "is_its": "camera"}
    zoomed = replace(moved, cameras=(moved.cameras[0], replace(moved.cameras[1], field_of_view=20.0)))
    assert opened.values_alone_changed_by(zoomed) is None
    assert opened.values_alone_changed_by(replace(moved, cameras=())) is None
    opened.follow(replace(moved, cameras=()))
    assert opened.stage.drawing_textures().cameras(64, 32) == []


def test_a_camera_that_only_moves_leaves_the_shadows_as_they_are_drawn(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render(camera=ValueInput("/AddedCameras/Side"))
    room = str(the_lit_room(tmp_path))
    states.waiting.append(SceneState(room, cameras=(SIDE,)))
    each_frame(ctx)
    shadows = kernel_labeled(ctx, "scene-render-shadows")
    surfaces = matte_kernel(ctx)
    atlas = surfaces.draws[-1]["bindings"][SHADOW_ATLAS_BINDING]
    assert len(shadows.draws) == 1

    states.waiting.append(SceneState(room, cameras=(replace(SIDE, placement=ELSEWHERE),)))
    each_frame(ctx)
    assert eye_of_the_picture(ctx) == (7.0, 8.0, 9.0)
    assert len(shadows.draws) == 1, "no light and no object moved"
    assert surfaces.draws[-1]["bindings"][SHADOW_ATLAS_BINDING] is atlas

    states.waiting.append(SceneState(room, cameras=(replace(SIDE, placement=ELSEWHERE, field_of_view=20.0),)))
    each_frame(ctx)
    assert len(shadows.draws) == 2, "anything else lays the scene out again"


def test_its_field_of_view_is_what_the_picture_s_shorter_side_shows(tmp_path: Path):
    floor = tmp_path / "floor.usda"
    floor.write_text(FLOOR)
    scene = SceneState(str(floor), cameras=(AddedCamera("Square", None, 90.0),))
    opened = OpenedStage(scene)
    opened.follow(scene)
    drawing: Any = opened.stage.drawing_textures()

    ((_, *wide, _, _, _),), ((_, *tall, _, _, _),) = drawing.cameras(200, 100), drawing.cameras(100, 200)

    assert wide == pytest.approx([2.0, 1.0]) and tall == pytest.approx([1.0, 2.0])
    with pytest.raises(ValueError, match="the camera Square.*not between 0 and 180"):
        opened.follow(replace(scene, cameras=(AddedCamera("Square", None, 180.0),)))


@pytest.mark.parametrize(("meters_per_unit", "a_centimeter"), [(1, 0.01), (0.01, 1.0)])
def test_a_camera_in_a_room_under_a_big_sky_draws_what_stands_a_centimeter_ahead(
    tmp_path: Path, meters_per_unit: float, a_centimeter: float
):
    under_a_sky = tmp_path / "sky.usda"
    under_a_sky.write_text(
        f"""#usda 1.0
( metersPerUnit = {meters_per_unit} )
def Mesh "Sky" {{
    int[] faceVertexCounts = [4]
    int[] faceVertexIndices = [0, 1, 2, 3]
    point3f[] points = [(-7e5, -1, -7e5), (-7e5, -1, 7e5), (7e5, -1, 7e5), (7e5, -1, -7e5)]
}}
"""
    )
    scene = SceneState(str(under_a_sky), cameras=(SIDE,))
    opened = OpenedStage(scene)
    opened.follow(scene)

    _, _, _, near, _, _ = opened.stage.drawing_textures().view(640, 360)

    assert near == pytest.approx(a_centimeter)
