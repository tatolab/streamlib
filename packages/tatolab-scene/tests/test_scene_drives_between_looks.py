# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Scene node drives its prims with the numbers wired into it and sends its stage once a frame,
and hands on the prims they move, as its contents and `prims`, only at its slower looks; a newly
chosen file opens at once, and one that cannot open is tried again only at a look."""

from __future__ import annotations

from pathlib import Path
from typing import Any

import pytest
from tatolab.stream import Asset
from tatolab.stream._node_declaration import NODE_DECLARATION_EXECUTION_STAMP

import tatolab.scene
from tatolab.scene import PrimInput, Scene

from test_scene_node import (
    A_ROOM_USDA,
    ROOM_ASSET,
    PointsPin,
    PrimInputs,
    ProjectContext,
    RecordingOutputPin,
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
    monkeypatch.setattr(tatolab.scene, "time", stepped)
    monkeypatch.setattr(tatolab.scene, "SCENE_INTERVAL_BETWEEN_LOOKS_MS", 200)
    return stepped


@pytest.fixture
def quiet(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(tatolab.scene.log, "info", lambda message, **attrs: None)


def test_the_scene_drives_once_a_frame():
    declared: "dict[str, Any]" = getattr(Scene, NODE_DECLARATION_EXECUTION_STAMP)

    assert declared == {"mode": "continuous", "interval_ms": 16}


def test_a_wired_number_reaches_the_stage_sent_at_the_next_frame_and_its_prims_at_the_next_look(
    tmp_path: Path, clock: SteppedClock, quiet: None
):
    room = tmp_path / "room.usda"
    room.write_text(A_ROOM_USDA)
    ctx = ProjectContext({ROOM_ASSET.asset: room})
    wired, stage = PrimInputs(), RecordingOutputPin()
    each_frame, _, _, prims = a_scene_node(ROOM_ASSET, prim_inputs=wired, stage=stage)
    each_frame(ctx)
    opened_reports, opened_writes = len(ctx.contents_reports), len(prims.writes)

    wired.elements = [PrimInput(points=PointsPin(), prim="/World/Chair", attribute="weight", value=3.0)]
    clock.seconds += 0.016
    each_frame(ctx)

    assert stage.writes[-1].driven == (("/World/Chair", "weight", 3.0),)
    assert (len(ctx.contents_reports), len(prims.writes)) == (opened_reports, opened_writes), (
        "the prims wait for the look"
    )

    wired.elements = [PrimInput(points=PointsPin(), prim="/World/Chair", attribute="weight", value=4.0)]
    clock.seconds += 0.016
    each_frame(ctx)
    assert stage.writes[-1].driven == (("/World/Chair", "weight", 4.0),)

    clock.seconds += 0.2
    each_frame(ctx)

    assert len(ctx.contents_reports) == opened_reports + 1
    assert len(prims.writes) == opened_writes + 1


def test_a_frame_whose_wired_numbers_are_unchanged_hands_on_no_prims_at_the_look(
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


def test_an_edit_between_looks_is_sent_with_the_newest_wired_number_and_handed_on_when_it_lands(
    tmp_path: Path, clock: SteppedClock, quiet: None
):
    each_frame, ctx, overrides, prims, wired = a_lens_scene(tmp_path)
    wired.elements = [PrimInput(points=PointsPin(), prim="/World/Lens", attribute="tint", value=0.5)]
    each_frame(ctx)
    clock.seconds += 0.016
    answered = ctx.editor({"path": "/World/Lens", "properties": {"translate": [1, 2, 3]}})
    for tint in (0.6, 0.7):
        wired.elements = [PrimInput(points=PointsPin(), prim="/World/Lens", attribute="tint", value=tint)]
        clock.seconds += 0.016
        each_frame(ctx)
    handed_on = len(prims.writes)

    overrides.value = answered["overrides"]
    clock.seconds += 0.016
    each_frame(ctx)

    assert len(prims.writes) == handed_on + 1, "handed on once, as the value set lands"
    assert prims.writes[-1][-1] == "/World/Lens Sphere translate=(1, 2, 3) tint=(0.7, 0.7, 0.7)"


def test_an_edit_whose_value_set_never_comes_is_undone_at_the_first_look_past_its_wait(
    tmp_path: Path, clock: SteppedClock, quiet: None
):
    each_frame, ctx, _, prims, _ = a_lens_scene(tmp_path)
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
