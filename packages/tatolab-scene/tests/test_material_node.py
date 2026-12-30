# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Material node hands on one material, its values edited and wired, that any number of objects
down the scene wire are drawn with."""

from __future__ import annotations

import json
import time
from dataclasses import replace
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import pytest
from scene_render_stand_ins import ContextStandIn, a_scene_render
from scene_render_stand_ins import RecordingOutputPin as RecordingTexturePin
from tatolab.scene import material_lit_ball, scene_render
from tatolab.scene.instances import scene_with_the_copies
from tatolab.scene.material import MATERIAL_ROW_PATH, Material
from tatolab.scene.material_lit_ball import LIT_BALL_SIZE, LIT_BALL_TIMING, LitBall
from tatolab.scene.model import scene_with_the_object_added
from tatolab.scene.scene_render_opened_stage import OpenedStage
from tatolab.scene.scene_state import AddedObject, MaterialState, PictureOfAMaterial, SceneState
from tatolab.sdk import Asset, Color, ColorInfo, Texture, Vector3
from test_model_node import FLOOR, SHARD, ArrivingScenes, NamedProjectContext
from test_scene_node import RecordingOutputPin, ValueInput
from test_scene_materialx_inputs import FLOOR_USDA, PARQUET
from test_scene_render_instances import copies_of

DOCUMENT = Asset("0a6f8a51-3c8a-4c52-9f0c-6f4a3a1e2b7d")
EMPTY: "dict[str, Any]" = {"document": None, "material_name": "", "taken_from": "", "values": "", "inputs": (), "preview": False}
RED = """
    def Scope "Looks"
    {
        def Material "Red"
        {
            token outputs:surface.connect = </World/Looks/Red/Surface.outputs:surface>
            def Shader "Surface"
            {
                uniform token info:id = "UsdPreviewSurface"
                color3f inputs:diffuseColor = (1, 0, 0)
                float inputs:roughness = 0.75
                token outputs:surface
            }
        }
    }
"""


@pytest.fixture(autouse=True)
def computed_values_built_as_read(monkeypatch: pytest.MonkeyPatch) -> None:
    """What the runtime builds off the frame thread is built as it is read, where no runtime runs."""
    monkeypatch.setattr("tatolab.scene.material.computed", lambda build: SimpleNamespace(get=build))


class PicturePin:
    def __init__(self, *frames: Texture) -> None:
        self.waiting = list(frames)

    def read(self) -> "Texture | None":
        return self.waiting.pop(0) if self.waiting else None


def an_element(name: str, *frames: Texture, **wired: Any) -> Any:
    return SimpleNamespace(
        input=name, picture=PicturePin(*frames), **{"number": None, "color": None, "vector": None, **wired}
    )


def a_frame(surface_id: str, timestamp_ns: int = 1) -> Texture:
    return Texture(surface_id, 8, 4, "rgba8_unorm", ColorInfo(space="sRGB - Display"), timestamp_ns)


class AMaterial:
    """A Material node named Steel in a project holding the parquet document."""

    def __init__(self, tmp_path: Path, *scenes: "SceneState | None", **inputs: Any) -> None:
        self.document = tmp_path / "parquet.mtlx"
        self.document.write_text(PARQUET)
        self.pins = {name: ValueInput(value) for name, value in {**EMPTY, **inputs}.items()}
        self.sent = RecordingOutputPin()
        self.ctx = NamedProjectContext({DOCUMENT.asset: self.document}, "Steel")
        self.lit_ball = RecordingOutputPin()
        self.each_look = Material.__wrapped__(
            scene=ArrivingScenes(*scenes), material=self.sent, lit_ball=self.lit_ball, ctx=self.ctx, **self.pins
        )

    def look(self) -> MaterialState:
        """The material sent by a look once the document's inputs are read."""
        until = time.monotonic() + 30
        self.each_look(self.ctx)
        while "properties" not in self.row and time.monotonic() < until:
            time.sleep(0.01)
            self.each_look(self.ctx)
        return self.sent.writes[-1]

    @property
    def row(self) -> "dict[str, Any]":
        (row,) = self.ctx.contents_reports[-1]
        return row


def values_of(state: MaterialState) -> "dict[str, tuple[float, ...]]":
    return {attribute.removeprefix("inputs:"): numbers for _, attribute, numbers in state.values}


def test_a_material_describes_its_documents_inputs_and_hands_on_the_values_edited(tmp_path: Path):
    steel = AMaterial(tmp_path, document=DOCUMENT)
    sent = steel.look()
    assert sent == MaterialState("Steel", str(steel.document)), "nothing is given over the document's own values"
    assert steel.row["path"] == MATERIAL_ROW_PATH
    assert steel.row["properties"]["surface:metalness"] == 0.3
    assert steel.row["described"]["surface:metalness"]["kind"] == "number"
    assert steel.row["described"]["color:file"]["kind"] == "image"

    edit = {"path": MATERIAL_ROW_PATH, "properties": {"surface:metalness": 0.75}}
    answered = steel.ctx.editor(edit)
    assert json.loads(answered["values"]) == {"surface:metalness": 0.75}
    another = steel.ctx.editor({"path": MATERIAL_ROW_PATH, "properties": {"pattern:amount": 1.5}})
    assert json.loads(another["values"]) == {"surface:metalness": 0.75, "pattern:amount": 1.5}, (
        "an edit goes over the one before it that has not reached the input"
    )
    assert values_of(steel.look()) == {"surface:metalness": (0.75,), "pattern:amount": (1.5,)}

    steel.pins["values"].value = another["values"]
    steel.look()
    steel.pins["values"].value = ""
    assert values_of(steel.look()) == {}, "an undo lets go of the edits"


@pytest.mark.parametrize(
    ("properties", "words"),
    [
        ({"surface:metalness": "much"}, "send a number"),
        ({"surface:no_such": 1.0}, "no input surface:no_such"),
        ({"color:file": 1.0}, "takes a picture"),
        ({}, "To fix"),
    ],
)
def test_an_edit_no_input_takes_is_refused(tmp_path: Path, properties: "dict[str, Any]", words: str):
    steel = AMaterial(tmp_path, document=DOCUMENT)
    steel.look()
    with pytest.raises(ValueError, match=words):
        steel.ctx.editor({"path": MATERIAL_ROW_PATH, "properties": properties})


def test_wires_drive_the_inputs_they_name_over_the_edits(tmp_path: Path):
    steel = AMaterial(tmp_path, document=DOCUMENT, values='{"surface:metalness": 0.5}')
    steel.pins["inputs"].value = (
        an_element("surface:metalness", number=0.9),
        an_element("surface:base", vector=Vector3(1.0, 2.0, 3.0)),
        an_element("surface:specular_color", color=Color(1.0, 0.5, 0.0)),
        an_element("color:file", a_frame("camera-0"), a_frame("camera-1")),
    )
    values = values_of(steel.look())
    assert values["surface:metalness"] == (0.9,)
    assert values["surface:specular_color"] == pytest.approx((1.0, 0.21404, 0.0), abs=1e-5), "linear light"
    assert "surface:base" not in values
    assert "surface:base takes number, not the value wired" in steel.ctx.not_ready[-1]
    assert steel.row["wired"] == {
        "surface:metalness": {"input": "inputs", "element": 0},
        "surface:specular_color": {"input": "inputs", "element": 2},
        "color:file": {"input": "inputs", "element": 3},
    }
    (picture,) = steel.sent.writes[-1].pictures
    assert (picture.input, picture.frame.surface_id) == ("color:file", "camera-1"), "the newest frame stays"

    steel.pins["inputs"].value = ()
    assert values_of(steel.look()) == {"surface:metalness": (0.5,)} and steel.sent.writes[-1].pictures == ()
    assert steel.ctx.ready_reports >= 1


def test_a_material_taken_from_an_object_keeps_the_values_the_scene_gives_it(tmp_path: Path):
    room = tmp_path / "room.usda"
    room.write_text(FLOOR.replace('    def Mesh "Floor"\n    {', RED + '    def Mesh "Floor"\n    {\n        rel material:binding = </World/Looks/Red>'))
    edited = 'over "World"\n{\n over "Looks"\n {\n  over "Red"\n  {\n   over "Surface"\n   {\n    float inputs:roughness = 0.25\n   }\n  }\n }\n}\n'
    scene = SceneState(str(room), "#usda 1.0\n" + edited)
    red = AMaterial(tmp_path, scene, taken_from="/World/Floor")
    sent = red.look()

    assert (sent.document, sent.material) == (str(room), "/World/Looks/Red")
    assert {prim for prim, _, _ in sent.values} == {"Surface"}
    assert values_of(sent)["roughness"] == (0.25,) and values_of(sent)["diffuseColor"] == (1.0, 0.0, 0.0)
    answered = red.ctx.editor({"path": MATERIAL_ROW_PATH, "properties": {"diffuseColor": [0.0, 0.5, 1.0]}})
    assert json.loads(answered["values"]) == {"diffuseColor": [0.0, 0.5, 1.0]}

    shard = tmp_path / "shard.usda"
    shard.write_text(SHARD)
    dressed = scene_with_the_object_added(SceneState(""), AddedObject("Shard", str(shard), None), red.look())
    opened = OpenedStage(dressed)
    opened.follow(dressed)
    inputs = {name: value for name, value, _ in opened.stage.material_inputs_of("/Added/Shard/Mesh")}
    assert inputs["diffuseColor"] == (0.0, 0.5, 1.0) and inputs["roughness"] == pytest.approx(0.25)


def test_a_material_taken_from_an_object_drawn_through_materialx_is_the_document(tmp_path: Path):
    room = tmp_path / "room.usda"
    room.write_text(FLOOR_USDA)
    edited = '#usda 1.0\nover "World"\n{\n over "Looks"\n {\n  over "Parquet"\n  {\n   float inputs:surface:metalness = 0.6\n  }\n }\n}\n'
    steel = AMaterial(tmp_path, SceneState(str(room), edited), taken_from="/World/Floor")
    sent = steel.look()
    assert (sent.document, sent.material) == (str(steel.document), "parquet")
    assert values_of(sent)["surface:metalness"] == pytest.approx((0.6,))


@pytest.mark.parametrize(
    ("inputs", "words"),
    [
        ({}, "names no material"),
        ({"document": Asset("5b1cb9b0-0d5e-4b8f-9a63-9d2f2c4c7f11")}, "not in the project"),
        ({"taken_from": "/World/Floor"}, "no scene has arrived"),
    ],
)
def test_a_material_naming_none_says_what_to_name_and_hands_nothing_on(tmp_path: Path, inputs: "dict[str, Any]", words: str):
    steel = AMaterial(tmp_path, **inputs)
    steel.each_look(steel.ctx)
    steel.each_look(steel.ctx)
    assert steel.sent.writes == [] and len(steel.ctx.not_ready) == 1
    assert words in steel.ctx.not_ready[0]


def test_a_material_travels_on_the_wire_and_objects_and_copies_share_the_one(tmp_path: Path):
    steel = MaterialState("Steel", "steel.mtlx", "steel", (("", "inputs:a:b", (0.5,)),))
    playing = replace(steel, pictures=(PictureOfAMaterial("a:file", a_frame("camera-0", 7)),))
    assert playing != steel, "an input keeps the value it holds where an equal one arrives"
    read = MaterialState.from_bytes(playing.to_bytes())
    assert read == playing and read.pictures == playing.pictures

    scene = scene_with_the_object_added(None, AddedObject("Chair", "chair.usda", None), steel)
    scene = scene_with_the_copies(scene, AddedObject("Dots", "dot.usda", None, instanced=True), copies_of("Dots", [[0, 0, 0]]), playing)
    assert [added.material for added in scene.added] == ["Steel", "Steel"] and scene.materials == (steel,)
    assert scene == replace(scene, pictures=()), "another frame lays nothing out again"
    scene = SceneState.from_bytes(scene.to_bytes())
    assert [(name, picture.frame.surface_id) for name, picture in scene.pictures] == [("Steel", "camera-0")]
    assert [added.material for added in scene.added] == ["Steel", "Steel"]


def test_a_picture_wired_into_a_material_is_drawn_and_plays_without_laying_the_scene_out(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    monkeypatch.setattr(scene_render.log, "warning", lambda message, **attrs: None)  # Its file's image is not there.
    room, shard, document = tmp_path / "room.usda", tmp_path / "shard.usda", tmp_path / "parquet.mtlx"
    for file, text in ((room, FLOOR), (shard, SHARD), (document, PARQUET)):
        file.write_text(text)
    each_frame, ctx, states, _, _ = a_scene_render()

    def playing(*frames: Texture) -> SceneState:
        pictures = tuple(PictureOfAMaterial("color:file", frame) for frame in frames)
        steel = MaterialState("Steel", str(document), pictures=pictures)
        return scene_with_the_object_added(SceneState(str(room)), AddedObject("Shard", str(shard), None), steel)

    for tick in range(3):
        states.waiting.append(playing(a_frame(f"camera-{min(tick, 1)}", min(tick, 1))))
        each_frame(ctx)
    *_, live = ctx.gpu_full_access.kernels[0].draws[-1]["bindings"]["images"]
    assert live.copied_from == "camera-1"
    assert [name for name, _ in ctx.timings].count("take_up") == 1

    states.waiting.append(playing())
    each_frame(ctx)
    assert live.closed, "the file's own image is read again once the wire is gone"


def test_a_lit_ball_is_drawn_as_its_material_changes_and_not_at_every_frame(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    now = [100.0]
    monkeypatch.setattr(material_lit_ball, "time", SimpleNamespace(monotonic=lambda: now[0]))
    document = tmp_path / "red.usda"
    document.write_text('#usda 1.0\ndef Xform "World"\n{' + RED + "}\n")
    ctx, picture = ContextStandIn(), RecordingTexturePin()
    ball = LitBall(ctx, picture)
    show = ctx.keeping_its_blocks(ball.show)
    red = MaterialState("Red", str(document), "/World/Looks/Red")

    for _ in range(30):  # Half a second of frames.
        show(ctx, red)
        now[0] += 1 / 60
    assert len(picture.writes) == 1, "the same material is not drawn again at each frame"
    assert (picture.writes[0].width, picture.writes[0].height) == (LIT_BALL_SIZE, LIT_BALL_SIZE)
    assert ctx.not_ready == [], "nothing about the ball's own scene is said on the Material"
    assert ctx.blocks[-2:] == [("whole frame", (LIT_BALL_TIMING,)), (LIT_BALL_TIMING, ())]
    assert "color" not in dict(ctx.timings), "the times of the ball's passes stay off the Material"

    ball.show(ctx, replace(red, values=(("Surface", "inputs:roughness", (0.1,)),)))
    assert len(picture.writes) == 2, "a value edited shows at once"

    for frame in (a_frame("camera-0", 0), a_frame("camera-1", 1)):
        now[0] += 0.2
        ball.show(ctx, replace(red, pictures=(PictureOfAMaterial("diffuseColor", frame),)))
        assert [(name, each.frame) for name, each in ball._scene.state.pictures] == [("Red", frame)]
    assert len(picture.writes) == 4, "a live picture plays on the ball"


def test_a_material_draws_a_ball_only_for_a_client_that_asks_for_it(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    shown: "list[MaterialState]" = []
    monkeypatch.setattr(
        "tatolab.scene.material.LitBall",
        lambda ctx, picture: SimpleNamespace(show=lambda frame_ctx, state: shown.append(state)),
    )
    steel = AMaterial(tmp_path, document=DOCUMENT)
    steel.look()
    assert shown == []
    steel.pins["preview"].value = True
    assert steel.look() == shown[-1]
