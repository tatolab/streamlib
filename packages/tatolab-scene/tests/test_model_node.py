# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Model node adds a file's object to the scene on the scene wire and passes it on: two Models
after a Scene node reach Scene Render's stage with the scene's own object and both of theirs."""

from __future__ import annotations

import os
import time
from dataclasses import replace
from pathlib import Path
from typing import Any

from tatolab.scene.model import Model, ScenePrims, missing_part, scene_with_the_object_added
from tatolab.scene.scene_render_opened_stage import OpenedStage
from tatolab.scene.scene_state import AddedLight, AddedObject, SceneState
from tatolab.sdk import Asset, Transform
from test_scene_node import ProjectContext, RecordingOutputPin, ValueInput, the_animation_pins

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
IDENTITY = tuple(Transform.identity().numbers)
SHARD_ASSET = Asset("5d0c2b1a-3e4f-4a6b-8c7d-9e0f1a2b3c4d")


class ArrivingScenes:
    """A Model's `scene`: each read takes the next scene to arrive, or nothing once none is left."""

    def __init__(self, *scenes: "SceneState | None") -> None:
        self.scenes = list(scenes)

    def read(self) -> "SceneState | None":
        return self.scenes.pop(0) if self.scenes else None


class NamedProjectContext(ProjectContext):
    """A Model's context: its node's name and UUID, and a project that, as the runtime does, refuses an
    asset whose file is missing."""

    def __init__(self, files: "dict[str, Path]", node_name: str) -> None:
        super().__init__(files)
        self.node_name = node_name
        self.node_uuid = f"the-uuid-of-{node_name}"

    def asset_content_path(self, asset: str, from_project: "str | None" = None) -> str:
        path = super().asset_content_path(asset, from_project)
        if not Path(path).is_file():
            raise LookupError(f"the asset {asset} is missing: it needs the file {path}")
        return path


def test_a_model_sends_on_the_newest_scene_with_its_object_placed_where_place_at_puts_it(tmp_path: Path):
    shard = tmp_path / "shard.usda"
    shard.write_text(SHARD)
    ctx = NamedProjectContext({SHARD_ASSET.asset: shard}, "Shard")
    the_set = SceneState("/scenes/set.usda")
    shape, visible, stage = ValueInput(SHARD_ASSET), ValueInput(True), RecordingOutputPin()
    each_look: Any = Model.__wrapped__(
        scene=ArrivingScenes(the_set, None),
        shape=shape,
        part=ValueInput(""),
        place_at=ValueInput(MOVED),
        material=ValueInput(None), visible=visible, joints=ValueInput(()), blend_shapes=ValueInput(()),
        stage=stage, **the_animation_pins(),
    )

    each_look(ctx)
    each_look(ctx)
    shape.value = None
    each_look(ctx)

    placed = AddedObject("Shard", str(shard), tuple(MOVED.numbers), node="the-uuid-of-Shard")
    assert stage.writes[0] == SceneState("/scenes/set.usda", "", (placed,))
    assert stage.writes[1] == stage.writes[0], "between arrivals the newest scene is sent on again"
    assert stage.writes[2] == the_set, "with no shape picked the scene passes on as it arrived"


def test_each_model_adds_its_object_after_the_chain_before_it_and_a_scene_starts_at_the_first():
    first = AddedObject("first", "/shapes/a.usda", IDENTITY)
    second = AddedObject("second", "/shapes/b.usda", tuple(MOVED.numbers), visible=False)

    started = scene_with_the_object_added(None, first)
    assert started == SceneState("", "", (first,)), "with nothing linked the scene starts at the Model"
    chained = scene_with_the_object_added(SceneState("/scenes/set.usda", "#usda 1.0\n"), first)
    chained = scene_with_the_object_added(chained, second)
    assert [object_.name for object_ in chained.added] == ["first", "second"]
    assert chained.source == "/scenes/set.usda"
    assert scene_with_the_object_added(chained, None) is chained, "with no shape the scene passes on as it is"
    moved_again = AddedObject("first", "/shapes/a.usda", tuple(MOVED.numbers))
    assert [object_ for object_ in scene_with_the_object_added(chained, moved_again).added] == [second, moved_again]


def test_the_added_objects_travel_on_the_wire_and_a_scene_without_them_reads_as_before():
    added = AddedObject("logo", "/shapes/logo.glb", tuple(MOVED.numbers), visible=False, node="7c7c")
    drives = (("/Skeleton", "joint:Hip", tuple(MOVED.numbers)), ("", "blendShape:jawOpen", 0.5))
    part = AddedObject("lamp", "", None, part="/World/Lamp", drives=drives)
    state = SceneState("/scenes/set.usda", "", (added, part))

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
        from_the_scene, AddedObject("left", str(shard), IDENTITY)
    )
    after_the_second = scene_with_the_object_added(
        SceneState.from_bytes(after_the_first.to_bytes()), AddedObject("right", str(shard), tuple(MOVED.numbers))
    )

    opened = OpenedStage(SceneState.from_bytes(after_the_second.to_bytes()))
    opened.follow(SceneState.from_bytes(after_the_second.to_bytes()))
    def meshes() -> "list[str]":
        return sorted(path for path, type_name in opened.stage.prims() if type_name == "Mesh")

    assert meshes() == ["/Added/left/Mesh", "/Added/right/Mesh", "/World/Floor"]
    assert opened.stage.drawing_textures().corner_count == 6 + 3 + 3, "the floor's two triangles and a shard's one each"
    assert tuple(opened.stage.world_transform_at("/Added/right", 0.0)) == MOVED.numbers, "placed where place_at puts it"
    opened.follow(from_the_scene)
    assert meshes() == ["/World/Floor"], "a scene whose Models are gone draws its own object alone"


LAMP_ONE_ALONG_X = """#usda 1.0
(
    defaultPrim = "World"
)

def Xform "World"
{
    def Mesh "Floor"
    {
        double3 xformOp:translate = (1, 0, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
        point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
    }
}
"""
ONE_ALONG_X = (1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0)


def test_a_model_with_a_part_drives_that_object_and_keeps_its_place_with_nothing_in_place_at(tmp_path: Path):
    floor = tmp_path / "floor.usda"
    floor.write_text(LAMP_ONE_ALONG_X)
    ctx = NamedProjectContext({}, "Floor mover")
    place_at, visible, stage = ValueInput(None), ValueInput(True), RecordingOutputPin()
    each_look: Any = Model.__wrapped__(
        scene=ArrivingScenes(SceneState(str(floor))),
        shape=ValueInput(SHARD_ASSET),
        part=ValueInput("/World/Floor"),
        place_at=place_at,
        material=ValueInput(None), visible=visible, joints=ValueInput(()), blend_shapes=ValueInput(()),
        stage=stage, **the_animation_pins(),
    )
    each_look(ctx)
    place_at.value = MOVED
    each_look(ctx)

    assert stage.writes[0].added == (AddedObject("Floor mover", "", None, True, "/World/Floor", node="the-uuid-of-Floor mover"),)
    opened = OpenedStage(stage.writes[0])
    opened.follow(stage.writes[0])
    assert tuple(opened.stage.world_transform_at("/World/Floor", 0.0)) == ONE_ALONG_X, "a part keeps its own place"
    opened.follow(stage.writes[1])
    assert tuple(opened.stage.world_transform_at("/World/Floor", 0.0)) == MOVED.numbers
    assert sorted(path for path, type_name in opened.stage.prims() if type_name == "Mesh") == ["/World/Floor"]
    visible.value = False
    each_look(ctx)
    opened.follow(stage.writes[2])
    assert opened.stage.drawing_textures().corner_count == 0, "a hidden part is not drawn"


def test_a_model_whose_part_is_gone_passes_the_scene_on_names_what_is_there_and_resumes(tmp_path: Path):
    room = tmp_path / "room.usda"
    room.write_text(LAMP_ONE_ALONG_X.replace('"Floor"', '"Lamp"'))
    ctx = NamedProjectContext({}, "Lamp mover")
    part, stage = ValueInput("/World/Floor"), RecordingOutputPin()
    the_room = SceneState(str(room))
    each_look: Any = Model.__wrapped__(
        scene=ArrivingScenes(the_room),
        shape=ValueInput(None),
        part=part,
        place_at=ValueInput(MOVED),
        material=ValueInput(None), visible=ValueInput(True), joints=ValueInput(()), blend_shapes=ValueInput(()),
        stage=stage, **the_animation_pins(),
    )

    each_look(ctx)
    each_look(ctx)
    assert stage.writes[0] == the_room, "the scene passes on unchanged"
    assert len(ctx.not_ready) == 1, "reported once while it stays gone"
    assert "/World/Floor is not in room.usda" in ctx.not_ready[0]
    assert "Under /World there is now: Lamp" in ctx.not_ready[0]

    part.value = "/World/Lamp"
    each_look(ctx)
    assert stage.writes[-1].added == (
        AddedObject("Lamp mover", "", tuple(MOVED.numbers), True, "/World/Lamp", node="the-uuid-of-Lamp mover"),
    )
    assert ctx.ready_reports == 1

    room.write_text(LAMP_ONE_ALONG_X)
    os.utime(room, (time.time() + 5, time.time() + 5))
    each_look(ctx)
    assert stage.writes[-1] == the_room and "Under /World there is now: Floor" in ctx.not_ready[-1]
    room.write_text(LAMP_ONE_ALONG_X.replace('"Floor"', '"Lamp"'))
    os.utime(room, (time.time() + 10, time.time() + 10))
    each_look(ctx)
    assert stage.writes[-1].added[0].part == "/World/Lamp", "it resumes once the file holds the part again"
    assert ctx.ready_reports == 2


def test_a_model_whose_shape_is_missing_or_names_no_default_prim_passes_the_scene_on(tmp_path: Path):
    nameless = tmp_path / "nameless.usda"
    nameless.write_text(SHARD.replace('defaultPrim = "Shard"', ""))
    ctx = NamedProjectContext({SHARD_ASSET.asset: nameless}, "Shard")
    stage = RecordingOutputPin()
    the_set = SceneState("/scenes/set.usda")
    each_look: Any = Model.__wrapped__(
        scene=ArrivingScenes(the_set),
        shape=ValueInput(SHARD_ASSET),
        part=ValueInput(""),
        place_at=ValueInput(None),
        material=ValueInput(None), visible=ValueInput(True), joints=ValueInput(()), blend_shapes=ValueInput(()),
        stage=stage, **the_animation_pins(),
    )

    each_look(ctx)
    assert stage.writes[-1] == the_set and "names no default prim" in ctx.not_ready[-1]
    nameless.unlink()
    each_look(ctx)
    assert stage.writes[-1] == the_set and "it needs the file" in ctx.not_ready[-1]
    assert str(nameless) in ctx.not_ready[-1]
    nameless.write_text(SHARD)
    each_look(ctx)
    assert stage.writes[-1].added[0].shape == str(nameless) and ctx.ready_reports == 1


def test_a_part_that_is_no_path_from_the_top_is_named_as_such_and_never_looked_for():
    prims = ["/World", "/World/Lamp"]
    for part in ["World/Lamp", "W", "/"]:
        why = missing_part(SceneState("/scenes/room.usda"), part, prims)
        assert why is not None and "not a path from the top" in why, part
    assert missing_part(SceneState("/scenes/room.usda"), "/World/Lamp/", prims) is not None


def test_a_part_the_override_layer_defines_or_lets_go_of_is_looked_for_again(tmp_path: Path):
    room = tmp_path / "room.usda"
    room.write_text(LAMP_ONE_ALONG_X)
    defines_it = 'over "World"\n{\n    def Xform "Extra"\n    {\n    }\n}\n'
    prims = ScenePrims()

    assert "/World/Extra" not in prims.of(SceneState(str(room)))
    assert "/World/Extra" in prims.of(SceneState(str(room), "#usda 1.0\n" + defines_it))
    assert "/World/Extra" not in prims.of(SceneState(str(room), "#usda 1.0\n"))


def test_an_override_layer_that_only_moves_prims_has_none_looked_for_again(tmp_path: Path):
    """Listing the prims of a scene of 47,000 takes a third of a second."""
    room = tmp_path / "room.usda"
    room.write_text(LAMP_ONE_ALONG_X)
    moves_it = 'over "World"\n{\n    over "Floor"\n    {\n        double3 xformOp:translate = (5, 0, 0)\n    }\n}\n'
    prims = ScenePrims()

    resting = prims.of(SceneState(str(room)))

    assert "/World/Floor" in resting
    assert prims.of(SceneState(str(room), "#usda 1.0\n" + moves_it)) is resting


def test_the_open_stage_names_the_node_each_prim_is_of(tmp_path: Path):
    """Names a prim cannot take, or that another node's took, are told apart by the stage alone."""
    shard, floor = tmp_path / "shard.usda", tmp_path / "floor.usda"
    shard.write_text(SHARD)
    floor.write_text(FLOOR)
    scene = SceneState(
        str(floor),
        added=(
            AddedObject("Key 1", str(shard), None, node="5e5e"),
            AddedObject("Mover", "", IDENTITY, True, "/World/Floor"),
            AddedObject("Key-1", str(shard), None, instanced=True),
        ),
        lights=(AddedLight("Key 1.", "sphere", node="6d6d"), AddedLight("7", "dome")),
    )
    opened = OpenedStage(scene)
    assert opened.prims_of_the_nodes == []

    opened.follow(scene)
    assert opened.prims_of_the_nodes == [
        {"path": "/Added/Key_1", "node": "Key 1", "node_id": "5e5e", "is_its": "object"},
        {"path": "/World/Floor", "node": "Mover", "node_id": "", "is_its": "part"},
        {"path": "/Added/Key_1_1", "node": "Key-1", "node_id": "", "is_its": "copies"},
        {"path": "/AddedLights/Key_1_", "node": "Key 1.", "node_id": "6d6d", "is_its": "light"},
        {"path": "/AddedLights/_7", "node": "7", "node_id": "", "is_its": "light"},
    ]
    under_its_name = replace(scene, added=(replace(scene.added[0], node="8c8c"), *scene.added[1:]))
    opened.follow(under_its_name)
    assert opened.prims_of_the_nodes[0]["node_id"] == "8c8c", "another node took the name"
    opened.follow(SceneState(str(floor)))
    assert opened.prims_of_the_nodes == []
