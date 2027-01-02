# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Light node adds its light to the scene on the scene wire, and passes on what the chain before
it added."""

from __future__ import annotations

from dataclasses import replace
from pathlib import Path
from typing import Any

import pytest

from tatolab.scene.light import Light, linear_light_of, scene_with_the_light_added
from tatolab.scene.model import scene_with_the_object_added
from tatolab.scene.scene_render_opened_stage import OpenedStage
from tatolab.scene.scene_state import AddedLight, AddedObject, ObjectCopies, SceneState
from tatolab.sdk import Asset, Color
from scene_render_stand_ins import EditorViewInputs, a_camera_at, a_scene_render
from test_model_node import FLOOR, MOVED, ArrivingScenes, NamedProjectContext
from test_scene_node import RecordingOutputPin, ValueInput

SKY = Asset("8a1f7c22-60d3-4b0e-9a55-2f6f0c1d7e90")

INPUTS: "dict[str, Any]" = {
    "kind": "distant",
    "place_at": None,
    "color": Color(1.0, 1.0, 1.0),
    "intensity": 1.0,
    "size": 1.0,
    "height": None,
    "angle": 0.53,
    "cone_angle": 30.0,
    "cone_softness": 0.0,
    "shadow": True,
    "shadow_softness": 1.0,
    "image": None,
    "visible": True,
}


def a_light_node(*arriving: "SceneState | None", **inputs: Any) -> "tuple[Any, dict[str, ValueInput], RecordingOutputPin]":
    pins = {name: ValueInput(value) for name, value in {**INPUTS, **inputs}.items()}
    stage = RecordingOutputPin()
    return Light.__wrapped__(scene=ArrivingScenes(*arriving), stage=stage, **pins), pins, stage


def test_a_light_is_added_to_the_newest_scene_and_follows_its_inputs(tmp_path: Path):
    the_set = SceneState("/scenes/set.usda", added=(AddedObject("Chair", "chair.usda", None),))
    each_look, pins, stage = a_light_node(the_set, None, kind="rect", size=3.0, intensity=20.0, color=Color(1.0, 0.5, 0.0))
    ctx = NamedProjectContext({}, "Key")

    each_look(ctx)
    pins["place_at"].value = MOVED
    pins["height"].value = 0.5
    each_look(ctx)

    first, second = stage.writes
    assert (first.source, first.added) == (the_set.source, the_set.added)
    (light,) = first.lights
    assert (light.name, light.kind, light.placement, light.intensity) == ("Key", "rect", None, 20.0)
    assert (light.width, light.height) == (3.0, 3.0), "with no height a rect is as tall as it is wide"
    assert light.color == pytest.approx((1.0, 0.21404, 0.0), abs=1e-5)
    assert second.lights[0].placement == tuple(MOVED.numbers) and second.lights[0].height == 0.5
    assert first != second, "Scene Render takes a moved light up"


def test_lights_and_objects_down_the_wire_keep_each_other():
    key, fill = AddedLight("Key", "spot"), AddedLight("Fill", "disk", image=None)
    scene = scene_with_the_light_added(None, key)
    assert scene == SceneState("", lights=(key,)), "with nothing linked the scene starts at the Light"
    scene = scene_with_the_object_added(scene, AddedObject("Chair", "chair.usda", None))
    scene = scene_with_the_light_added(scene, fill)

    assert scene.lights == (key, fill) and len(scene.added) == 1
    brighter = AddedLight("Key", "spot", intensity=5.0)
    assert scene_with_the_light_added(scene, brighter).lights == (fill, brighter)


def test_a_scene_with_lights_travels_as_it_is():
    light = AddedLight("Sky", "dome", tuple(MOVED.numbers), False, (0.1, 0.2, 0.3), 2.0, image="/skies/dusk.hdr")
    scene = SceneState("/scenes/set.usda", copies=(ObjectCopies("Dots", bytes(36)),), lights=(light, AddedLight("Sun", "distant")))
    arrived = SceneState.from_bytes(scene.to_bytes())
    assert arrived == scene and arrived.copies == scene.copies
    assert b"lights" not in SceneState("/scenes/set.usda").to_bytes()


def test_a_dome_with_no_image_in_the_project_lights_without_it_and_says_so(tmp_path: Path):
    sky = tmp_path / "dusk.hdr"
    each_look, pins, stage = a_light_node(kind="dome", image=SKY)
    ctx = NamedProjectContext({SKY.asset: sky}, "Sky")

    each_look(ctx)
    assert stage.writes[-1].lights[0].image is None
    assert len(ctx.not_ready) == 1 and "its image is not in the project" in ctx.not_ready[0]
    sky.write_bytes(b"")
    each_look(ctx)
    assert stage.writes[-1].lights[0].image == str(sky)
    assert ctx.ready_reports == 1
    pins["kind"].value = "sphere"
    each_look(ctx)
    assert stage.writes[-1].lights[0].image is None


def test_the_open_stage_takes_up_added_lights_and_lets_them_go(tmp_path: Path):
    floor = tmp_path / "floor.usda"
    floor.write_text(FLOOR)
    lit = SceneState(str(floor), lights=(AddedLight("Key", "sphere", tuple(MOVED.numbers)),))
    opened = OpenedStage(lit)

    opened.follow(lit)
    assert opened.state == lit
    moved = SceneState(str(floor), lights=(AddedLight("Key", "sphere"),))
    assert opened.values_alone_changed_by(lit) == []
    assert opened.values_alone_changed_by(moved) == [("/AddedLights/Key", "xformOp:transform")]
    assert opened.stage.drawing_textures().lights == [("/AddedLights/Key", "sphere")]
    opened.follow(SceneState(str(floor)))
    assert opened.state.lights == ()


@pytest.mark.parametrize("kind", ["distant", "sphere", "spot", "rect", "disk"])
def test_a_light_that_changes_is_drawn_as_a_stage_opened_with_it_without_laying_it_out_again(tmp_path: Path, kind: Any):
    floor = tmp_path / "floor.usda"
    floor.write_text(FLOOR)
    light, other = AddedLight("Key", kind), AddedLight("Fill", "sphere", intensity=0.5)
    opened = OpenedStage(SceneState(str(floor)))
    opened.follow(SceneState(str(floor), lights=(light, other)))
    drawn = opened.stage.drawing_textures()

    for changed in (
        dict(placement=tuple(MOVED.numbers)), dict(intensity=4.0), dict(color=(1.0, 0.2, 0.0)), dict(width=3.0),
        dict(height=0.5), dict(angle=20.0), dict(cone_angle=50.0, cone_softness=0.4), dict(shadow_softness=2.0),
        dict(casts_shadow=False), dict(intensity=0.0), dict(placement=None, intensity=2.0),
    ):
        light = replace(light, **changed)
        state = SceneState(str(floor), lights=(light, other))
        values = opened.values_alone_changed_by(state)
        opened.follow(state)
        drawn = opened.stage.drawing_textures_with_moved_prims(drawn, values)
        whole = OpenedStage(SceneState(str(floor)))
        whole.follow(state)
        assert drawn is not None and drawn.records == whole.stage.drawing_textures().records, changed


def test_a_light_turned_off_and_on_is_hidden_where_it_is_laid_out(tmp_path: Path):
    floor = tmp_path / "floor.usda"
    floor.write_text(FLOOR)
    light, other = AddedLight("Key", "rect"), AddedLight("Fill", "sphere")
    opened = OpenedStage(SceneState(str(floor)))

    def follow(*lights: AddedLight) -> "list[tuple[str, str]] | None":
        state = SceneState(str(floor), lights=lights)
        values = opened.values_alone_changed_by(state)
        opened.follow(state)
        return values

    follow(light, other)
    lit = opened.stage.drawing_textures()
    placed_again = opened.stage.drawing_textures_with_moved_prims

    off = placed_again(lit, follow(replace(light, visible=False), other))
    assert off.hidden_lights == ["/AddedLights/Key"]
    still_off = placed_again(off, follow(replace(light, visible=False, intensity=3.0), other))
    assert still_off.hidden_lights == ["/AddedLights/Key"], "a light turned off stays off as it is dimmed"
    assert placed_again(still_off, follow(light, other)).records == lit.records

    follow(replace(light, visible=False), other)
    without_it = opened.stage.drawing_textures()
    assert placed_again(without_it, follow(light, other)) is None, "a light the drawing has no record of is laid out"


@pytest.mark.parametrize("changed", [dict(kind="sphere"), dict(image="/wall.png"), dict(name="Rim")])
def test_a_light_of_another_kind_image_or_name_is_laid_out_again(tmp_path: Path, changed: "dict[str, Any]"):
    floor = tmp_path / "floor.usda"
    floor.write_text(FLOOR)
    light = AddedLight("Key", "rect")
    opened = OpenedStage(SceneState(str(floor)))
    opened.follow(SceneState(str(floor), lights=(light,)))

    assert opened.values_alone_changed_by(SceneState(str(floor), lights=(replace(light, **changed),))) is None
    assert opened.values_alone_changed_by(SceneState(str(floor))) is None


@pytest.mark.parametrize("composed_by", ["references", "inherits"])
def test_a_wire_dimming_a_light_another_composes_dims_both(tmp_path: Path, composed_by: str):
    lamps = tmp_path / "lamps.usda"
    lamps.write_text(
        FLOOR + f'def SphereLight "One" {{\n float inputs:intensity = 1\n}}\ndef "Two" ({composed_by} = </One>) {{\n}}\n'
        'def SphereLight "Alone" {\n}\n'
    )

    def dimming(lamp: str, intensity: float) -> SceneState:
        part = AddedObject("Lamp", str(lamps), None, part=lamp, drives=(("", "inputs:intensity", intensity),))
        return SceneState(str(lamps), added=(part,))

    in_place = {}
    for lamp in ("/One", "/Alone"):
        opened = OpenedStage(SceneState(str(lamps)))
        opened.follow(dimming(lamp, 1.0))
        drawn = opened.stage.drawing_textures()
        values = opened.values_alone_changed_by(dimming(lamp, 5.0))
        assert values == [(lamp, "inputs:intensity")]
        opened.follow(dimming(lamp, 5.0))
        in_place[lamp] = opened.stage.drawing_textures_with_moved_prims(drawn, values)

    assert in_place["/One"] is None, "the other shines by its value too"
    assert in_place["/Alone"].records == opened.stage.drawing_textures().records


def test_a_dome_that_changes_is_laid_out_again(tmp_path: Path):
    floor = tmp_path / "floor.usda"
    floor.write_text(FLOOR)
    opened = OpenedStage(SceneState(str(floor)))
    opened.follow(SceneState(str(floor), lights=(AddedLight("Sky", "dome"),)))
    drawn = opened.stage.drawing_textures()
    state = SceneState(str(floor), lights=(AddedLight("Sky", "dome", intensity=2.0),))
    values = opened.values_alone_changed_by(state)
    opened.follow(state)

    assert opened.stage.drawing_textures_with_moved_prims(drawn, values) is None


def test_the_editor_view_reports_each_light_where_the_open_stage_places_it(tmp_path: Path):
    floor = tmp_path / "floor.usda"
    floor.write_text(FLOOR)
    turned = (0.0, 0.0, 1.0, 4.0, 0.0, 1.0, 0.0, 5.0, -1.0, 0.0, 0.0, 6.0, 0.0, 0.0, 0.0, 1.0)
    editor = EditorViewInputs()
    editor.camera.value = a_camera_at((0.0, 3.0, 3.0), (0.0, 0.0, 0.0))
    each_frame, ctx, states, _, _ = a_scene_render(editor=editor)

    def lights_seen(*lights: AddedLight) -> "dict[str, tuple[Any, ...]]":
        states.waiting.append(SceneState(str(floor), lights=lights))
        each_frame(ctx)
        reported = ctx.contents_reports[-1][0]["properties"]["lights"]
        return {light["path"].rsplit("/", 1)[-1]: (light["kind"], light["pivot"], light["axes"][2]) for light in reported}

    lights = AddedLight("Key", "spot", turned), AddedLight("Sun", "distant")
    seen = lights_seen(*lights)
    assert seen["Key"][:2] == ("spot", [4.0, 5.0, 6.0]) and seen["Key"][2] == pytest.approx((1.0, 0.0, 0.0))
    assert seen["Sun"] == ("distant", [0.0, 0.0, 0.0], [0.0, 0.0, 1.0]), "with no place it faces -Z from the origin"
    assert list(lights_seen(lights[1])) == ["Sun"], "one taken away is reported no longer"


def test_the_editor_view_reports_no_light_an_edit_hides(tmp_path: Path):
    lamps = tmp_path / "lamps.usda"
    lamp = '{\n float inputs:intensity = 2\n uniform token[] xformOpOrder = []\n}\n'
    lamps.write_text(FLOOR + f'def SphereLight "One" {lamp}def SphereLight "Two" {lamp}')
    editor = EditorViewInputs()
    editor.camera.value = a_camera_at((0.0, 3.0, 3.0), (0.0, 0.0, 0.0))
    each_frame, ctx, states, _, _ = a_scene_render(editor=editor)
    seen = []
    for overrides in ("", '#usda 1.0\nover "Two" {\n token visibility = "invisible"\n}\n', ""):
        states.waiting.append(SceneState(str(lamps), overrides))
        each_frame(ctx)
        reported = ctx.contents_reports[-1][0]["properties"]["lights"]
        seen.append([light["path"] for light in reported])

    assert seen == [["/One", "/Two"], ["/One"], ["/One", "/Two"]]


def test_a_color_is_read_as_srgb():
    assert linear_light_of(Color(0.0, 0.04, 1.0)) == pytest.approx((0.0, 0.04 / 12.92, 1.0))
