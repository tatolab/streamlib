# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A prim a wire only moves is placed again from the drawing drawn last: Scene Render lays the
stage out once and declares its frame program once, however many frames move it, and so is one an
edit in the override layer only moves. A move of a prim holding anything but meshes, and any other
change, lays the stage out again."""

from __future__ import annotations

import contextlib
from dataclasses import replace
from pathlib import Path
from typing import Any

import numpy
import pytest

import tatolab.scene.scene_render_opened_stage
from scene_render_frame_program_stand_in import FrameDroppedStandIn
from scene_render_stand_ins import (
    THE_FLOOR_RAISED,
    THE_FLOOR_RAISED_AND_PAINTED,
    ValueInput,
    a_scene_render,
    driving,
    the_room,
    uploaded,
)
from test_scene_render_float_textures import a_png_texel_of
from test_scene_render_traced_shadows import PLACED as PLACED_BY_THE_RAYS
from test_scene_render_traced_shadows import a_room, placements
from tatolab.scene import SceneState, _native, scene_render_surfaces
from tatolab.scene.scene_render_opened_stage import OpenedStage
from tatolab.scene.scene_render_traced_scene import Casters
from tatolab.scene.scene_render_uploaded_drawing import UploadedDrawing
from tatolab.scene.scene_state import AddedCamera, AddedObject

#: The name Scene Render keeps its frame program under.
PROGRAM = "scene render"

A_LAMP_ON_A_STAND_USDA = """#usda 1.0
(
    upAxis = "Y"
)

def Xform "World"
{
    def Mesh "Floor"
    {
        int[] faceVertexCounts = [4]
        int[] faceVertexIndices = [0, 1, 2, 3]
        point3f[] points = [(-1, 0, -1), (1, 0, -1), (1, 0, 1), (-1, 0, 1)]
    }

    def Xform "Stand"
    {
        double3 xformOp:translate = (0, 0, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]

        def Mesh "Pole"
        {
            int[] faceVertexCounts = [3]
            int[] faceVertexIndices = [0, 1, 2]
            point3f[] points = [(0, 0, 0), (0.1, 0, 0), (0, 1, 0)]
        }

        def SphereLight "Lamp"
        {
            float inputs:intensity = 10
        }
    }
}
"""

A_WALKER_USDA = """#usda 1.0
(
    timeCodesPerSecond = 1
    upAxis = "Y"
)

def SkelRoot "Walker"
{
    double3 xformOp:translate.timeSamples = { 0: (0, 0, 0), 4: (0, 0, 8) }
    uniform token[] xformOpOrder = ["xformOp:translate"]

    def Skeleton "Skeleton"
    {
        rel skel:animationSource = </Walker/Walk>
        uniform token[] joints = ["Hip", "Hip/Knee"]
        uniform matrix4d[] bindTransforms = [( (1, 0, 0, 0), (0, 1, 0, 0), (0, 0, 1, 0), (0, 2, 0, 1) ), ( (1, 0, 0, 0), (0, 1, 0, 0), (0, 0, 1, 0), (0, 1, 0, 1) )]
    }

    def SkelAnimation "Walk"
    {
        uniform token[] joints = ["Hip", "Hip/Knee"]
        float3[] translations = [(0, 2, 0), (0, -1, 0)]
        quatf[] rotations.timeSamples = { 0: [(1, 0, 0, 0), (1, 0, 0, 0)], 4: [(1, 0, 0, 0), (0, 1, 0, 0)] }
        half3[] scales = [(1, 1, 1), (1, 1, 1)]
    }

    def Mesh "Leg"
    {
        rel skel:skeleton = </Walker/Skeleton>
        int[] primvars:skel:jointIndices = [0, 1, 1] (
            elementSize = 1
            interpolation = "vertex"
        )
        float[] primvars:skel:jointWeights = [1, 1, 1] (
            elementSize = 1
            interpolation = "vertex"
        )
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
        point3f[] points = [(0, 2, 0), (0, 1, 0), (0, 0, 1)]
    }
}

def SphereLight "Lamp"
{
    float inputs:intensity = 10
    double3 xformOp:translate = (0, 5, 0)
    uniform token[] xformOpOrder = ["xformOp:translate"]
}
"""


class CountedStage:
    """A stage that counts the drawings it lays out whole and those it places from the last."""

    def __init__(self, stage: Any) -> None:
        self.stage = stage
        self.laid_out = 0
        self.placed_again = 0
        #: The drawing last made.
        self.drawn: Any = None

    def __getattr__(self, name: str) -> Any:
        return getattr(self.stage, name)

    def drawing_textures(self, *told_apart: Any) -> Any:
        self.laid_out += 1
        self.drawn = self.stage.drawing_textures(*told_apart)
        return self.drawn

    def drawing_textures_with_moved_prims(self, earlier: Any, driven: "list[tuple[str, str]]") -> Any:
        textures = self.stage.drawing_textures_with_moved_prims(earlier, driven)
        self.placed_again += textures is not None
        self.drawn = textures or self.drawn
        return textures


@pytest.fixture
def counted(monkeypatch: pytest.MonkeyPatch) -> "list[CountedStage]":
    """Every stage Scene Render opens, counted."""
    stages: "list[CountedStage]" = []
    original = OpenedStage.__init__

    def counting(self: Any, state: SceneState) -> None:
        original(self, state)
        self.stage = CountedStage(self.stage)
        stages.append(self.stage)

    monkeypatch.setattr(tatolab.scene.scene_render_opened_stage.OpenedStage, "__init__", counting)
    return stages


def the_floor_at(room: str, height: float) -> SceneState:
    """The raised floor, placed by a Model node `height` along each axis."""
    placement = (1.0, 0.0, 0.0, height, 0.0, 1.0, 0.0, height, 0.0, 0.0, 1.0, height, 0.0, 0.0, 0.0, 1.0)
    return SceneState(room, THE_FLOOR_RAISED, driving("/World/Floor", placement=placement))


def declarations(ctx: Any) -> int:
    return len(ctx.gpu_limited_access.frame_programs[PROGRAM].declarations)


def test_a_prim_a_wire_moves_each_frame_is_placed_again_without_laying_out_or_declaring_again(
    tmp_path: Path, counted: "list[CountedStage]"
):
    each_frame, ctx, states, render, _ = a_scene_render()
    room = str(the_room(tmp_path))
    heights = [0.5, 1.0, 1.5, 2.0, 2.5, 3.0]
    for height in heights:
        states.waiting.append(the_floor_at(room, height))
        each_frame(ctx)

    (stage,) = counted
    assert (stage.laid_out, stage.placed_again) == (1, len(heights) - 1)
    assert declarations(ctx) == 1, "the program's epoch stays where the first frame declared it"
    assert ctx.gpu_limited_access.frame_programs[PROGRAM].ticks == len(heights)
    assert len(render.writes) == len(heights)
    records = uploaded(ctx, "rgba32_float", _native.DrawingTextures.DATA_TEXTURE_WIDTH)[0]
    # The records texture's fourth texel is the floor's translation row.
    assert records.pixels[0, 3].tolist() == [3.0, 3.0, 3.0, 1.0]


def test_a_character_walking_a_loop_is_posed_without_laying_out_or_declaring_again(
    tmp_path: Path, counted: "list[CountedStage]"
):
    each_frame, ctx, states, render, _ = a_scene_render()
    walker = tmp_path / "walker.usda"
    walker.write_text(A_WALKER_USDA)
    seconds = [0.0, 1.0, 2.0, 3.0, 4.0, 0.0, 1.0]
    held = []
    for at in seconds:
        states.waiting.append(SceneState(str(walker), "", animated_at=at))
        each_frame(ctx)
        records = uploaded(ctx, "rgba32_float", _native.DrawingTextures.DATA_TEXTURE_WIDTH)[0]
        held.append(records.pixels.copy())

    (stage,) = counted
    assert (stage.laid_out, stage.placed_again) == (1, len(seconds) - 1)
    assert declarations(ctx) == 1
    assert len(render.writes) == len(seconds)
    assert [where[0, 3, 2] for where in held] == [2.0 * at for at in seconds], "where the skeleton stands"
    # The record's eleventh texel says where the joints are, three texels each.
    first_joint = int(held[0][0, 10, 2])
    knees = [where[0, first_joint + 3 : first_joint + 6].tolist() for where in held]
    assert all(one != other for one, other in zip(knees, knees[1:]))
    assert knees[:2] == knees[5:], "the loop begins again"


def test_a_move_reads_no_surface_of_the_drawing_again(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    read: "list[None]" = []
    named = scene_render_surfaces.names_of_materials
    monkeypatch.setattr(
        scene_render_surfaces, "names_of_materials", lambda paths: read.append(None) or named(paths)
    )
    each_frame, ctx, states, _, _ = a_scene_render()
    room = str(the_room(tmp_path))
    for height in (0.5, 1.0, 1.5):
        states.waiting.append(the_floor_at(room, height))
        each_frame(ctx)

    assert len(read) == 1, "a move changes no material, so its passes stay as they were made"

    states.waiting.append(replace(the_floor_at(room, 1.5), overrides=THE_FLOOR_RAISED_AND_PAINTED))
    each_frame(ctx)

    assert len(read) == 2, "the stage laid out again may hold others"


def test_a_move_whose_fill_is_dropped_at_the_frames_in_flight_budget_is_drawn_by_the_next_frame(tmp_path: Path):
    each_frame, ctx, states, render, _ = a_scene_render()
    room = str(the_room(tmp_path))
    states.waiting.append(the_floor_at(room, 0.5))
    each_frame(ctx)
    states.waiting.append(the_floor_at(room, 1.0))
    ctx.gpu_limited_access.refusing = "fill past the budget"
    with pytest.raises(FrameDroppedStandIn):
        each_frame(ctx)

    each_frame(ctx)

    records = uploaded(ctx, "rgba32_float", _native.DrawingTextures.DATA_TEXTURE_WIDTH)[0]
    # The records texture's fourth texel is the floor's translation row.
    assert records.pixels[0, 3].tolist() == [1.0, 1.0, 1.0, 1.0], "the move dropped is taken up again"
    assert len(render.writes) == 2


def test_a_light_changed_in_a_dropped_frame_writes_no_corners_again(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    each_frame, ctx, states, _, _ = a_scene_render()
    stand = tmp_path / "stand.usda"
    stand.write_text(A_LAMP_ON_A_STAND_USDA)

    def lit_by(intensity: float) -> SceneState:
        over = f'over "World" {{ over "Stand" {{ over "Lamp" {{ float inputs:intensity = {intensity} }} }} }}'
        return SceneState(str(stand), f"#usda 1.0\n{over}\n")

    states.waiting.append(lit_by(1.0))
    each_frame(ctx)
    (vertices,) = [buffer for buffer in ctx.gpu_limited_access.buffers if buffer.usage == ["vertex"]][:1]
    written: "list[int]" = []
    monkeypatch.setattr(vertices, "write", lambda data, offset=0: written.append(len(data)))
    states.waiting.append(lit_by(2.0))
    ctx.gpu_limited_access.refusing = "fill past the budget"
    with pytest.raises(FrameDroppedStandIn):
        each_frame(ctx)

    each_frame(ctx)

    assert written == [], "a scene has millions of corners, which a light changes none of"


def test_a_move_of_a_prim_holding_a_light_places_it_in_the_drawing_before(tmp_path: Path, counted: "list[CountedStage]"):
    each_frame, ctx, states, render, _ = a_scene_render()
    stand = tmp_path / "stand.usda"
    stand.write_text(A_LAMP_ON_A_STAND_USDA)
    for height in (0.5, 1.0, 1.5):
        states.waiting.append(SceneState(str(stand), "", driving("/World/Stand", ("xformOp:translate", height))))
        each_frame(ctx)

    (stage,) = counted
    assert (stage.laid_out, stage.placed_again) == (1, 2)
    assert len(render.writes) == 3


def saying_of_the_block(said: str) -> str:
    return f'#usda 1.0\nover "World" {{\n over "Block" {{\n {said}\n }}\n}}\n'


def test_a_mesh_an_edit_hides_and_shows_lays_nothing_out_again_and_leaves_the_rays(
    tmp_path: Path, counted: "list[CountedStage]"
):
    each_frame, ctx, states, render, _ = a_scene_render(reflections=ValueInput(False), traces_rays=True)
    room = str(a_room(tmp_path))
    for said in ("", 'token visibility = "invisible"', 'token visibility = "inherited"', ""):
        states.waiting.append(SceneState(room, saying_of_the_block(said)))
        each_frame(ctx)

    (stage,) = counted
    assert (stage.laid_out, stage.placed_again) == (1, 3)
    assert len(render.writes) == 4
    traced = [placed["mesh"].tolist() for placed in placements(ctx)]
    assert traced == [[0, 1], [0], [0, 1]], "built once, and the last edit changes nothing"


@pytest.mark.parametrize("refusal", [RuntimeError("no room"), FrameDroppedStandIn("past the budget")])
def test_a_mesh_shown_by_an_edit_whose_upload_was_refused_is_shown_by_the_next(
    refusal: BaseException, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    each_frame, ctx, states, _, _ = a_scene_render(reflections=ValueInput(False), traces_rays=True)
    room = str(a_room(tmp_path))
    states.waiting.append(SceneState(room, saying_of_the_block('token visibility = "invisible"')))
    each_frame(ctx)
    assert placements(ctx)[-1]["mesh"].tolist() == [0]
    upload, refusals = UploadedDrawing.upload, [refusal]

    def refusing_once(self: UploadedDrawing, gpu: Any, textures: Any) -> Any:
        if refusals:
            raise refusals.pop()
        return upload(self, gpu, textures)

    monkeypatch.setattr(UploadedDrawing, "upload", refusing_once)
    states.waiting.append(SceneState(room, saying_of_the_block("")))
    with contextlib.suppress(FrameDroppedStandIn):
        each_frame(ctx)
    states.waiting.append(SceneState(room, saying_of_the_block('token visibility = "inherited"')))
    each_frame(ctx)

    newest = ctx.gpu_limited_access.traced_scenes[-1].placements[-1]
    assert numpy.frombuffer(newest, dtype=PLACED_BY_THE_RAYS)["mesh"].tolist() == [0, 1]


def test_a_hidden_mesh_with_holes_keeps_no_other_from_being_traced(tmp_path: Path):
    (tmp_path / "holes.png").write_bytes(a_png_texel_of((255, 255, 255, 0)))
    with_holes = """
        float inputs:opacityThreshold = 0.5
        float inputs:opacity.connect = </World/Looks/Holes.outputs:a>
        token outputs:surface
    }
    def Shader "Holes"
    {
        uniform token info:id = "UsdUVTexture"
        asset inputs:file = @./holes.png@
        float outputs:a
    }"""
    room = a_room(tmp_path)
    opaque = "            float inputs:opacity = 1.0\n            token outputs:surface\n        }"
    assert opaque in room.read_text()
    room.write_text(room.read_text().replace(opaque, with_holes))
    opened = OpenedStage(SceneState(str(room), ""))
    laid_out = opened.stage.drawing_textures([])
    assert not Casters(laid_out).are_every_mesh

    hidden = SceneState(str(room), saying_of_the_block('token visibility = "invisible"'))
    changed = opened.values_alone_changed_by(hidden)
    opened.follow(hidden)
    in_place = opened.stage.drawing_textures_with_moved_prims(laid_out, changed)

    assert Casters(in_place).are_every_mesh
    assert Casters(OpenedStage(hidden).stage.drawing_textures([])).are_every_mesh


def test_a_wire_changing_a_value_other_than_a_transform_lays_the_stage_out_again(
    tmp_path: Path, counted: "list[CountedStage]"
):
    each_frame, ctx, states, render, _ = a_scene_render()
    room = str(the_room(tmp_path))
    for opacity in (0.25, 0.5, 0.75):
        states.waiting.append(SceneState(room, "", driving("/World/Floor", ("primvars:displayOpacity", opacity))))
        each_frame(ctx)

    (stage,) = counted
    assert (stage.laid_out, stage.placed_again) == (3, 0)
    assert len(render.writes) == 3


def test_an_override_layer_changing_more_than_places_lays_the_stage_out_again(tmp_path: Path, counted: "list[CountedStage]"):
    each_frame, ctx, states, render, _ = a_scene_render()
    room = str(the_room(tmp_path))
    states.waiting.append(the_floor_at(room, 1.0))
    each_frame(ctx)
    states.waiting.append(the_floor_at(room, 2.0))
    each_frame(ctx)
    states.waiting.append(replace(the_floor_at(room, 2.0), overrides=THE_FLOOR_RAISED_AND_PAINTED))
    each_frame(ctx)

    (stage,) = counted
    assert (stage.laid_out, stage.placed_again) == (2, 1)
    assert len(render.writes) == 3


def test_an_override_layer_that_only_moves_prims_is_drawn_without_laying_the_stage_out_again(
    tmp_path: Path, counted: "list[CountedStage]"
):
    each_frame, ctx, states, render, _ = a_scene_render()
    room = str(the_room(tmp_path))
    written_otherwise = THE_FLOOR_RAISED.replace("(0, 2, 0)", "(0.0, 2.0, 0.0)")
    records: "list[bytes]" = []
    for overrides in ("", THE_FLOOR_RAISED, written_otherwise, ""):
        states.waiting.append(SceneState(room, overrides))
        each_frame(ctx)
        records.append(bytes(counted[0].drawn.records))

    (stage,) = counted
    assert (stage.laid_out, stage.placed_again) == (1, 3)
    assert len(render.writes) == 4
    resting, raised, still_raised, back = records
    assert raised == still_raised != resting == back


PLACED = (1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0)
THE_FLOOR_DRIVEN = driving("/World/Floor", ("xformOp:translate", 1.0), ("glow", 0.0), placement=PLACED)


def an_opened_room(tmp_path: Path) -> OpenedStage:
    room = SceneState(str(the_room(tmp_path)), THE_FLOOR_RAISED, THE_FLOOR_DRIVEN)
    opened = OpenedStage(room)
    opened.follow(room)
    return opened


def test_a_state_moving_objects_and_changing_driven_values_alone_names_each_it_changes(tmp_path: Path):
    opened = an_opened_room(tmp_path)

    def changed(added: "tuple[AddedObject, ...]") -> "list[tuple[str, str]] | None":
        return opened.values_alone_changed_by(replace(opened.state, added=added))

    assert changed(THE_FLOOR_DRIVEN) == []
    assert changed(driving("/World/Floor", ("xformOp:translate", 2.0), ("glow", 0.0), placement=PLACED)) == [
        ("/World/Floor", "xformOp:translate")
    ]
    assert opened.values_alone_changed_by(replace(opened.state, overrides="")) == [
        ("/World/Floor", "xformOp:translate"), ("/World/Floor", "xformOpOrder")
    ]
    moved = (2.0, *PLACED[1:])
    assert changed(driving("/World/Floor", ("xformOp:translate", 1.0), ("glow", 0.0), placement=moved)) == [
        ("/World/Floor", "xformOp:transform")
    ]


@pytest.mark.parametrize(
    "changed",
    [
        pytest.param(dict(overrides=THE_FLOOR_RAISED_AND_PAINTED), id="an override layer painting a mesh"),
        pytest.param(
            dict(added=driving("/World/Floor", ("xformOp:translate", 1.0), placement=PLACED)),
            id="an attribute driven no more",
        ),
        pytest.param(
            dict(added=driving("/World/Floor", ("xformOp:translate", 1.0), ("glow", 0.0))), id="an object let go of"
        ),
        pytest.param(dict(added=(replace(THE_FLOOR_DRIVEN[0], visible=False),)), id="an object hidden"),
        pytest.param(dict(added=(*THE_FLOOR_DRIVEN, AddedObject("Chair", "chair.usda", None))), id="an object added"),
    ],
)
def test_a_state_changing_anything_but_places_and_driven_values_names_none(tmp_path: Path, changed: "dict[str, Any]"):
    opened = an_opened_room(tmp_path)

    assert opened.values_alone_changed_by(replace(opened.state, **changed)) is None


A_CAR_AND_ITS_COPY_USDA = """#usda 1.0
def Xform "World"
{
    def Xform "Car"
    {
        def Mesh "Body"
        {
            int[] faceVertexCounts = [3]
            int[] faceVertexIndices = [0, 1, 2]
            point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
        }
    }
    def Xform "Copy" (references = </World/Car>) {}
}
"""


def test_a_part_placed_that_another_object_is_a_copy_of_lays_the_stage_out_again(tmp_path: Path):
    street = tmp_path / "street.usda"
    street.write_text(A_CAR_AND_ITS_COPY_USDA)
    unplaced = SceneState(str(street))
    opened = OpenedStage(unplaced)
    opened.follow(unplaced)

    def placing(part: str) -> SceneState:
        return replace(unplaced, added=(AddedObject("World", "", PLACED, None, part),))

    assert opened.values_alone_changed_by(placing("/World/Car")) is None
    assert opened.values_alone_changed_by(placing("/World/Copy")) == [
        ("/World/Copy", "xformOp:transform"), ("/World/Copy", "xformOpOrder")
    ]


def test_what_nodes_place_moves_picture_after_picture_as_a_stage_opened_there_has_it(tmp_path: Path):
    room, chair = the_room(tmp_path), tmp_path / "chair.usda"
    chair.write_text(A_CAR_AND_ITS_COPY_USDA.replace("1.0", '1.0\n(defaultPrim = "World")', 1))

    def placed(*heights: float) -> SceneState:
        at = [(*PLACED[:12], 0.0, height, 0.0, 1.0) for height in heights]
        return SceneState(
            str(room),
            added=(AddedObject("World", "", at[0], None, "/World/Floor"), AddedObject("Chair", str(chair), at[1])),
            cameras=(AddedCamera("Chase", at[2]),),
        )

    opened = OpenedStage(placed(0.0, 0.0, 0.0))
    opened.follow(placed(0.0, 0.0, 0.0))
    drawn = opened.stage.drawing_textures([])
    # Each of them moves alone, all together, and none.
    for heights in [(1, 0, 0), (1, 2, 0), (1, 2, 3), (4, 5, 6), (4, 5, 6), (0, 5, 6)]:
        state = placed(*map(float, heights))
        changed = opened.values_alone_changed_by(state)
        assert changed is not None
        opened.follow(state)
        drawn = opened.stage.drawing_textures_with_moved_prims(drawn, changed)
        assert drawn is not None
        afresh = OpenedStage(state)
        afresh.follow(state)
        as_it_is = afresh.stage.drawing_textures([])
        assert bytes(drawn.records) == bytes(as_it_is.records)
        through = {"camera": "/AddedCameras/Chase"}
        assert drawn.view(320, 180, **through) == as_it_is.view(320, 180, **through)
