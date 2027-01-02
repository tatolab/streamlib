# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Scene or Model node plays its file's own animation on the project's clock, and a Scene
Render draws the file where the node has it."""

from __future__ import annotations

from dataclasses import replace
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import pytest

from scene_render_stand_ins import a_scene_render, kernel_labeled
from tatolab.scene import Model, file_animation
from tatolab.scene.file_animation import FileAnimation
from tatolab.scene.scene_render_opened_stage import OpenedStage
from tatolab.scene.scene_state import AddedObject, SceneState
from tatolab.sdk import Asset
from test_model_node import ArrivingScenes, NamedProjectContext
from test_scene_node import (
    ROOM_ASSET, ProjectContext, RecordingOutputPin, ValueInput, a_scene_node, the_animation_pins,
)

SHAPE = Asset("2f7d1c64-83ab-4c19-9d52-7e60b1a4c8f3")

#: A tile that slides from 0 to 20 along X in two seconds, from its file's first second.
A_SLIDING_TILE = """#usda 1.0
(
    defaultPrim = "World"
    timeCodesPerSecond = 10
    startTimeCode = 10
    endTimeCode = 30
)
def Xform "World"
{
    def Xform "Slider"
    {
        double3 xformOp:translate.timeSamples = { 10: (0, 0, 0), 30: (20, 0, 0) }
        uniform token[] xformOpOrder = ["xformOp:translate"]
        def Mesh "Tile"
        {
            int[] faceVertexCounts = [3]
            int[] faceVertexIndices = [0, 1, 2]
            point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
        }
    }
}
"""


THERE = (1.0, 0.0, 0.0, 3.0, 0.0, 1.0, 0.0, 4.0, 0.0, 0.0, 1.0, 5.0, 0.0, 0.0, 0.0, 1.0)


@pytest.fixture
def tile(tmp_path: Path) -> Path:
    file = tmp_path / "tile.usda"
    file.write_text(A_SLIDING_TILE)
    return file


def look(each_look: Any, ctx: ProjectContext, seconds: float) -> None:
    ctx.time = round(seconds * 1_000_000_000)
    each_look(ctx)


def test_a_scene_plays_its_file_on_the_project_s_clock_and_stays_where_it_is_while_paused(tile: Path):
    ctx, stage, pins = ProjectContext({ROOM_ASSET.asset: tile}), RecordingOutputPin(), the_animation_pins()
    each_frame, *_ = a_scene_node(ROOM_ASSET, stage=stage, **pins)

    look(each_frame, ctx, 100.0)
    assert stage.writes[-1].animated_at is None, "at rest until it plays"
    assert (pins["animation_time"].writes, pins["animation_length"].writes) == ([0.0], [2.0])

    pins["play"].value = True
    for at, seconds in ((100.5, 1.0), (101.0, 1.5), (102.25, 2.75), (102.75, 1.25)):
        look(each_frame, ctx, at)
        assert stage.writes[-1].animated_at == seconds, "from its start, on the file's time line, over again at its end"
    assert pins["animation_time"].writes[-1] == 0.25

    pins["play"].value = False
    look(each_frame, ctx, 110.0)
    pins["play"].value = True
    pins["speed"].value = -0.5
    look(each_frame, ctx, 110.25)
    assert stage.writes[-1].animated_at == 1.125, "it goes on from where it stood, backward at half speed"
    assert SceneState.from_bytes(stage.writes[-1].to_bytes()) == stage.writes[-1]


def test_a_time_given_drives_the_animation_in_place_of_the_clock():
    animation = FileAnimation()
    animation.of((3.0, 5.0))
    assert animation.look(0, False, 1.0, False, 0.5) == 3.5
    assert animation.look(0, True, 1.0, False, 7.0) == 5.0, "held at its end where it does not loop"
    assert animation.look(0, True, 1.0, True, 5.0) == 4.0, "round again where it does"
    assert animation.look(500_000_000, True, 1.0, True, None) == 4.5, "going on from there once it is let go"
    animation.of(None)
    assert animation.look(0, True, 1.0, True, 1.0) is None and animation.length == 0.0


def test_how_far_in_it_is_goes_into_a_recording_and_given_again_draws_the_file_there_again(
    tile: Path, monkeypatch: pytest.MonkeyPatch
):
    recorded: "list[tuple[str, float]]" = []
    monkeypatch.setattr(file_animation.performance, "report_value", lambda name, value: recorded.append((name, value)))
    ctx, stage, pins = ProjectContext({ROOM_ASSET.asset: tile}), RecordingOutputPin(), the_animation_pins()
    each_frame, *_ = a_scene_node(ROOM_ASSET, stage=stage, **pins)
    look(each_frame, ctx, 100.0)
    assert recorded == [], "at rest"

    pins["play"].value = True
    look(each_frame, ctx, 100.0)
    look(each_frame, ctx, 101.25)
    (_, (name, seconds)), shown = recorded, stage.writes[-1]
    assert (name, seconds, shown.animated_at) == ("animation time", 1.25, 2.25), "the file starts at its first second"

    pins["play"].value = False
    pins["time"].value = 0.0
    look(each_frame, ctx, 102.0)
    assert stage.writes[-1] != shown
    pins["time"].value = seconds
    look(each_frame, ctx, 103.0)
    assert stage.writes[-1] == shown


def test_where_it_is_and_its_length_are_sent_again_while_neither_changes_so_a_late_reader_has_them(
    tile: Path, monkeypatch: pytest.MonkeyPatch
):
    now = [50.0]
    monkeypatch.setattr(file_animation, "time", SimpleNamespace(monotonic=lambda: now[0]))
    ctx, pins = ProjectContext({ROOM_ASSET.asset: tile}), the_animation_pins()
    each_frame, *_ = a_scene_node(ROOM_ASSET, stage=RecordingOutputPin(), **pins)

    look(each_frame, ctx, 100.0)
    now[0] += 0.4
    look(each_frame, ctx, 100.0)
    assert pins["animation_length"].writes == [2.0]
    now[0] += 0.1
    look(each_frame, ctx, 100.0)
    assert (pins["animation_time"].writes, pins["animation_length"].writes) == ([0.0, 0.0], [2.0, 2.0]), "project time held"


def test_a_model_plays_its_shape_s_own_animation(tile: Path):
    pins = the_animation_pins(time=ValueInput(1.0))
    ctx, stage = NamedProjectContext({SHAPE.asset: tile}, "Slider"), RecordingOutputPin()
    each_look: Any = Model.__wrapped__(
        scene=ArrivingScenes(None), shape=ValueInput(SHAPE), part=ValueInput(""), place_at=ValueInput(None),
        material=ValueInput(None), visible=ValueInput(True), joints=ValueInput(()), blend_shapes=ValueInput(()),
        stage=stage, **pins,
    )
    each_look(ctx)
    (added,) = SceneState.from_bytes(stage.writes[-1].to_bytes()).added
    assert added.animated_at == 2.0 and pins["animation_length"].writes == [2.0]


def slid_to(opened: OpenedStage, prim: str) -> float:
    return opened.stage.world_transform_at(prim, 0.0)[3]


def test_a_scene_render_follows_each_file_where_it_is_and_reads_no_file_again(tile: Path):
    scene = SceneState(
        str(tile), added=(AddedObject("Second", str(tile), None, animated_at=1.0),), animated_at=2.0
    )
    opened = OpenedStage(scene)
    opened.follow(scene)
    under = opened.prims_of_the_nodes[0]["path"]
    assert slid_to(opened, "/World/Slider") == 10.0
    assert slid_to(opened, f"{under}/Slider") == 0.0

    later = replace(scene, animated_at=2.5, added=(replace(scene.added[0], animated_at=1.5),))
    assert opened.values_alone_changed_by(later) == [
        (f"{under}/Slider", "xformOp:translate"), ("/World/Slider", "xformOp:translate")
    ]
    opened.follow(later)
    assert slid_to(opened, "/World/Slider") == 15.0
    assert slid_to(opened, f"{under}/Slider") == 5.0

    at_rest = replace(later, animated_at=None)
    assert opened.values_alone_changed_by(at_rest) is None
    opened.follow(at_rest)
    assert slid_to(opened, f"{under}/Slider") == 5.0, "one stopping leaves the other playing"
    edited = replace(at_rest, animated_at=2.0, overrides='#usda 1.0\nover "World" { over "Slider" { double3 xformOp:translate = (0, 7, 0) } }')
    opened.follow(edited)
    assert slid_to(opened, "/World/Slider") == 0.0, "an edit of what it moves holds over the animation"


def test_what_an_animation_only_moves_is_placed_again_without_laying_the_scene_out(tile: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    scene = SceneState(str(tile), animated_at=1.0)
    states.waiting.append(scene)
    each_frame(ctx)
    vertices = kernel_labeled(ctx, "scene-render-color").draws[-1]["vertex_buffers"][0]
    writes = vertices.writes

    states.waiting.append(replace(scene, animated_at=1.5))
    each_frame(ctx)

    drawn = kernel_labeled(ctx, "scene-render-color").draws[-1]
    assert drawn["vertex_buffers"][0] is vertices and vertices.writes == writes


@pytest.mark.parametrize("starts_placed", [False, True])
@pytest.mark.parametrize("moved_by", ["translation", "matrix"])
def test_a_part_only_placed_comes_and_goes_without_laying_out_the_scene_that_plays_around_it(
    tile: Path, starts_placed: bool, moved_by: str
):
    if moved_by == "matrix":
        tile.write_text(tile.read_text().replace(
            "double3 xformOp:translate.timeSamples = { 10: (0, 0, 0), 30: (20, 0, 0) }",
            "matrix4d xformOp:transform.timeSamples = {"
            " 10: ((1, 0, 0, 0), (0, 1, 0, 0), (0, 0, 1, 0), (0, 0, 0, 1)),"
            " 30: ((1, 0, 0, 0), (0, 1, 0, 0), (0, 0, 1, 0), (20, 0, 0, 1)) }",
        ).replace('["xformOp:translate"]', '["xformOp:transform"]'))
    film = SceneState(str(tile), animated_at=2.0)
    part = AddedObject("World", "", THERE, None, "/World/Slider")

    def at(seconds: float, placed: bool) -> SceneState:
        return replace(film, animated_at=seconds, added=(part,) if placed else ())

    opened = OpenedStage(at(2.0, starts_placed))
    opened.follow(at(2.0, starts_placed))
    drawing = opened.stage.drawing_textures()
    for seconds, placed in ((2.25, not starts_placed), (2.5, starts_placed), (2.75, not starts_placed), (2.875, not starts_placed)):
        state = at(seconds, placed)
        changed = opened.values_alone_changed_by(state)
        assert changed is not None
        opened.follow(state)
        assert slid_to(opened, "/World/Slider") == (3.0 if placed else (seconds - 1.0) * 10.0)
        again = opened.stage.drawing_textures_with_moved_prims(drawing, changed)
        assert again is not None, "nothing is laid out again"
        anew = OpenedStage(state)
        anew.follow(state)
        assert bytes(again.records) == bytes(anew.stage.drawing_textures().records)
        drawing = again



def test_of_two_nodes_that_place_one_part_the_later_does_in_the_picture_too(tile: Path):
    def placed(x: float) -> AddedObject:
        return AddedObject(f"World {x}", "", (*THERE[:3], x, *THERE[4:]), None, "/World/Slider")

    first, second = placed(1.0), replace(placed(2.0), visible=True)
    scene = SceneState(str(tile), added=(first, second))
    opened = OpenedStage(scene)
    opened.follow(scene)
    swapped = replace(scene, added=(second, first))

    assert opened.values_alone_changed_by(swapped) is None
