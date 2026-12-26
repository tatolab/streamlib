# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Scene node opens its scene asset under its override layer, hands on and logs the prims,
opens again when either input changes, and is not ready, saying why, while it cannot open."""

from __future__ import annotations

import gc
from pathlib import Path
from typing import Any

import pytest
from tatolab.sdk import Asset, Transform

import tatolab.scene
import tatolab.scene.scene_render_opened_stage
from tatolab.scene import MOST_PRIMS_LOGGED, PrimInput, Scene, SceneState

#: The pose properties of a prim that is not moved, turned or scaled.
STILL = {"translate": [0.0, 0.0, 0.0], "rotate": [0.0, 0.0, 0.0], "scale": [1.0, 1.0, 1.0]}


def posed(translate: "list[float]") -> "dict[str, list[float]]":
    """The pose properties of a prim moved to `translate` and not turned or scaled."""
    return {**STILL, "translate": translate}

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


class PrimInputs:
    """A Scene's `prim_inputs`, its elements as a person or an agent sets and wires them."""

    def __init__(self) -> None:
        self.elements: "list[PrimInput]" = []

    def get(self) -> "tuple[PrimInput, ...]":
        return tuple(self.elements)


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


def a_scene_node(
    scene: "Asset | None",
    overrides: str = "",
    prim_inputs: "PrimInputs | None" = None,
    stage: "RecordingOutputPin | None" = None,
) -> "tuple[Any, ValueInput, ValueInput, RecordingOutputPin]":
    scene_input, overrides_input, prims = ValueInput(scene), ValueInput(overrides), RecordingOutputPin()
    each_frame = Scene.__wrapped__(
        scene=scene_input,
        overrides=overrides_input,
        prim_inputs=prim_inputs or PrimInputs(),
        prims=prims,
        stage=stage or RecordingOutputPin(),
    )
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


def test_a_scene_of_many_prims_hands_on_and_reports_every_one_and_logs_the_first(
    tmp_path: Path, logged: "list[str]"
):
    chairs = MOST_PRIMS_LOGGED * 20
    hall = tmp_path / "hall.usda"
    hall.write_text(
        '#usda 1.0\n\ndef Xform "World"\n{\n'
        + "".join(f'    def Xform "Chair{chair}"\n    {{\n    }}\n' for chair in range(chairs))
        + "}\n"
    )
    ctx = ProjectContext({ROOM_ASSET.asset: hall})
    each_frame, _, _, prims = a_scene_node(ROOM_ASSET)

    each_frame(ctx)

    assert len(prims.writes[0]) == len(ctx.contents_reports[0]) == chairs + 1
    log_lines = logged[0].splitlines()
    assert f"with {chairs + 1} prims" in log_lines[0]
    assert len(log_lines) == MOST_PRIMS_LOGGED + 2
    assert log_lines[-1] == f"and {chairs + 1 - MOST_PRIMS_LOGGED} more"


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


def test_each_opening_reports_the_prims_as_the_nodes_contents_with_their_pose(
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
            {"path": "/World", "kind": "Xform", "properties": STILL},
            {"path": "/World/Chair", "kind": "Xform", "properties": posed([1.0, 0.0, 0.0])},
        ],
        [
            {"path": "/World", "kind": "Xform", "properties": STILL},
            {"path": "/World/Chair", "kind": "Xform", "properties": posed([0.0, 2.5, -1.0])},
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


A_GARDEN_USDA = """#usda 1.0

def Xform "Garden"
{
}
"""

GARDEN_ASSET = Asset("7a1c3e5b-2d4f-4a6b-8c0e-1f3a5b7d9e20")


def test_a_new_asset_opens_with_edits_of_prims_it_lacks_and_warns_naming_them(
    tmp_path: Path, logged: "list[str]", warned: "list[str]"
):
    room, garden = tmp_path / "room.usda", tmp_path / "garden.usda"
    room.write_text(A_ROOM_USDA)
    garden.write_text(A_GARDEN_USDA)
    ctx = ProjectContext({ROOM_ASSET.asset: room, GARDEN_ASSET.asset: garden})
    each_frame, scene, overrides, prims = a_scene_node(ROOM_ASSET, CHAIR_MOVED_OVERRIDES)
    each_frame(ctx)

    scene.value = GARDEN_ASSET
    each_frame(ctx)
    each_frame(ctx)
    scene.value = ROOM_ASSET
    each_frame(ctx)

    assert ctx.not_ready == [], "the new asset opens"
    assert prims.writes[1] == ["/Garden Xform"]
    assert warned == [
        "Scene keeps its edits of /World, which garden.usda lacks: they stay in its overrides and "
        "apply again to a scene that has those prims. Clear overrides to drop them."
    ], "warned once, for the opening that lacks them"
    assert overrides.value == CHAIR_MOVED_OVERRIDES, "the edits are kept"
    assert prims.writes[-1] == ["/World Xform", "/World/Chair Xform translate=(0, 2.5, -1)"], "and apply again"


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
    assert ctx.contents_reports[-1][1]["properties"] == posed([4.0, 5.0, 6.0])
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
        ({"path": "/World/Chair", "properties": {"orient": [0, 0, 0, 1]}}, "has no property orient to set"),
        ({"path": "/World/Chair", "properties": {"translate": [0, True, 0]}}, r"cannot set translate to \[0, True, 0\]"),
        ({"path": "/World/Chair", "properties": {"rotate": [0, 90]}}, r"cannot set rotate to \[0, 90\]"),
        ({"path": "/World/Chair", "properties": {"scale": [1, float("nan"), 1]}}, "cannot set scale"),
        ({"path": "/World/Chair", "properties": {"roughness": [0.5, 0.5]}}, "cannot set roughness"),
        ({"path": "/World/Chair", "properties": {"roughness": [0.5]}}, "cannot set roughness"),
        ({"path": "/World/Chair", "properties": {"diffuseColor": 0.5}}, "cannot set diffuseColor"),
        ({"path": "/World/Chair", "properties": {}}, "edits one prim's translate, rotate"),
        ({"path": "/World/Chair", "properties": {"roughness": 0.5}}, "bound to no Preview Surface"),
        ({"properties": {"translate": [0, 0, 0]}}, "edits one prim's translate, rotate"),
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


A_LENS_USDA = """#usda 1.0
def Xform "World"
{
    def Sphere "Lens"
    {
        color3f tint = (1, 0.5, 0.25)
        string label = "lens"
    }
}
"""

LENS_ASSET = Asset("5d2b7a90-1c4e-4f3a-8b6d-2e9f0a1c3b57")


@pytest.fixture
def warned(monkeypatch: pytest.MonkeyPatch) -> "list[str]":
    lines: "list[str]" = []
    monkeypatch.setattr(tatolab.scene.log, "warning", lambda message, **attrs: lines.append(message))
    return lines


def a_lens_scene(tmp_path: Path) -> "tuple[Any, ProjectContext, ValueInput, RecordingOutputPin, PrimInputs]":
    lens = tmp_path / "lens.usda"
    lens.write_text(A_LENS_USDA)
    ctx = ProjectContext({LENS_ASSET.asset: lens})
    wired = PrimInputs()
    each_frame, _, overrides, prims = a_scene_node(LENS_ASSET, prim_inputs=wired)
    return each_frame, ctx, overrides, prims, wired


def test_the_scene_declares_prim_inputs_whose_elements_name_a_prim_an_attribute_and_a_number_or_transform():
    (group,) = Scene.pin_groups

    assert group.name == "prim_inputs"
    assert [member.port for member in group.members] == ["prim", "attribute", "value", "transform"]
    declared: "dict[str, Any]" = {member.port: member.pin_declaration for member in group.members}
    assert declared["value"]["pin_type"]["pin_type"] == {"type": "float"}
    assert declared["transform"]["pin_type"]["pin_type"] == {"type": "transform"}
    assert all(slot_input["description"] for slot_input in group.declared["inputs"]), group.declared


def test_a_wired_number_drives_the_prims_attribute_live_and_saves_nothing(
    tmp_path: Path, logged: "list[str]"
):
    each_frame, ctx, overrides, prims, wired = a_lens_scene(tmp_path)
    each_frame(ctx)

    wired.elements = [PrimInput(prim="/World/Lens", attribute="tint", value=0.5)]
    each_frame(ctx)
    wired.elements = [PrimInput(prim="/World/Lens", attribute="tint", value=0.8)]
    each_frame(ctx)
    each_frame(ctx)

    assert [write[-1] for write in prims.writes] == [
        "/World/Lens Sphere",
        "/World/Lens Sphere tint=(0.5, 0.5, 0.5)",
        "/World/Lens Sphere tint=(0.8, 0.8, 0.8)",
    ], "each new number is handed on once"
    assert ctx.contents_reports[-1][-1]["properties"]["tint"] == pytest.approx([0.8] * 3)
    assert overrides.value == "", "a wired number is never written into the override layer"
    assert len(logged) == 1, "a wired number opens no stage again"


def test_wires_into_an_unbound_prims_attributes_named_as_material_inputs_are_in_its_line(
    tmp_path: Path, logged: "list[str]"
):
    each_frame, ctx, _, prims, wired = a_lens_scene(tmp_path)

    wired.elements = [
        PrimInput(prim="/World/Lens", attribute=name, value=0.5) for name in tatolab.scene.MATERIAL_PROPERTIES
    ]
    each_frame(ctx)

    assert prims.writes[-1][-1] == (
        "/World/Lens Sphere diffuseColor=0.5 roughness=0.5 metallic=0.5 opacity=0.5 emissiveColor=0.5"
    ), "even every material input's name, wired on an unbound prim, is an attribute a wire drives"


def test_taking_the_element_out_lets_the_prim_keep_its_own_value(tmp_path: Path, logged: "list[str]"):
    each_frame, ctx, _, prims, wired = a_lens_scene(tmp_path)
    wired.elements = [PrimInput(prim="/World/Lens", attribute="tint", value=0.5)]
    each_frame(ctx)

    wired.elements = []
    each_frame(ctx)
    wired.elements = [PrimInput(prim="/World/Lens", attribute="tint", value=None)]
    each_frame(ctx)

    assert [write[-1] for write in prims.writes] == [
        "/World/Lens Sphere tint=(0.5, 0.5, 0.5)",
        "/World/Lens Sphere",
    ], "an element with no number drives nothing"
    assert ctx.contents_reports[-1][-1]["properties"] == STILL


def test_a_wire_survives_a_change_of_the_overrides(
    tmp_path: Path, logged: "list[str]"
):
    each_frame, ctx, overrides, prims, wired = a_lens_scene(tmp_path)
    wired.elements = [PrimInput(prim="/World/Lens", attribute="tint", value=0.25)]
    each_frame(ctx)

    overrides.value = '#usda 1.0\nover "World"\n{\n    over "Lens"\n    {\n        color3f tint = (0, 1, 0)\n    }\n}\n'
    each_frame(ctx)

    assert len(logged) == 2, "the prims are handed on again"
    assert prims.writes[-1][-1] == "/World/Lens Sphere tint=(0.25, 0.25, 0.25)"


def test_a_change_of_the_overrides_alone_reads_no_scene_file_again(
    tmp_path: Path, logged: "list[str]", monkeypatch: pytest.MonkeyPatch
):
    each_frame, ctx, overrides, prims, _ = a_lens_scene(tmp_path)
    each_frame(ctx)

    def opened_again(*_: Any) -> None:
        raise AssertionError("the scene file was read again")

    monkeypatch.setattr(tatolab.scene, "_OpenedScene", opened_again)
    overrides.value = (
        '#usda 1.0\nover "World"\n{\n    over "Lens"\n    {\n        double3 xformOp:translate = (1, 2, 3)\n'
        '        uniform token[] xformOpOrder = ["xformOp:translate"]\n    }\n}\n'
    )
    each_frame(ctx)
    moved = prims.writes[-1][-1]
    overrides.value = ""
    each_frame(ctx)

    assert moved == "/World/Lens Sphere translate=(1, 2, 3)"
    assert prims.writes[-1][-1] == "/World/Lens Sphere", "undone, the prim is where its file puts it"


def test_a_scene_file_replaced_at_its_path_is_read_at_the_next_change_of_the_overrides(
    tmp_path: Path, logged: "list[str]"
):
    each_frame, ctx, overrides, prims, _ = a_lens_scene(tmp_path)
    each_frame(ctx)
    scene_file = tmp_path / "lens.usda"
    replacing = tmp_path / "replacing.usda"
    replacing.write_text(scene_file.read_text().replace("Lens", "Glass"))
    replacing.replace(scene_file)

    overrides.value = '#usda 1.0\nover "World"\n{\n}\n'
    each_frame(ctx)

    assert prims.writes[-1][-1] == "/World/Glass Sphere"


def test_an_edit_while_a_wire_drives_the_prim_answers_overrides_without_the_wired_number(
    tmp_path: Path, logged: "list[str]"
):
    each_frame, ctx, overrides, prims, wired = a_lens_scene(tmp_path)
    wired.elements = [PrimInput(prim="/World/Lens", attribute="tint", value=0.75)]
    each_frame(ctx)

    answered = ctx.editor({"path": "/World/Lens", "properties": {"translate": [1, 2, 3]}})
    overrides.value = answered["overrides"]
    each_frame(ctx)

    assert "(1, 2, 3)" in answered["overrides"] and "0.75" not in answered["overrides"], answered
    assert prims.writes[-1][-1] == "/World/Lens Sphere translate=(1, 2, 3) tint=(0.75, 0.75, 0.75)"


def test_a_wire_into_an_attribute_no_number_drives_warns_once_and_leaves_the_node_ready(
    tmp_path: Path, logged: "list[str]", warned: "list[str]"
):
    each_frame, ctx, _, prims, wired = a_lens_scene(tmp_path)
    wired.elements = [
        PrimInput(prim="/World/Lens", attribute="label", value=1.0),
        PrimInput(prim="/World/Sofa", attribute="tint", value=1.0),
    ]

    each_frame(ctx)
    each_frame(ctx)

    assert len(warned) == 2, warned
    assert "label of /World/Lens" in warned[0] and "is a string" in warned[0], warned
    assert "no prim at /World/Sofa" in warned[1], warned
    assert prims.writes == [["/World Xform", "/World/Lens Sphere"]]
    assert ctx.not_ready == [] and ctx.ready_reports == 1


def test_an_edit_that_opens_the_stage_again_keeps_the_wired_number_driving_it(
    tmp_path: Path, logged: "list[str]"
):
    each_frame, ctx, overrides, prims, wired = a_lens_scene(tmp_path)
    wired.elements = [PrimInput(prim="/World/Lens", attribute="tint", value=0.5)]
    each_frame(ctx)

    overrides.value = '#usda 1.0\nover "World"\n{\n    over "Lens"\n    {\n        color3f tint = (0, 1, 0)\n    }\n}\n'
    answered = ctx.editor({"path": "/World/Lens", "properties": {"translate": [1, 2, 3]}})
    overrides.value = answered["overrides"]
    each_frame(ctx)

    assert prims.writes[-1][-1] == "/World/Lens Sphere translate=(1, 2, 3) tint=(0.5, 0.5, 0.5)"



def test_a_wire_into_an_attribute_named_translate_leaves_the_prims_place_as_it_is_and_says_which_to_name(
    tmp_path: Path, logged: "list[str]", warned: "list[str]"
):
    room = tmp_path / "room.usda"
    room.write_text(A_ROOM_USDA)
    ctx = ProjectContext({ROOM_ASSET.asset: room})
    wired = PrimInputs()
    each_frame, _, _, _ = a_scene_node(ROOM_ASSET, prim_inputs=wired)
    wired.elements = [PrimInput(prim="/World/Chair", attribute="translate", value=9.0)]

    each_frame(ctx)

    assert ctx.contents_reports[-1][-1]["properties"] == posed([1.0, 0.0, 0.0])
    assert "wired" not in ctx.contents_reports[-1][-1]
    assert warned == [
        "Scene's `prim_inputs` element 0 drives 'translate' of /World/Chair, which its contents do "
        "not show. It is an attribute of its own, not the translate its contents show. To fix: to "
        "set its translate, name `xformOp:translate`"
    ]


def test_a_scene_sends_its_stage_at_every_look_with_its_edits_and_wired_numbers(
    tmp_path: Path, logged: "list[str]"
):
    room = tmp_path / "room.usda"
    room.write_text(A_ROOM_USDA)
    ctx = ProjectContext({ROOM_ASSET.asset: room})
    wired, stage = PrimInputs(), RecordingOutputPin()
    each_frame, _, _, _ = a_scene_node(ROOM_ASSET, prim_inputs=wired, stage=stage)
    each_frame(ctx)
    each_frame(ctx)

    assert stage.writes == [SceneState(str(room)), SceneState(str(room))]

    ctx.editor(MOVE_THE_CHAIR)
    wired.elements = [PrimInput(prim="/World/Chair", attribute="weight", value=2.0)]
    each_frame(ctx)

    sent = stage.writes[-1]
    assert sent.source == str(room)
    assert "(4, 5, 6)" in sent.overrides, "the edit is sent before its value set lands"
    assert sent.driven == (("/World/Chair", "weight", 2.0),)


def test_a_wired_number_that_is_not_finite_warns_and_the_stage_is_still_sent(
    tmp_path: Path, logged: "list[str]", warned: "list[str]"
):
    room = tmp_path / "room.usda"
    room.write_text(A_ROOM_USDA)
    ctx = ProjectContext({ROOM_ASSET.asset: room})
    wired, stage = PrimInputs(), RecordingOutputPin()
    each_frame, _, _, _ = a_scene_node(ROOM_ASSET, prim_inputs=wired, stage=stage)
    wired.elements = [PrimInput(prim="/World/Chair", attribute="weight", value=float("inf"))]
    each_frame(ctx)

    assert any("must be finite" in warning for warning in warned), warned
    assert stage.writes == [SceneState(str(room))]
    assert stage.writes[-1].to_bytes()


def test_a_wired_number_no_shader_can_hold_warns_and_drives_nothing(
    tmp_path: Path, logged: "list[str]", warned: "list[str]"
):
    room = tmp_path / "room.usda"
    room.write_text(A_ROOM_USDA)
    wired, stage = PrimInputs(), RecordingOutputPin()
    each_frame, _, _, _ = a_scene_node(ROOM_ASSET, prim_inputs=wired, stage=stage)
    wired.elements = [PrimInput(prim="/World/Chair", attribute="weight", value=1e39)]
    each_frame(ProjectContext({ROOM_ASSET.asset: room}))

    assert any("must fit a 32-bit float" in warning for warning in warned), warned
    assert stage.writes == [SceneState(str(room))]


def test_a_refused_edit_still_shows_the_overrides_set_from_elsewhere(tmp_path: Path, logged: "list[str]"):
    room = tmp_path / "room.usda"
    room.write_text(A_ROOM_USDA)
    ctx = ProjectContext({ROOM_ASSET.asset: room})
    each_frame, _, overrides, prims = a_scene_node(ROOM_ASSET)
    each_frame(ctx)
    overrides.value = CHAIR_MOVED_OVERRIDES

    with pytest.raises(ValueError, match="cannot set rotate"):
        ctx.editor({"path": "/World/Chair", "properties": {"rotate": [0, 90]}})
    handed_on = len(prims.writes)
    each_frame(ctx)

    assert len(prims.writes) == handed_on + 1
    assert prims.writes[-1] != prims.writes[0]


def test_a_scene_that_cannot_open_sends_no_stage(logged: "list[str]"):
    stage = RecordingOutputPin()
    each_frame, _, _, _ = a_scene_node(None, stage=stage)
    each_frame(ProjectContext({}))

    assert stage.writes == []


def test_a_scene_state_travels_as_bytes_and_refuses_bytes_that_are_not_one():
    state = SceneState(
        "/assets/room.usda",
        '#usda 1.0\nover "World" {}\n',
        (("/World", "tint", 0.5), ("/World/Face", "headTransform", tuple(float(n) for n in range(16)))),
    )

    assert SceneState.from_bytes(state.to_bytes()) == state
    with pytest.raises(ValueError, match="naming its `source`"):
        SceneState.from_bytes(b"[]")


A_PAINTED_ROOM_USDA = """#usda 1.0
def Xform "World"
{
    def Mesh "Wall"
    {
        rel material:binding = </Looks/Painted>
        point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
    }
}

def Scope "Looks"
{
    def Material "Painted"
    {
        token outputs:surface.connect = </Looks/Painted/Surface.outputs:surface>

        def Shader "Surface"
        {
            uniform token info:id = "UsdPreviewSurface"
            color3f inputs:diffuseColor = (0.5, 0.5, 0.5)
            float inputs:roughness.connect = </Looks/Painted/Rough.outputs:r>
            token outputs:surface
        }

        def Shader "Rough"
        {
            uniform token info:id = "UsdUVTexture"
            asset inputs:file = @rough.png@
            float outputs:r
        }
    }
}
"""

PAINTED_ROOM_ASSET = Asset("8e1d4c2a-7b3f-4a9e-b5c6-0d2f1e3a4b68")


def a_painted_room(tmp_path: Path) -> "tuple[Any, ProjectContext, ValueInput, RecordingOutputPin]":
    room = tmp_path / "painted.usda"
    room.write_text(A_PAINTED_ROOM_USDA)
    ctx = ProjectContext({PAINTED_ROOM_ASSET.asset: room})
    each_frame, _, overrides, prims = a_scene_node(PAINTED_ROOM_ASSET)
    each_frame(ctx)
    return each_frame, ctx, overrides, prims


def test_a_bound_prim_reports_its_materials_inputs_and_marks_the_one_a_texture_feeds(
    tmp_path: Path, logged: "list[str]"
):
    _, ctx, _, prims = a_painted_room(tmp_path)

    wall = ctx.contents_reports[-1][1]

    assert wall["path"] == "/World/Wall"
    assert wall["properties"] == {
        **STILL,
        "diffuseColor": [0.5, 0.5, 0.5],
        "roughness": {"texture": "rough.png"},
        "metallic": 0.0,
        "opacity": 1.0,
        "emissiveColor": [0.0, 0.0, 0.0],
    }
    assert wall["also_shows"] == "/Looks/Painted", "the material, by the path a live picture names it by"
    assert prims.writes[-1][1] == "/World/Wall Mesh", "a prim's line leaves its material to its row"


def test_one_edit_turns_scales_and_recolors_a_prim_and_is_answered_as_one_override_layer(
    tmp_path: Path, logged: "list[str]"
):
    each_frame, ctx, overrides, prims = a_painted_room(tmp_path)

    answered = ctx.editor(
        {
            "path": "/World/Wall",
            "properties": {"rotate": [0, 90, 0], "scale": [2, 2, 2], "diffuseColor": [1, 0, 0], "metallic": 1},
        }
    )
    overrides.value = answered["overrides"]
    each_frame(ctx)

    wall = ctx.contents_reports[-1][1]["properties"]
    assert wall["rotate"] == [0.0, 90.0, 0.0]
    assert wall["scale"] == [2.0, 2.0, 2.0]
    assert wall["diffuseColor"] == [1.0, 0.0, 0.0]
    assert wall["metallic"] == 1.0
    assert prims.writes[-1][1] == "/World/Wall Mesh rotate=(0, 90, 0) scale=(2, 2, 2)"
    assert len(logged) == 1, "the edit opens no stage again"


def test_an_edit_with_a_part_the_stage_refuses_makes_none_of_it(tmp_path: Path, logged: "list[str]"):
    each_frame, ctx, overrides, _ = a_painted_room(tmp_path)

    with pytest.raises(ValueError, match="fed by the texture rough.png"):
        ctx.editor({"path": "/World/Wall", "properties": {"translate": [5, 0, 0], "roughness": 0.2}})
    answered = ctx.editor({"path": "/World/Wall", "properties": {"metallic": 0.5}})

    assert "(5, 0, 0)" not in answered["overrides"], answered["overrides"]
    assert "metallic = 0.5" in answered["overrides"]


A_FACE_ANCHOR_USDA = """#usda 1.0
def Xform "World"
{
    def FaceAnchor "Face"
    {
        def Sphere "Nose"
        {
        }
    }
}
"""

FACE_ASSET = Asset("0c3f8a52-6d1e-4b7a-9e2c-5a8d1f4b3e60")


def a_head_transform(centimeters_ahead: float) -> Transform:
    return Transform.from_parts([1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, -centimeters_ahead, 0.0, 0.0, 0.0, 1.0])


def test_a_wired_transform_drives_a_face_anchors_head_transform_over_a_number_and_a_scene_render_reads_it(
    tmp_path: Path, logged: "list[str]"
):
    face = tmp_path / "face.usda"
    face.write_text(A_FACE_ANCHOR_USDA)
    ctx = ProjectContext({FACE_ASSET.asset: face})
    wired, stage = PrimInputs(), RecordingOutputPin()
    each_frame, _, _, prims = a_scene_node(FACE_ASSET, prim_inputs=wired, stage=stage)
    each_frame(ctx)

    head = a_head_transform(40.0)
    wired.elements = [PrimInput(prim="/World/Face", attribute="headTransform", value=0.5, transform=head)]
    each_frame(ctx)

    driven = stage.writes[-1].driven
    assert driven == (("/World/Face", "headTransform", tuple(head.numbers)),)
    assert "headTransform=(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, -40, 0, 0, 0, 1)" in prims.writes[-1][1]
    opened = tatolab.scene.scene_render_opened_stage.OpenedStage(stage.writes[-1])
    opened.follow(stage.writes[-1])
    assert opened.stage.driven_value_of("/World/Face", "headTransform") == list(head.numbers)
    assert not [line for line in logged if "drives no" in line], logged
