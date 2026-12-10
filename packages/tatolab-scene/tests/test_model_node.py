# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Model node adds a file's object to the scene on the scene wire and passes it on: two Models
after a Scene node reach Scene Render's stage with the scene's own object and both of theirs."""

from __future__ import annotations

from pathlib import Path

from tatolab.scene.model import placement_of, scene_with_the_object_added
from tatolab.scene.scene_render_opened_stage import OpenedStage
from tatolab.scene.scene_state import AddedObject, SceneState
from tatolab.stream import Transform

SHARD = """#usda 1.0
(
    defaultPrim = "Shard"
)

def Xform "Shard"
{
    def Mesh "Mesh"
    {
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
        point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
    }
}
"""

FLOOR = """#usda 1.0
(
    defaultPrim = "World"
)

def Xform "World"
{
    def Mesh "Floor"
    {
        int[] faceVertexCounts = [4]
        int[] faceVertexIndices = [0, 1, 2, 3]
        point3f[] points = [(0, 0, 0), (4, 0, 0), (4, 0, 4), (0, 0, 4)]
    }
}
"""

MOVED = Transform((1.0, 0.0, 0.0, 2.0, 0.0, 1.0, 0.0, 3.0, 0.0, 0.0, 1.0, 4.0, 0.0, 0.0, 0.0, 1.0))


def test_a_place_that_multiplies_a_column_is_placed_as_a_usd_matrix_that_multiplies_a_row():
    placement = placement_of(MOVED)
    assert placement[12:15] == (2.0, 3.0, 4.0), "the translation is the matrix4d's last row"
    assert placement[3] == placement[7] == placement[11] == 0.0


def test_each_model_adds_its_object_after_the_chain_before_it_and_a_scene_starts_at_the_first():
    first = AddedObject("first", "/shapes/a.usda", placement_of(Transform.identity()))
    second = AddedObject("second", "/shapes/b.usda", placement_of(MOVED), visible=False)

    started = scene_with_the_object_added(None, first)
    assert started == SceneState("", "", (), (first,)), "with nothing linked the scene starts at the Model"
    chained = scene_with_the_object_added(SceneState("/scenes/set.usda", "#usda 1.0\n"), first)
    chained = scene_with_the_object_added(chained, second)
    assert [object_.name for object_ in chained.added] == ["first", "second"]
    assert chained.source == "/scenes/set.usda"
    assert scene_with_the_object_added(chained, None) is chained, "with no shape the scene passes on as it is"
    moved_again = AddedObject("first", "/shapes/a.usda", placement_of(MOVED))
    assert [object_ for object_ in scene_with_the_object_added(chained, moved_again).added] == [second, moved_again]


def test_the_added_objects_travel_on_the_wire_and_a_scene_without_them_reads_as_before():
    added = AddedObject("logo", "/shapes/logo.glb", placement_of(MOVED), visible=False)
    state = SceneState("/scenes/set.usda", "", (("/World/Light", "inputs:intensity", 2.0),), (added,))

    assert SceneState.from_bytes(state.to_bytes()) == state
    assert b"added" not in SceneState("/scenes/set.usda").to_bytes()
    assert SceneState.from_bytes(b'{"source": "/scenes/set.usda"}').added == ()


def test_two_models_after_a_scene_reach_scene_render_with_all_three_objects(tmp_path: Path):
    floor = tmp_path / "floor.usda"
    floor.write_text(FLOOR)
    shard = tmp_path / "shard.usda"
    shard.write_text(SHARD)
    from_the_scene = SceneState(str(floor))
    after_the_first = scene_with_the_object_added(
        from_the_scene, AddedObject("left", str(shard), placement_of(Transform.identity()))
    )
    after_the_second = scene_with_the_object_added(
        SceneState.from_bytes(after_the_first.to_bytes()), AddedObject("right", str(shard), placement_of(MOVED))
    )

    opened = OpenedStage(SceneState.from_bytes(after_the_second.to_bytes()))
    opened.follow(SceneState.from_bytes(after_the_second.to_bytes()))
    def meshes() -> "list[str]":
        return sorted(path for path, type_name in opened.stage.prims() if type_name == "Mesh")

    assert meshes() == ["/Added/left/Mesh", "/Added/right/Mesh", "/World/Floor"]
    assert opened.stage.drawing_textures().corner_count == 6 + 3 + 3, "the floor's two triangles and a shard's one each"
    opened.follow(from_the_scene)
    assert meshes() == ["/World/Floor"], "a scene whose Models are gone draws its own object alone"
