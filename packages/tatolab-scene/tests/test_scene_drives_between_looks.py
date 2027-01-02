# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Scene node sends its stage once a frame,
and hands on the prims they move, as its contents and `prims`, only at its slower looks; a newly
chosen file opens at once, and one that cannot open is tried again only at a look."""

from __future__ import annotations

from pathlib import Path
from typing import Any

import pytest
from tatolab.sdk import Asset
from tatolab.sdk._node_declaration import NODE_DECLARATION_EXECUTION_STAMP

import tatolab.scene
from tatolab.scene import Scene

from test_scene_node import (
    A_ROOM_USDA,
    ROOM_ASSET,
    ProjectContext,
    RecordingOutputPin,
    ValueInput,
    a_lens_scene,
    a_scene_node,
)

GARDEN_ASSET = Asset("5d2e8a41-7c3b-4f90-8e16-b4a9c0d3e7f2")

A_GARDEN_USDA = """#usda 1.0
(
    defaultPrim = "Garden"
)

def Xform "Garden"
{
}
"""


class SteppedClock:
    """The machine's monotonic clock, as far as a Scene node reads it, stepped by the test."""

    def __init__(self) -> None:
        self.seconds = 100.0

    def monotonic(self) -> float:
        return self.seconds


@pytest.fixture
def clock(monkeypatch: pytest.MonkeyPatch) -> SteppedClock:
    stepped = SteppedClock()
    monkeypatch.setattr(tatolab.scene, "monotonic", stepped.monotonic)
    monkeypatch.setattr(tatolab.scene, "SCENE_INTERVAL_BETWEEN_LOOKS_MS", 200)
    return stepped


@pytest.fixture
def quiet(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(tatolab.scene.log, "info", lambda message, **attrs: None)


def test_the_scene_drives_once_on_each_tick_of_the_projects_beat():
    declared: "dict[str, Any]" = getattr(Scene, NODE_DECLARATION_EXECUTION_STAMP)

    assert declared == {"mode": "continuous", "interval_ms": 0}


def test_a_look_at_a_scene_nothing_changed_hands_on_no_prims(
    tmp_path: Path, clock: SteppedClock, quiet: None
):
    room = tmp_path / "room.usda"
    room.write_text(A_ROOM_USDA)
    ctx = ProjectContext({ROOM_ASSET.asset: room})
    each_frame, _, _, prims = a_scene_node(ROOM_ASSET)
    each_frame(ctx)
    for _ in range(20):
        clock.seconds += 0.016
        each_frame(ctx)

    assert len(ctx.contents_reports) == 1 and len(prims.writes) == 1


def test_a_newly_chosen_file_opens_at_the_next_frame_without_waiting_for_a_look(
    tmp_path: Path, clock: SteppedClock, quiet: None
):
    room, garden = tmp_path / "room.usda", tmp_path / "garden.usda"
    room.write_text(A_ROOM_USDA)
    garden.write_text(A_GARDEN_USDA)
    ctx = ProjectContext({ROOM_ASSET.asset: room, GARDEN_ASSET.asset: garden})
    each_frame, scene, _, prims = a_scene_node(ROOM_ASSET)
    each_frame(ctx)

    scene.value = GARDEN_ASSET
    clock.seconds += 0.016
    each_frame(ctx)

    assert prims.writes[-1] == ["/Garden Xform"]


def test_a_file_that_cannot_open_is_tried_again_only_at_a_look(
    tmp_path: Path, clock: SteppedClock, quiet: None
):
    room = tmp_path / "room.usda"
    ctx = ProjectContext({})
    each_frame, _, _, prims = a_scene_node(ROOM_ASSET)
    each_frame(ctx)
    tried = len(ctx.not_ready)

    room.write_text(A_ROOM_USDA)
    ctx.files[ROOM_ASSET.asset] = room
    clock.seconds += 0.016
    each_frame(ctx)
    assert len(ctx.not_ready) == tried and prims.writes == [], "no look yet"

    clock.seconds += 0.2
    each_frame(ctx)

    assert prims.writes[-1] == ["/World Xform", "/World/Chair Xform translate=(1, 0, 0)"]


def test_an_edit_between_looks_is_handed_on_once_when_it_lands(tmp_path: Path, clock: SteppedClock, quiet: None):
    each_frame, ctx, overrides, prims = a_lens_scene(tmp_path)
    each_frame(ctx)
    clock.seconds += 0.016
    answered = ctx.editor({"path": "/World/Lens", "properties": {"translate": [1, 2, 3]}})
    for _ in range(2):
        clock.seconds += 0.016
        each_frame(ctx)
    handed_on = len(prims.writes)

    overrides.value = answered["overrides"]
    clock.seconds += 0.016
    each_frame(ctx)

    assert len(prims.writes) == handed_on + 1, "handed on once, as the value set lands"
    assert prims.writes[-1][-1] == "/World/Lens Sphere translate=(1, 2, 3)"


def test_an_edit_whose_value_set_never_comes_is_undone_at_the_first_look_past_its_wait(
    tmp_path: Path, clock: SteppedClock, quiet: None
):
    each_frame, ctx, _, prims = a_lens_scene(tmp_path)
    each_frame(ctx)
    ctx.editor({"path": "/World/Lens", "properties": {"translate": [1, 2, 3]}})

    clock.seconds += tatolab.scene.SCENE_WAITS_FOR_AN_EDIT_TO_REACH_ITS_INPUT_S + 0.001
    each_frame(ctx)

    assert "translate=(1, 2, 3)" not in prims.writes[-1][-1], prims.writes


def test_an_edit_refused_after_one_whose_value_set_never_came_sends_the_stage_the_inputs_open(
    tmp_path: Path, clock: SteppedClock, quiet: None
):
    room = tmp_path / "room.usda"
    room.write_text(A_ROOM_USDA)
    ctx = ProjectContext({ROOM_ASSET.asset: room})
    stage = RecordingOutputPin()
    each_frame, _, _, _ = a_scene_node(ROOM_ASSET, stage=stage)
    each_frame(ctx)
    ctx.editor({"path": "/World/Chair", "properties": {"translate": [4, 5, 6]}})
    clock.seconds += 0.016
    each_frame(ctx)
    assert "(4, 5, 6)" in stage.writes[-1].overrides

    with pytest.raises(ValueError):
        ctx.editor({"path": "/World/Nowhere", "properties": {"translate": [1, 1, 1]}})
    clock.seconds += 0.016
    each_frame(ctx)

    assert stage.writes[-1].overrides == "", "the refused edits are gone from the stage it sends"


def a_big_scene(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path, order: "list[str]"
) -> "tuple[Any, ProjectContext, Any, Any, Any]":
    """A Scene node of more prims than it hands on with every change, noting the `order` it writes in."""
    monkeypatch.setattr(tatolab.scene, "MOST_PRIMS_HANDED_ON_WITH_EVERY_CHANGE", 1)
    room = tmp_path / "room.usda"
    room.write_text(A_ROOM_USDA)
    ctx, stage = ProjectContext({ROOM_ASSET.asset: room}), RecordingOutputPin()
    each_frame, _, overrides, prims = a_scene_node(ROOM_ASSET, stage=stage)
    for pin, name in ((stage, "stage"), (prims, "prims")):
        write = pin.write

        def writes(value: Any, *given: Any, write: Any = write, name: str = name, **named: Any) -> None:
            order.append(name)
            write(value, *given, **named)

        pin.write = writes
    each_frame(ctx)
    return each_frame, ctx, overrides, prims, stage


def the_chair_at(x: float) -> str:
    return f'#usda 1.0\nover "World" {{\n over "Chair" {{\n  double3 xformOp:translate = ({x}, 0, 0)\n }}\n}}\n'


def test_a_big_scene_hands_on_each_step_of_a_drag_at_once_and_its_prims_when_it_rests(
    tmp_path: Path, clock: SteppedClock, quiet: None, monkeypatch: pytest.MonkeyPatch
):
    order: "list[str]" = []
    each_frame, ctx, overrides, prims, stage = a_big_scene(monkeypatch, tmp_path, order)
    assert order == ["stage", "prims"], "the stage goes ahead of the list, and an opening waits for nothing"

    for step in range(60):
        clock.seconds += 0.016
        overrides.value = the_chair_at(2.0 + step)
        each_frame(ctx)
        assert stage.writes[-1].overrides == overrides.value
    assert len(prims.writes) == len(ctx.contents_reports) == 1, "none is listed while it is dragged"

    for _ in range(50):
        clock.seconds += 0.016
        each_frame(ctx)
    assert len(prims.writes) == len(ctx.contents_reports) == 2
    assert prims.writes[-1] == ["/World Xform", "/World/Chair Xform translate=(61, 0, 0)"]


def test_a_big_scene_that_never_rests_hands_on_its_prims_now_and_then(
    tmp_path: Path, clock: SteppedClock, quiet: None, monkeypatch: pytest.MonkeyPatch
):
    each_frame, ctx, overrides, prims, _ = a_big_scene(monkeypatch, tmp_path, [])

    for step in range(int(25.0 / 0.1)):
        clock.seconds += 0.1
        overrides.value = the_chair_at(2.0 + step)
        each_frame(ctx)

    assert len(prims.writes) == 1 + 2, "once for each 10 seconds of it"


def test_a_drag_composes_the_scene_again_only_once_it_rests(
    tmp_path: Path, clock: SteppedClock, quiet: None, monkeypatch: pytest.MonkeyPatch
):
    composed: "list[str]" = []
    opens = tatolab.scene._native.SceneStage

    class Watched:
        def __init__(self, *given: Any) -> None:
            self.stage = opens(*given)

        def __getattr__(self, name: str) -> Any:
            if name in ("replace_overrides", "animation_span", "pose_of", "prims"):
                composed.append(name)
            return getattr(self.stage, name)

    monkeypatch.setattr(tatolab.scene._native, "SceneStage", Watched)
    each_frame, ctx, overrides, _, _ = a_big_scene(monkeypatch, tmp_path, [])
    composed.clear()

    for step in range(10):
        clock.seconds += 0.016
        overrides.value = the_chair_at(2.0 + step)
        each_frame(ctx)
    assert composed == []

    clock.seconds += 1.0
    each_frame(ctx)
    assert composed == ["pose_of"]


def test_a_big_scene_whose_file_is_replaced_is_listed_at_once_though_the_one_before_was_dragged(
    tmp_path: Path, clock: SteppedClock, quiet: None, monkeypatch: pytest.MonkeyPatch
):
    each_frame, ctx, overrides, prims, _ = a_big_scene(monkeypatch, tmp_path, [])
    overrides.value = the_chair_at(2.0)
    each_frame(ctx)
    (tmp_path / "room.usda").write_text(A_GARDEN_USDA)

    overrides.value = ""
    clock.seconds += 0.016
    each_frame(ctx)

    assert prims.writes[-1] == ["/Garden Xform"]


def test_a_big_scene_opened_again_while_its_prims_wait_says_so_with_them(
    tmp_path: Path, clock: SteppedClock, monkeypatch: pytest.MonkeyPatch
):
    told: "list[str]" = []
    monkeypatch.setattr(tatolab.scene.log, "info", lambda message, **attrs: told.append(message))
    monkeypatch.setattr(tatolab.scene.log, "warning", lambda message, **attrs: told.append(message))
    each_frame, ctx, overrides, prims, _ = a_big_scene(monkeypatch, tmp_path, [])
    told.clear()

    lacking = '#usda 1.0\nover "World" {\n over "Table" {\n  double3 xformOp:translate = (1, 0, 0)\n }\n}\n'
    for text in (lacking, lacking + "\n"):
        overrides.value = text
        clock.seconds += 0.016
        each_frame(ctx)
    assert told == [] and ctx.ready_reports == 1 and len(prims.writes) == 1

    clock.seconds += 1.0
    each_frame(ctx)
    opened, lacked = told
    assert opened.startswith("Scene opened room.usda with") and "/World/Table" in lacked
    assert ctx.ready_reports == 2 and len(prims.writes) == 2


def test_overrides_that_break_while_the_prims_of_a_big_scene_wait_take_its_contents_away_once(
    tmp_path: Path, clock: SteppedClock, quiet: None, monkeypatch: pytest.MonkeyPatch
):
    each_frame, ctx, overrides, prims, _ = a_big_scene(monkeypatch, tmp_path, [])
    for text in (the_chair_at(2.0), "not a layer"):
        overrides.value = text
        clock.seconds += 0.016
        each_frame(ctx)
    for _ in range(4):
        clock.seconds += 0.3
        each_frame(ctx)
    assert ctx.contents_reports[1:] == [None] and len(ctx.not_ready) >= 4

    overrides.value = the_chair_at(3.0)
    clock.seconds += 0.016
    each_frame(ctx)
    assert prims.writes[-1][1] == "/World/Chair Xform translate=(3, 0, 0)" and ctx.ready_reports == 2


def test_a_stage_whose_prims_cannot_be_listed_is_not_ready_saying_why(
    tmp_path: Path, clock: SteppedClock, quiet: None, monkeypatch: pytest.MonkeyPatch
):
    def refuses(*_given: Any) -> Any:
        raise ValueError("the stage lists no prim")

    each_frame, ctx, overrides, _, _ = a_big_scene(monkeypatch, tmp_path, [])
    monkeypatch.setattr(tatolab.scene, "rows_of_the_prims", refuses)
    overrides.value = '#usda 1.0\nover "World" {\n def Xform "New" {}\n}\n'
    for _ in range(4):
        each_frame(ctx)
        clock.seconds += 0.6

    assert ctx.contents_reports[1:] == [None]
    assert set(ctx.not_ready) == {"Scene cannot open: the stage lists no prim"}


AN_ANIMATION_USDA = """#usda 1.0
over "World" {
 over "Chair" {
  double3 xformOp:translate.timeSamples = { %s: (0, 0, 0), %s: (1, 0, 0) }
 }
}
"""


def test_a_stage_goes_out_with_how_far_it_is_in_the_animation_its_own_edits_give_it(
    tmp_path: Path, clock: SteppedClock, quiet: None
):
    room = tmp_path / "room.usda"
    room.write_text(A_ROOM_USDA)
    ctx, stage = ProjectContext({ROOM_ASSET.asset: room}), RecordingOutputPin()
    each_frame, _, overrides, _ = a_scene_node(
        ROOM_ASSET, AN_ANIMATION_USDA % (0, 48), stage=stage, time=ValueInput(0.5)
    )
    each_frame(ctx)
    first = stage.writes[-1].animated_at

    overrides.value = AN_ANIMATION_USDA % (240, 288)
    clock.seconds += 0.016
    each_frame(ctx)

    assert first == 0.5 and stage.writes[-1].animated_at == 10.5


def test_a_stage_an_edit_opened_goes_out_ready_and_as_far_in_its_animation_as_it_is(
    tmp_path: Path, clock: SteppedClock, quiet: None
):
    room = tmp_path / "room.usda"
    room.write_text(A_ROOM_USDA)
    ctx, stage = ProjectContext({ROOM_ASSET.asset: room}), RecordingOutputPin()
    each_frame, _, overrides, _ = a_scene_node(ROOM_ASSET, "not a layer", stage=stage, time=ValueInput(0.5))
    each_frame(ctx)
    assert ctx.ready_reports == 0 and stage.writes == []

    overrides.value = AN_ANIMATION_USDA % (240, 288)
    edit = {"path": "/World", "properties": {"translate": [0, 1, 0]}}
    overrides.value = ctx.editor(edit)["overrides"]
    clock.seconds += 0.3
    each_frame(ctx)

    assert stage.writes[-1].animated_at == 10.5 and ctx.ready_reports == 1
