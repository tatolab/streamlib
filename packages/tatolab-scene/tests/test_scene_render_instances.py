# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render draws each instanced object's copies, such as an Instances node's, in one draw per
pass that draws the scene: its meshes' corners alone, once for each copy, placed from a texture
it rewrites when the copies move, without laying the scene out again."""

from __future__ import annotations

from dataclasses import replace
from pathlib import Path
from typing import Any

import numpy
import pytest
from scene_render_frame_program_stand_in import FrameDroppedStandIn
from scene_render_stand_ins import EditorViewInputs, a_camera_at, a_scene_render, kernel_labeled, the_room
from tatolab.scene import scene_render_cameras_drawn, scene_render_editor_view, scene_render_instances
from tatolab.scene.instances import copies_numbers, scene_with_the_copies
from tatolab.scene.scene_render_instances import FLOATS_PER_ROW, MOST_INSTANCED_OBJECTS, instance_rows
from tatolab.scene.scene_render_push_constants import push_constants
from tatolab.scene.scene_render_lights_casting_shadows import MOST_SHADOW_TILES
from tatolab.scene.scene_state import AddedObject, ObjectCopies, SceneState
from tatolab.sdk import Vector3
from test_model_node import SHARD
from test_scene_render_shadows import the_lit_room


A_CAMERA_160_AWAY = """
def Camera "Camera"
{
    float2 clippingRange = (0.1, 10000)
    double3 xformOp:translate = (0, 0, 160)
    uniform token[] xformOpOrder = ["xformOp:translate"]
}
"""


def copies_of(name: str, positions: "list[list[float]]") -> ObjectCopies:
    placed = numpy.array(positions, dtype=numpy.float32).reshape(-1, 3)
    numbers, _, _ = copies_numbers(len(positions), placed, None, None)
    return ObjectCopies(name, numbers)


def with_dots(room: str, tmp_path: Path, positions: "list[list[float]]", name: str = "Dots") -> SceneState:
    shard = tmp_path / "shard.usda"
    shard.write_text(SHARD)
    added = AddedObject(name, str(shard), None, instanced=True)
    return scene_with_the_copies(SceneState(room), added, copies_of(name, positions))


def draws_through(kernel: Any) -> "list[dict[str, Any]]":
    return [draw for draw in kernel.draws if "first_instance" in draw]


def rows_read_by(draw: "dict[str, Any]") -> "numpy.ndarray":
    """The instance rows `draw` reads from its instances buffer, as `INSTANCE_INPUT` lays them out."""
    rows = numpy.frombuffer(bytes(draw["vertex_buffers"][1].data), dtype="<f4").reshape(-1, FLOATS_PER_ROW)
    return rows[draw["first_instance"] : draw["first_instance"] + draw["instance_count"]]


def corners_drawn_by(draw: "dict[str, Any]") -> "list[int]":
    """The vertices `draw` draws through its index buffer, in order."""
    indices = numpy.frombuffer(bytes(draw["index_buffer"].data), dtype="<u4")
    return indices[draw["first_index"] : draw["first_index"] + draw["index_count"]].tolist()


def keeps_what_the_scene_drew(copies: "dict[str, Any]", scene: "dict[str, Any]") -> bool:
    """Whether the draw of the copies keeps every target the draw of the scene before it drew
    into: a target a draw does not keep is cleared before it, wiping the scene."""
    targets = [*scene["color_targets"], *([scene["depth_target"]] if scene.get("depth_target") is not None else [])]
    kept = copies.get("keep", [])
    return bool(targets) and all(any(target is held for held in kept) for target in targets)


def test_each_pass_drawing_the_scene_draws_the_copies_after_it_in_one_instanced_draw(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(with_dots(str(the_room(tmp_path)), tmp_path, [[0, 0, 0], [1, 0, 0], [2, 0, 0]]))
    each_frame(ctx)

    for label in ("scene-render-depth", "scene-render-color"):
        kernel = kernel_labeled(ctx, label)
        scene, copies = kernel.draws
        assert "index_buffer" in scene and "first_instance" not in scene
        assert copies["index_buffer"] is not scene["index_buffer"] and "index_ranges" not in copies
        # The floor's two triangles first, then the shard's one.
        assert corners_drawn_by(copies) == [6, 7, 8] and copies["instance_count"] == 3
        assert copies["vertex_buffers"] == scene["vertex_buffers"], "the scene's corners, then the instances' rows"
        rows = rows_read_by(copies)
        assert rows[:, 0].tolist() == [0, 1, 2], "each copy where it is"
        assert rows[:, 7].tolist() == [1, 2, 3], "each its copy's number plus one"
        assert keeps_what_the_scene_drew(copies, scene), f"{label}'s copies draw over the scene, not in place of it"


def test_the_scene_reads_rows_at_the_origin_one_per_tile_and_each_object_its_copies_after():
    first = copies_of("Dots", [[1, 2, 3], [4, 5, 6]])
    data, first_rows = instance_rows([first, copies_of("More", [[7, 8, 9]])])
    rows = numpy.frombuffer(data, dtype="<f4").reshape(-1, FLOATS_PER_ROW)

    assert rows[:MOST_SHADOW_TILES, 3].tolist() == list(range(MOST_SHADOW_TILES)), "the scene's instances name their tile"
    assert rows[:MOST_SHADOW_TILES, 7].tolist() == [0] * MOST_SHADOW_TILES, "and draw no copy"
    assert rows[0, 4:7].tolist() == [1, 1, 1] and rows[0, 8:11].tolist() == [1, 1, 1]
    assert first_rows == [MOST_SHADOW_TILES, MOST_SHADOW_TILES + 2]
    assert rows[MOST_SHADOW_TILES:, 0:3].tolist() == [[1, 2, 3], [4, 5, 6], [7, 8, 9]]
    assert rows[MOST_SHADOW_TILES:, 7].tolist() == [1, 2, 1]
    assert len(rows) == MOST_SHADOW_TILES + 3, "one row a copy, however many tiles it is drawn into"


def test_copies_that_move_rewrite_their_texture_and_lay_nothing_out_again(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    room = str(the_room(tmp_path))
    states.waiting.append(with_dots(room, tmp_path, [[0, 0, 0], [1, 0, 0]]))
    each_frame(ctx)
    color = kernel_labeled(ctx, "scene-render-color")
    buffer = color.draws[-1]["vertex_buffers"][1]
    writes = buffer.writes

    moved = with_dots(room, tmp_path, [[5, 0, 0], [6, 0, 0], [7, 0, 0]])
    states.waiting.append(moved)
    each_frame(ctx)

    assert color.draws[-1]["instance_count"] == 3, "the count follows the copies"
    assert color.draws[-1]["vertex_buffers"][1] is buffer and buffer.writes == writes + 1, "written again in place"
    assert rows_read_by(color.draws[-1])[:, 0].tolist() == [5, 6, 7]
    assert [name for name, _ in ctx.timings].count("take_up") == 1, "the scene is laid out once"


def test_a_scene_with_no_copies_draws_the_scene_alone(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(with_dots(str(the_room(tmp_path)), tmp_path, []))
    each_frame(ctx)

    assert draws_through(kernel_labeled(ctx, "scene-render-color")) == []


def test_a_pick_on_a_copy_names_the_shape_and_which_copy_it_is(tmp_path: Path):
    editor = EditorViewInputs()
    editor.camera.value = a_camera_at((0.0, 3.0, 3.0), (0.0, 0.0, 0.0))
    each_frame, ctx, states, _, _ = a_scene_render(editor=editor)
    states.waiting.append(with_dots(str(the_room(tmp_path)), tmp_path, [[0, 0, 0], [1, 0, 0], [2, 0, 0]]))
    pick = kernel_labeled(ctx, "scene-render-pick")
    pick.painting = (2.0, 3.0, 0.0, 0.0)  # the shard, mesh 1, and its third copy
    editor.pick_at.value = Vector3(10.0, 10.0, 1)
    each_frame(ctx)

    scene, copies = pick.draws
    assert copies["instance_count"] == 3 and "index_buffer" in scene
    assert keeps_what_the_scene_drew(copies, scene)
    picked = ctx.contents_reports[-1][0]["properties"]["picked"]
    assert picked["path"] == "/Added/Dots/Mesh"
    assert picked["copy"] == 2
    nodes = ctx.contents_reports[-1][0]["properties"]["nodes"]
    assert nodes == [{"path": "/Added/Dots", "node": "Dots", "node_id": "", "is_its": "copies"}]


def test_a_picked_copy_is_followed_as_it_moves_and_older_ones_leave_until_it_leaves_itself(tmp_path: Path):
    editor = EditorViewInputs()
    editor.camera.value = a_camera_at((0.0, 3.0, 3.0), (0.0, 0.0, 0.0))
    each_frame, ctx, states, _, _ = a_scene_render(editor=editor)
    room = str(the_room(tmp_path))
    shard = tmp_path / "shard.usda"
    shard.write_text(SHARD)
    dots = AddedObject("Dots", str(shard), None, instanced=True)

    def picked_with(positions: "list[list[float]]", left: int = 0, labels: "tuple[str, ...]" = ()) -> "dict[str, Any]":
        copies = replace(copies_of("Dots", positions), left=left, labels=labels)
        states.waiting.append(scene_with_the_copies(SceneState(room), dots, copies))
        each_frame(ctx)
        reported = ctx.contents_reports[-1][0]["properties"]["picked"]
        return {name: value for name, value in reported.items() if name.startswith("copy")}

    kernel_labeled(ctx, "scene-render-pick").painting = (2.0, 2.0, 0.0, 0.0)  # the shard's second copy
    editor.pick_at.value = Vector3(10.0, 10.0, 1)
    assert picked_with([[0, 0, 0], [1, 2, 3]], labels=("one", "two")) == {
        "copy": 1, "copy_position": [1, 2, 3], "copy_size": [1, 1, 1], "copy_label": "two",
    }
    assert picked_with([[1, 4, 3], [9, 9, 9]], left=1) == {
        "copy": 0, "copy_position": [1, 4, 3], "copy_size": [1, 1, 1], "copy_label": "",
    }, "the same copy, now the oldest and moved"
    assert picked_with([[9, 9, 9]], left=2) == {"copy": None}, "it left"

    editor.view_prim.value, editor.view_copy.value = "/Added/Dots", 1
    assert picked_with([[9, 9, 9], [5, 5, 5]], left=2)["copy_position"] == [5, 5, 5], "the copy asked for by its place"
    assert picked_with([[5, 5, 5], [6, 6, 6]], left=3)["copy"] == 0, "followed, and not asked for again"
    editor.pick_at.value = Vector3(10.0, 10.0, 2)
    assert picked_with([[5, 5, 5], [6, 6, 6]], left=3)["copy"] == 1, "a pick at a point since"
    editor.view_copy.value = 0
    assert picked_with([[5, 5, 5], [6, 6, 6]], left=3)["copy"] == 0


def test_a_copy_asked_for_before_it_is_drawn_waits_for_it_until_a_newer_pick_or_another_scene(tmp_path: Path):
    editor = EditorViewInputs()
    editor.camera.value = a_camera_at((0.0, 3.0, 3.0), (0.0, 0.0, 0.0))
    each_frame, ctx, states, _, _ = a_scene_render(editor=editor)
    room = the_room(tmp_path)
    shard = tmp_path / "shard.usda"
    shard.write_text(SHARD)
    dots = AddedObject("Dots", str(shard), None, instanced=True)

    def picked_among(count: int, left: int = 0, source: Path = room) -> "dict[str, Any] | None":
        copies = replace(copies_of("Dots", [[each, 0, 0] for each in range(count)]), left=left)
        states.waiting.append(scene_with_the_copies(SceneState(str(source)), dots, copies))
        each_frame(ctx)
        return ctx.contents_reports[-1][0]["properties"].get("picked")

    editor.view_prim.value, editor.view_copy.value = "/Added/Dots", 2
    assert picked_among(1) is None, "it has no third copy yet"
    picked = picked_among(4, left=1)
    assert picked is not None and picked["copy"] == 2, "its third copy once it has one"

    other_room = tmp_path / "other_room.usda"
    other_room.write_text(room.read_text())
    picked = picked_among(3, left=10, source=other_room)
    assert picked is not None and picked["copy"] == 2, "asked for again among the other scene's copies"

    editor.view_copy.value = 5
    kernel_labeled(ctx, "scene-render-pick").painting = (1.0, 0.0, 0.0, 0.0)  # the floor, mesh 0
    editor.pick_at.value = Vector3(10.0, 10.0, 1)
    picked = picked_among(3, left=10, source=other_room)
    assert picked is not None and "copy" not in picked
    assert picked_among(8, left=10, source=other_room) == picked, "the newer pick stays"


def test_copies_nearer_and_farther_than_the_scene_are_within_the_depths_both_views_draw(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    editor = EditorViewInputs()
    editor.camera.value = a_camera_at((0.0, 0.0, 160.0), (0.0, 0.0, 0.0))
    each_frame, ctx, states, _, _ = a_scene_render(editor=editor)
    room = the_room(tmp_path)
    room.write_text(room.read_text() + A_CAMERA_160_AWAY)
    depths: "list[tuple[float, float]]" = []

    def noting_the_depths(textures: Any, view: Any, *rest: Any, **named: Any) -> bytes:
        depths.append((view[3], view[4]))
        return push_constants(textures, view, *rest, **named)

    monkeypatch.setattr(scene_render_editor_view, "push_constants", noting_the_depths)
    monkeypatch.setattr(scene_render_cameras_drawn, "push_constants", noting_the_depths)
    states.waiting.append(with_dots(str(room), tmp_path, [[0, 0, 120], [0, 0, -240]]))
    each_frame(ctx)
    assert len(depths) == 3, "the picture's, and the editor view's two parts"
    assert all(near <= 40 and far >= 400 for near, far in depths), depths

    depths.clear()
    states.waiting.append(with_dots(str(room), tmp_path, [[0, 0, 0]]))
    each_frame(ctx)
    assert depths and all(near > 150 and far < 170 for near, far in depths), "the copies drawn before no longer count"


def test_the_box_of_the_copies_holds_each_at_its_size_mirrored_ones_too():
    numbers, _, _ = copies_numbers(
        2, numpy.array([[0, 0, 0], [10, 0, 0]], numpy.float32), numpy.array([[1, 1, 1], [-3, 2, 1]], numpy.float32), None
    )
    of_each = scene_render_instances.box_of_each_copy(ObjectCopies("Dots", numbers), ((0, -1, 0), (1, 1, 2)))
    assert of_each.tolist() == [[[0, -1, 0], [1, 1, 2]], [[7, -2, 0], [10, 2, 2]]]
    box = scene_render_instances.box_of_the_copies(of_each)
    assert box == ((0, -2, 0), (10, 2, 2))
    assert scene_render_instances.box_around([box, ((-5, 0, 0), (0, 0, 9))]) == ((-5, -2, 0), (10, 2, 9))
    assert scene_render_instances.box_around([]) is None


def test_past_the_most_instanced_objects_the_first_are_drawn_and_the_rest_warned_of_once(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    warnings: "list[str]" = []
    monkeypatch.setattr(scene_render_instances.log, "warning", warnings.append)
    each_frame, ctx, states, _, _ = a_scene_render()
    shard = tmp_path / "shard.usda"
    shard.write_text(SHARD)
    scene = SceneState(str(the_room(tmp_path)))
    for index in range(MOST_INSTANCED_OBJECTS + 1):
        name = f"Dots{index}"
        scene = scene_with_the_copies(scene, AddedObject(name, str(shard), None, instanced=True), copies_of(name, [[0, 0, 0]]))
    states.waiting.append(scene)
    each_frame(ctx)
    each_frame(ctx)

    assert len(draws_through(kernel_labeled(ctx, "scene-render-color"))) == 2 * MOST_INSTANCED_OBJECTS
    assert warnings.count(
        f"Scene Render draws the copies of the first {MOST_INSTANCED_OBJECTS} instanced objects of its scene, not all "
        f"{MOST_INSTANCED_OBJECTS + 1}"
    ) == 1


def test_the_copies_are_timed_with_the_pass_they_add_to():
    from tatolab.scene.scene_render_frame_passes import FramePass
    from tatolab.scene.scene_render_instances import CopiesDrawn, CopiesOfAnObject, CopiesOfTheCorners

    drawn = CopiesDrawn()
    drawn.each_object = [CopiesOfTheCorners(0, 3, CopiesOfAnObject(2, 16), 0)]
    scene = FramePass("color", object(), {"color_targets": [], "vertex_buffers": []})
    assert [each.name for each in drawn.with_the_copies(scene)] == ["color", "color"]
