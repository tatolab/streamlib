# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A prim a wire only moves is placed again from the drawing drawn last: Scene Render lays the
stage out once and declares its frame program once, however many frames move it. A move of a
prim holding anything but meshes, and any other change, lays the stage out again."""

from __future__ import annotations

from pathlib import Path
from typing import Any

import pytest

import tatolab.scene.scene_render_opened_stage
from scene_render_frame_program_stand_in import FrameDroppedStandIn
from scene_render_stand_ins import THE_FLOOR_RAISED, a_scene_render, the_room, uploaded
from tatolab.scene import SceneState, _native
from tatolab.scene.scene_render_opened_stage import OpenedStage
from tatolab.scene.scene_state import AddedObject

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


class CountedStage:
    """A stage that counts the drawings it lays out whole and those it places from the last."""

    def __init__(self, stage: Any) -> None:
        self.stage = stage
        self.laid_out = 0
        self.placed_again = 0

    def __getattr__(self, name: str) -> Any:
        return getattr(self.stage, name)

    def drawing_textures(self) -> Any:
        self.laid_out += 1
        return self.stage.drawing_textures()

    def drawing_textures_with_moved_prims(self, earlier: Any, driven: "list[tuple[str, str]]") -> Any:
        textures = self.stage.drawing_textures_with_moved_prims(earlier, driven)
        self.placed_again += textures is not None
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
    """The raised floor, its translate driven by a wire to `height` along each axis."""
    return SceneState(room, THE_FLOOR_RAISED, (("/World/Floor", "xformOp:translate", height),))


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


def test_a_move_of_a_prim_holding_a_light_lays_the_stage_out_again(tmp_path: Path, counted: "list[CountedStage]"):
    each_frame, ctx, states, render, _ = a_scene_render()
    stand = tmp_path / "stand.usda"
    stand.write_text(A_LAMP_ON_A_STAND_USDA)
    for height in (0.5, 1.0, 1.5):
        states.waiting.append(SceneState(str(stand), "", (("/World/Stand", "xformOp:translate", height),)))
        each_frame(ctx)

    (stage,) = counted
    assert (stage.laid_out, stage.placed_again) == (3, 0)
    assert len(render.writes) == 3


def test_a_wire_changing_a_value_other_than_a_transform_lays_the_stage_out_again(
    tmp_path: Path, counted: "list[CountedStage]"
):
    each_frame, ctx, states, render, _ = a_scene_render()
    room = str(the_room(tmp_path))
    for opacity in (0.25, 0.5, 0.75):
        states.waiting.append(SceneState(room, "", (("/World/Floor", "primvars:displayOpacity", opacity),)))
        each_frame(ctx)

    (stage,) = counted
    assert (stage.laid_out, stage.placed_again) == (3, 0)
    assert len(render.writes) == 3


def test_a_new_override_layer_after_moves_lays_the_stage_out_again(tmp_path: Path, counted: "list[CountedStage]"):
    each_frame, ctx, states, render, _ = a_scene_render()
    room = str(the_room(tmp_path))
    states.waiting.append(the_floor_at(room, 1.0))
    each_frame(ctx)
    states.waiting.append(the_floor_at(room, 2.0))
    each_frame(ctx)
    states.waiting.append(SceneState(room, "", (("/World/Floor", "xformOp:translate", 2.0),)))
    each_frame(ctx)

    (stage,) = counted
    assert (stage.laid_out, stage.placed_again) == (2, 1)
    assert len(render.writes) == 3


def an_opened_room(tmp_path: Path, driven: "tuple[tuple[str, str, Any], ...]") -> OpenedStage:
    room = SceneState(str(the_room(tmp_path)), THE_FLOOR_RAISED, driven)
    opened = OpenedStage(room)
    opened.follow(room)
    return opened


def test_a_state_changing_driven_values_alone_names_each_it_changes(tmp_path: Path):
    opened = an_opened_room(
        tmp_path, (("/World/Floor", "xformOp:translate", 1.0), ("/World", "xformOp:translate", 0.0))
    )
    moved = SceneState(
        opened.state.source,
        THE_FLOOR_RAISED,
        (("/World/Floor", "xformOp:translate", 2.0), ("/World", "xformOp:translate", 0.0)),
    )

    assert opened.values_alone_changed_by(moved) == [("/World/Floor", "xformOp:translate")]


@pytest.mark.parametrize(
    "changed",
    [
        pytest.param(dict(overrides=""), id="another override layer"),
        pytest.param(
            dict(driven=(("/World/Floor", "xformOp:translate", 1.0), ("/World/Floor", "visibility", 0.0))),
            id="an attribute driven more",
        ),
        pytest.param(dict(added=(AddedObject("Chair", "chair.usda", None),)), id="an object added"),
    ],
)
def test_a_state_changing_anything_but_driven_values_names_none(tmp_path: Path, changed: "dict[str, Any]"):
    opened = an_opened_room(tmp_path, (("/World/Floor", "xformOp:translate", 1.0),))
    fields = dict(source=opened.state.source, overrides=THE_FLOOR_RAISED, driven=opened.state.driven)

    assert opened.values_alone_changed_by(SceneState(**{**fields, **changed})) is None
