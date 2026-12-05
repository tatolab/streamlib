# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Scene node opens its scene asset under its override layer, hands on and logs the prims,
opens again when either input changes, and is not ready, saying why, while it cannot open."""

from __future__ import annotations

import gc
from pathlib import Path
from typing import Any

import pytest
from tatolab.stream import Asset

import tatolab.scene
from tatolab.scene import Scene

A_ROOM_USDA = """#usda 1.0
(
    defaultPrim = "World"
)

def Xform "World"
{
    def Xform "Chair"
    {
        double3 xformOp:translate = (1, 0, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]
    }
}
"""

CHAIR_MOVED_OVERRIDES = """#usda 1.0

over "World"
{
    over "Chair"
    {
        double3 xformOp:translate = (0, 2.5, -1)
    }
}
"""

ROOM_ASSET = Asset("0b6f7c1e-4d3a-4b8e-9f21-6a5c2d7e8f90")


class ValueInput:
    def __init__(self, value: Any) -> None:
        self.value = value

    def get(self) -> Any:
        return self.value


class RecordingOutputPin:
    def __init__(self) -> None:
        self.writes: "list[Any]" = []

    def write(self, value: Any, timestamp_ns: "int | None" = None, **keywords: Any) -> None:
        del timestamp_ns, keywords
        self.writes.append(value)


class ProjectContext:
    """A node context whose project holds the assets in `files`, recording readiness."""

    def __init__(self, files: "dict[str, Path]") -> None:
        self.files = files
        self.not_ready: "list[str]" = []
        self.ready_reports = 0
        self.contents_reports: "list[Any]" = []
        self.editor: Any = None

    def asset_content_path(self, asset: str, from_project: "str | None" = None) -> str:
        del from_project
        if asset not in self.files:
            raise LookupError(f"the project holds no asset {asset}")
        return str(self.files[asset])

    def report_not_ready(self, reason: str, **keywords: Any) -> None:
        del keywords
        self.not_ready.append(reason)

    def report_ready(self) -> None:
        self.ready_reports += 1

    def report_contents(self, rows: Any) -> None:
        self.contents_reports.append(rows)

    def edit_contents_with(self, editor: Any) -> None:
        self.editor = editor


@pytest.fixture
def logged(monkeypatch: pytest.MonkeyPatch) -> "list[str]":
    lines: "list[str]" = []
    monkeypatch.setattr(tatolab.scene.log, "info", lambda message, **attrs: lines.append(message))
    return lines


def a_scene_node(scene: "Asset | None", overrides: str = "") -> "tuple[Any, ValueInput, ValueInput, RecordingOutputPin]":
    scene_input, overrides_input, prims = ValueInput(scene), ValueInput(overrides), RecordingOutputPin()
    each_frame = Scene.__wrapped__(scene=scene_input, overrides=overrides_input, prims=prims)
    return each_frame, scene_input, overrides_input, prims


def test_the_scene_declares_a_scene_asset_its_override_layer_and_its_prims():
    declared: "dict[str, Any]" = {member.port: member.pin_declaration for member in Scene.members}

    assert declared["scene"]["pin_type"]["pin_type"] == {"type": "asset", "media": ["scene"]}
    assert declared["overrides"]["pin_type"]["pin_type"] == {"type": "string"}
    assert declared["prims"]["pin_type"]["pin_type"] == {"type": "list_of", "element_type": {"type": "string"}}


def test_a_scene_hands_on_and_logs_its_prims_once_for_each_opening(tmp_path: Path, logged: "list[str]"):
    room = tmp_path / "room.usda"
    room.write_text(A_ROOM_USDA)
    ctx = ProjectContext({ROOM_ASSET.asset: room})
    each_frame, _, _, prims = a_scene_node(ROOM_ASSET)

    each_frame(ctx)
    each_frame(ctx)

    assert prims.writes == [["/World Xform", "/World/Chair Xform translate=(1, 0, 0)"]]
    assert len(logged) == 1 and "room.usda with 2 prims" in logged[0], logged
    assert ctx.not_ready == [] and ctx.ready_reports == 1


def test_an_edit_in_the_override_layer_opens_the_stage_again_and_leaves_the_file_alone(
    tmp_path: Path, logged: "list[str]"
):
    room = tmp_path / "room.usda"
    room.write_text(A_ROOM_USDA)
    ctx = ProjectContext({ROOM_ASSET.asset: room})
    each_frame, _, overrides, prims = a_scene_node(ROOM_ASSET)

    each_frame(ctx)
    overrides.value = CHAIR_MOVED_OVERRIDES
    each_frame(ctx)

    assert prims.writes[-1] == ["/World Xform", "/World/Chair Xform translate=(0, 2.5, -1)"]
    assert len(logged) == 2
    assert room.read_text() == A_ROOM_USDA


def test_each_opening_reports_the_prims_as_the_nodes_contents_with_their_translate(
    tmp_path: Path, logged: "list[str]"
):
    room = tmp_path / "room.usda"
    room.write_text(A_ROOM_USDA)
    ctx = ProjectContext({ROOM_ASSET.asset: room})
    each_frame, _, overrides, _ = a_scene_node(ROOM_ASSET)

    each_frame(ctx)
    each_frame(ctx)
    overrides.value = CHAIR_MOVED_OVERRIDES
    each_frame(ctx)

    assert ctx.contents_reports == [
        [
            {"path": "/World", "kind": "Xform"},
            {"path": "/World/Chair", "kind": "Xform", "properties": {"translate": [1.0, 0.0, 0.0]}},
        ],
        [
            {"path": "/World", "kind": "Xform"},
            {"path": "/World/Chair", "kind": "Xform", "properties": {"translate": [0.0, 2.5, -1.0]}},
        ],
    ]


def test_a_scene_that_stops_opening_takes_its_contents_away_once(tmp_path: Path, logged: "list[str]"):
    room = tmp_path / "room.usda"
    room.write_text(A_ROOM_USDA)
    ctx = ProjectContext({ROOM_ASSET.asset: room})
    each_frame, scene, overrides, _ = a_scene_node(ROOM_ASSET)

    each_frame(ctx)
    overrides.value = '#usda 1.0\nover "World" {'
    each_frame(ctx)
    each_frame(ctx)
    scene.value = None
    each_frame(ctx)

    assert len(ctx.contents_reports) == 2 and ctx.contents_reports[1] is None, ctx.contents_reports


def test_a_scene_with_no_file_chosen_is_not_ready_saying_so(logged: "list[str]"):
    ctx = ProjectContext({})
    each_frame, _, _, prims = a_scene_node(None)

    each_frame(ctx)

    assert prims.writes == [] and logged == []
    assert ctx.not_ready and "names no scene file" in ctx.not_ready[0]


@pytest.mark.parametrize(
    ("file_name", "content", "reason"),
    [
        ("broken.usda", b'#usda 1.0\ndef Xform "World" {', "could not be read"),
        ("broken.glb", b"glTF not really", "could not be read"),
        ("photo.png", b"not a scene", "is not a scene file"),
    ],
)
def test_a_scene_file_that_does_not_open_leaves_the_node_not_ready_with_the_reason(
    tmp_path: Path, logged: "list[str]", file_name: str, content: bytes, reason: str
):
    broken = tmp_path / file_name
    broken.write_bytes(content)
    ctx = ProjectContext({ROOM_ASSET.asset: broken})
    each_frame, _, _, prims = a_scene_node(ROOM_ASSET)

    each_frame(ctx)

    assert prims.writes == [] and logged == [] and ctx.ready_reports == 0
    assert ctx.contents_reports == []
    assert len(ctx.not_ready) == 1 and reason in ctx.not_ready[0], ctx.not_ready
    assert file_name in ctx.not_ready[0]


def test_a_scene_whose_asset_is_gone_is_not_ready_and_opens_once_it_is_back(
    tmp_path: Path, logged: "list[str]"
):
    room = tmp_path / "room.usda"
    ctx = ProjectContext({})
    each_frame, _, _, prims = a_scene_node(ROOM_ASSET)

    each_frame(ctx)
    room.write_text(A_ROOM_USDA)
    ctx.files[ROOM_ASSET.asset] = room
    each_frame(ctx)

    assert "Scene cannot open" in ctx.not_ready[0]
    assert len(prims.writes) == 1 and ctx.ready_reports == 1


def test_a_broken_override_layer_says_so_and_undoing_it_opens_the_stage_again(
    tmp_path: Path, logged: "list[str]"
):
    room = tmp_path / "room.usda"
    room.write_text(A_ROOM_USDA)
    ctx = ProjectContext({ROOM_ASSET.asset: room})
    each_frame, _, overrides, prims = a_scene_node(ROOM_ASSET, CHAIR_MOVED_OVERRIDES)

    each_frame(ctx)
    overrides.value = '#usda 1.0\nover "World" {'
    each_frame(ctx)
    overrides.value = CHAIR_MOVED_OVERRIDES
    each_frame(ctx)

    assert len(ctx.not_ready) == 1 and "override layer could not be read" in ctx.not_ready[0]
    assert ctx.ready_reports == 2
    assert prims.writes[-1] == ["/World Xform", "/World/Chair Xform translate=(0, 2.5, -1)"]


def test_each_opening_removes_the_scratch_folder_of_the_one_it_replaces(
    tmp_path: Path, logged: "list[str]", monkeypatch: pytest.MonkeyPatch
):
    scratch_root = tmp_path / "scratch"
    scratch_root.mkdir()
    monkeypatch.setattr(tatolab.scene.tempfile, "tempdir", str(scratch_root))
    room = tmp_path / "room.usda"
    room.write_text(A_ROOM_USDA)
    ctx = ProjectContext({ROOM_ASSET.asset: room})
    each_frame, _, overrides, _ = a_scene_node(ROOM_ASSET)

    each_frame(ctx)
    overrides.value = CHAIR_MOVED_OVERRIDES
    each_frame(ctx)
    held = list(scratch_root.iterdir())
    # The context holds the node's editor, which reaches the stage as each frame does.
    del each_frame, ctx
    gc.collect()

    assert len(held) == 1, held
    assert list(scratch_root.iterdir()) == []


MOVE_THE_CHAIR = {"path": "/World/Chair", "properties": {"translate": [4, 5, 6]}}


def test_an_edit_moves_the_prim_on_the_open_stage_and_answers_the_override_layer_holding_it(
    tmp_path: Path, logged: "list[str]"
):
    room = tmp_path / "room.usda"
    room.write_text(A_ROOM_USDA)
    ctx = ProjectContext({ROOM_ASSET.asset: room})
    each_frame, _, overrides, prims = a_scene_node(ROOM_ASSET)
    each_frame(ctx)

    answered = ctx.editor(MOVE_THE_CHAIR)
    each_frame(ctx)
    overrides.value = answered["overrides"]
    each_frame(ctx)

    assert set(answered) == {"overrides"}
    assert 'over "Chair"' in answered["overrides"] and "(4, 5, 6)" in answered["overrides"]
    assert prims.writes[-1] == ["/World Xform", "/World/Chair Xform translate=(4, 5, 6)"]
    assert len(prims.writes) == 2, "the edit hands the prims on once, and its value set opens nothing"
    assert ctx.contents_reports[-1][1]["properties"] == {"translate": [4.0, 5.0, 6.0]}
    assert len(logged) == 1, "an edit opens no stage again"
    assert room.read_text() == A_ROOM_USDA


def test_an_edit_whose_value_set_never_comes_leaves_the_stage_as_the_inputs_are(
    tmp_path: Path, logged: "list[str]", monkeypatch: pytest.MonkeyPatch
):
    monkeypatch.setattr(tatolab.scene, "SCENE_WAITS_FOR_AN_EDIT_TO_REACH_ITS_INPUT_S", 0.0)
    room = tmp_path / "room.usda"
    room.write_text(A_ROOM_USDA)
    ctx = ProjectContext({ROOM_ASSET.asset: room})
    each_frame, _, _, prims = a_scene_node(ROOM_ASSET)
    each_frame(ctx)

    ctx.editor(MOVE_THE_CHAIR)
    each_frame(ctx)

    assert prims.writes[-1] == ["/World Xform", "/World/Chair Xform translate=(1, 0, 0)"]
    assert len(logged) == 2, "the stage reopens from the inputs as they are"


def moved_along_x(path: str, x: float) -> "dict[str, Any]":
    return {"path": path, "properties": {"translate": [x, 0, 0]}}


def test_edits_faster_than_a_frame_build_on_each_other_and_open_no_stage_again(
    tmp_path: Path, logged: "list[str]"
):
    room = tmp_path / "room.usda"
    room.write_text(A_ROOM_USDA)
    ctx = ProjectContext({ROOM_ASSET.asset: room})
    each_frame, _, overrides, prims = a_scene_node(ROOM_ASSET)
    each_frame(ctx)

    first = ctx.editor(moved_along_x("/World/Chair", 2))
    overrides.value = first["overrides"]
    second = ctx.editor(moved_along_x("/World", 9))
    each_frame(ctx)
    overrides.value = second["overrides"]
    third = ctx.editor(moved_along_x("/World/Chair", 5))
    each_frame(ctx)
    overrides.value = third["overrides"]
    each_frame(ctx)

    assert "(9, 0, 0)" in third["overrides"] and "(5, 0, 0)" in third["overrides"], third
    assert prims.writes[-1] == ["/World Xform translate=(9, 0, 0)", "/World/Chair Xform translate=(5, 0, 0)"]
    assert len(logged) == 1, "no edit's value set opens the stage again"


def test_a_change_of_the_overrides_from_elsewhere_while_an_edit_is_on_its_way_opens_it(
    tmp_path: Path, logged: "list[str]"
):
    room = tmp_path / "room.usda"
    room.write_text(A_ROOM_USDA)
    ctx = ProjectContext({ROOM_ASSET.asset: room})
    each_frame, _, overrides, prims = a_scene_node(ROOM_ASSET)
    each_frame(ctx)

    ctx.editor(moved_along_x("/World/Chair", 2))
    overrides.value = CHAIR_MOVED_OVERRIDES
    each_frame(ctx)

    assert len(logged) == 2, "text the node never answered opens the stage from it"
    assert prims.writes[-1] == ["/World Xform", "/World/Chair Xform translate=(0, 2.5, -1)"]


def test_an_edit_whose_transaction_was_refused_is_left_out_of_the_next_edit(
    tmp_path: Path, logged: "list[str]"
):
    room = tmp_path / "room.usda"
    room.write_text(A_ROOM_USDA)
    ctx = ProjectContext({ROOM_ASSET.asset: room})
    each_frame, _, overrides, _ = a_scene_node(ROOM_ASSET)
    each_frame(ctx)

    ctx.editor(moved_along_x("/World", 9))
    accepted = ctx.editor(moved_along_x("/World/Chair", 5))

    assert "(5, 0, 0)" in accepted["overrides"], accepted
    assert "(9, 0, 0)" not in accepted["overrides"], "the refused move of /World is not kept"


def test_an_edit_whose_value_set_never_comes_is_never_shown(
    tmp_path: Path, logged: "list[str]", monkeypatch: pytest.MonkeyPatch
):
    now = [1000.0]
    monkeypatch.setattr(tatolab.scene.time, "monotonic", lambda: now[0])
    room = tmp_path / "room.usda"
    room.write_text(A_ROOM_USDA)
    ctx = ProjectContext({ROOM_ASSET.asset: room})
    each_frame, _, _, prims = a_scene_node(ROOM_ASSET)
    each_frame(ctx)
    shown_before = (list(prims.writes), list(ctx.contents_reports))

    ctx.editor(moved_along_x("/World/Chair", 7))
    each_frame(ctx)
    shown_while_on_its_way = (list(prims.writes), list(ctx.contents_reports))
    now[0] += tatolab.scene.SCENE_WAITS_FOR_AN_EDIT_TO_REACH_ITS_INPUT_S
    each_frame(ctx)

    assert shown_while_on_its_way == shown_before, "an edit is shown only once its value set lands"
    assert all("(7, 0, 0)" not in line for write in prims.writes for line in write), prims.writes
    assert prims.writes[-1] == ["/World Xform", "/World/Chair Xform translate=(1, 0, 0)"]


def test_an_edit_made_before_the_node_looks_builds_on_overrides_set_from_elsewhere(
    tmp_path: Path, logged: "list[str]"
):
    room = tmp_path / "room.usda"
    room.write_text(A_ROOM_USDA)
    ctx = ProjectContext({ROOM_ASSET.asset: room})
    each_frame, _, overrides, _ = a_scene_node(ROOM_ASSET)
    each_frame(ctx)

    overrides.value = CHAIR_MOVED_OVERRIDES
    answered = ctx.editor(moved_along_x("/World", 9))

    assert "(0, 2.5, -1)" in answered["overrides"] and "(9, 0, 0)" in answered["overrides"], answered


@pytest.mark.parametrize(
    ("edit", "reason"),
    [
        ({"path": "/World/Sofa", "properties": {"translate": [0, 0, 0]}}, "no prim at /World/Sofa"),
        ({"path": "/World/Chair", "properties": {"rotate": [0, 0, 0]}}, "edits the translate of one prim"),
        ({"path": "/World/Chair", "properties": {"translate": [0, True, 0]}}, "edits the translate of one prim"),
        ({"properties": {"translate": [0, 0, 0]}}, "edits the translate of one prim"),
    ],
)
def test_an_edit_the_scene_cannot_make_is_refused_saying_why(
    tmp_path: Path, logged: "list[str]", edit: "dict[str, Any]", reason: str
):
    room = tmp_path / "room.usda"
    room.write_text(A_ROOM_USDA)
    ctx = ProjectContext({ROOM_ASSET.asset: room})
    each_frame, _, _, _ = a_scene_node(ROOM_ASSET)
    each_frame(ctx)

    with pytest.raises(ValueError, match=reason):
        ctx.editor(edit)


def test_an_edit_while_no_scene_is_open_is_refused(logged: "list[str]"):
    ctx = ProjectContext({})
    each_frame, _, _, _ = a_scene_node(None)
    each_frame(ctx)

    with pytest.raises(ValueError, match="no scene open"):
        ctx.editor(MOVE_THE_CHAIR)
