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
    del each_frame
    gc.collect()

    assert len(held) == 1, held
    assert list(scratch_root.iterdir()) == []
