# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Scene's contents rows mark each property a wire drives with the `prim_inputs` element
driving it, and a wire on a name the row shows for something else is warned of, never shown as
that property."""

from __future__ import annotations

from pathlib import Path
from typing import Any

import pytest
from a_face_with_arkit_blend_shapes import ARKIT_BLEND_SHAPES, face_glb
from tatolab.scene import PrimInput
from tatolab.stream import Asset, Transform
from test_scene_node import (
    A_PAINTED_ROOM_USDA,
    A_ROOM_USDA,
    PAINTED_ROOM_ASSET,
    ROOM_ASSET,
    PointsPin,
    PrimInputs,
    ProjectContext,
    a_lens_scene,
    a_scene_node,
    logged,
    warned,
)

__all__ = ["logged", "warned"]


def a_room(tmp_path: Path, usda: str, asset: Asset) -> "tuple[Any, ProjectContext, PrimInputs]":
    room = tmp_path / "room.usda"
    room.write_text(usda)
    ctx = ProjectContext({asset.asset: room})
    wired = PrimInputs()
    each_frame, _, _, _ = a_scene_node(asset, prim_inputs=wired)
    return each_frame, ctx, wired


def test_a_wire_into_a_pose_operation_marks_that_part_of_the_pose_with_its_element(
    tmp_path: Path, logged: "list[str]"
):
    each_frame, ctx, wired = a_room(tmp_path, A_ROOM_USDA, ROOM_ASSET)
    wired.elements = [
        PrimInput(points=PointsPin(), prim="/World/Chair", attribute="label", value=None),
        PrimInput(points=PointsPin(), prim="/World/Chair", attribute="xformOp:translate", value=2.0),
    ]

    each_frame(ctx)

    chair = ctx.contents_reports[-1][-1]
    assert chair["properties"]["translate"] == [2.0, 2.0, 2.0]
    assert chair["wired"] == {"translate": {"input": "prim_inputs", "element": 1}}


def test_a_wire_into_a_pose_operation_the_prim_does_not_list_marks_no_part_of_its_pose(
    tmp_path: Path, logged: "list[str]"
):
    each_frame, ctx, wired = a_room(tmp_path, A_ROOM_USDA, ROOM_ASSET)
    wired.elements = [PrimInput(points=PointsPin(), prim="/World/Chair", attribute="xformOp:scale", value=2.0)]

    each_frame(ctx)

    chair = ctx.contents_reports[-1][-1]
    assert chair["properties"]["scale"] == [1.0, 1.0, 1.0], "an op its order leaves out sets nothing"
    assert "scale" not in chair.get("wired", {})


def test_a_wired_attribute_shown_under_its_own_name_is_marked_with_the_element_that_wins(
    tmp_path: Path, logged: "list[str]"
):
    each_frame, ctx, _, _, wired = a_lens_scene(tmp_path)
    wired.elements = [
        PrimInput(points=PointsPin(), prim="/World/Lens", attribute="tint", value=0.2),
        PrimInput(points=PointsPin(), prim="/World/Lens", attribute="tint", value=0.4),
    ]

    each_frame(ctx)

    lens = ctx.contents_reports[-1][-1]
    assert lens["properties"]["tint"] == pytest.approx([0.4] * 3)
    assert lens["wired"] == {"tint": {"input": "prim_inputs", "element": 1}}


def test_a_wire_on_a_material_inputs_name_is_warned_of_once_and_neither_shown_nor_marked(
    tmp_path: Path, logged: "list[str]", warned: "list[str]"
):
    each_frame, ctx, wired = a_room(tmp_path, A_PAINTED_ROOM_USDA, PAINTED_ROOM_ASSET)
    wired.elements = [PrimInput(points=PointsPin(), prim="/World/Wall", attribute="diffuseColor", value=0.9)]

    each_frame(ctx)
    wired.elements = [PrimInput(points=PointsPin(), prim="/World/Wall", attribute="diffuseColor", value=0.1)]
    each_frame(ctx)

    wall = next(row for row in ctx.contents_reports[-1] if row["path"] == "/World/Wall")
    assert wall["properties"]["diffuseColor"] == pytest.approx([0.5] * 3), "the material's own value"
    assert "wired" not in wall
    assert warned == [
        "Scene's `prim_inputs` element 0 drives 'diffuseColor' of /World/Wall, which its contents "
        "do not show. It is an attribute of its own, not the diffuseColor its contents show. To "
        "fix: to drive its material's diffuseColor, name `/Looks/Painted/Surface` and "
        "`inputs:diffuseColor`"
    ]


def test_a_wire_on_a_material_input_a_texture_feeds_is_warned_of_and_not_marked(
    tmp_path: Path, logged: "list[str]", warned: "list[str]"
):
    each_frame, ctx, wired = a_room(tmp_path, A_PAINTED_ROOM_USDA, PAINTED_ROOM_ASSET)
    wired.elements = [PrimInput(points=PointsPin(), prim="/Looks/Painted/Surface", attribute="inputs:roughness", value=0.9)]

    each_frame(ctx)
    each_frame(ctx)

    rows = {row["path"]: row for row in ctx.contents_reports[-1]}
    assert rows["/World/Wall"]["properties"]["roughness"] == {"texture": "rough.png"}
    assert "roughness" not in rows["/World/Wall"].get("wired", {})
    shader = rows["/Looks/Painted/Surface"]
    assert "inputs:roughness" not in shader.get("wired", {}), "nor on the shader's own row"
    assert "inputs:roughness" not in shader.get("properties", {})
    assert warned == [
        "Scene's `prim_inputs` element 0 drives 'inputs:roughness' of /Looks/Painted/Surface, which "
        "its contents do not show. A texture feeds it, so the number changes nothing. To fix: take "
        "rough.png off its roughness"
    ]


def test_an_element_put_ahead_of_a_driving_one_hands_the_rows_on_again_with_its_new_index(
    tmp_path: Path, logged: "list[str]"
):
    each_frame, ctx, wired = a_room(tmp_path, A_ROOM_USDA, ROOM_ASSET)
    driving = PrimInput(points=PointsPin(), prim="/World/Chair", attribute="xformOp:translate", value=2.0)
    wired.elements = [driving]
    each_frame(ctx)

    wired.elements = [PrimInput(points=PointsPin(), prim="/World/Chair", attribute="label"), driving]
    each_frame(ctx)

    assert ctx.contents_reports[-1][-1]["wired"] == {"translate": {"input": "prim_inputs", "element": 1}}


def test_a_wire_on_the_material_shaders_input_marks_that_input_on_every_prim_bound_to_it(
    tmp_path: Path, logged: "list[str]"
):
    each_frame, ctx, wired = a_room(tmp_path, A_PAINTED_ROOM_USDA, PAINTED_ROOM_ASSET)
    wired.elements = [PrimInput(points=PointsPin(), prim="/Looks/Painted/Surface", attribute="inputs:diffuseColor", value=0.9)]

    each_frame(ctx)

    rows = {row["path"]: row for row in ctx.contents_reports[-1]}
    assert rows["/World/Wall"]["properties"]["diffuseColor"] == pytest.approx([0.9] * 3)
    assert rows["/World/Wall"]["wired"] == {"diffuseColor": {"input": "prim_inputs", "element": 0}}
    assert rows["/Looks/Painted/Surface"]["wired"] == {
        "inputs:diffuseColor": {"input": "prim_inputs", "element": 0}
    }


A_CHARACTER_USDA = """#usda 1.0
def SkelRoot "Character"
{
    def Skeleton "Skeleton"
    {
        rel skel:animationSource = </Character/Animation>
    }

    def SkelAnimation "Animation"
    {
        uniform token[] blendShapes = ["frown", "smile"]
        float[] blendShapeWeights = [0.5, 0.75]
    }

    def Mesh "Face"
    {
        rel skel:skeleton = </Character/Skeleton>
        uniform token[] skel:blendShapes = ["smile"]
        rel skel:blendShapeTargets = [</Character/Face/Smile>]
        point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]

        def BlendShape "Smile"
        {
            uniform vector3f[] offsets = [(0, 0, 3)]
            uniform int[] pointIndices = [2]
        }
    }
}
"""
CHARACTER_ASSET = Asset("5c0f8e2b-3a1d-4f6e-9b7c-2d8a4e6f1c03")


def test_an_animations_row_shows_each_blend_shape_weight_and_marks_the_one_a_wire_drives(
    tmp_path: Path, logged: "list[str]"
):
    each_frame, ctx, wired = a_room(tmp_path, A_CHARACTER_USDA, CHARACTER_ASSET)
    wired.elements = [PrimInput(points=PointsPin(), prim="/Character/Animation", attribute="blendShape:smile", value=0.2)]

    each_frame(ctx)

    animation = next(row for row in ctx.contents_reports[-1] if row["path"] == "/Character/Animation")
    assert animation["properties"]["blendShape:frown"] == pytest.approx(0.5)
    assert animation["properties"]["blendShape:smile"] == pytest.approx(0.2)
    assert animation["wired"] == {"blendShape:smile": {"input": "prim_inputs", "element": 0}}


FACE_ASSET = Asset("9a4e2c71-6b0d-4f83-a5e9-3c1d7b2f8e46")


def test_a_gltf_faces_row_shows_a_weight_for_each_arkit_blend_shape_and_marks_the_wired_one(
    tmp_path: Path, logged: "list[str]"
):
    face = tmp_path / "face.glb"
    face.write_bytes(face_glb())
    ctx = ProjectContext({FACE_ASSET.asset: face})
    wired = PrimInputs()
    each_frame, _, _, _ = a_scene_node(FACE_ASSET, prim_inputs=wired)
    wired.elements = [PrimInput(points=PointsPin(), prim="/Scene/Face", attribute="blendShape:jawOpen", value=0.6)]

    each_frame(ctx)

    face_row = next(row for row in ctx.contents_reports[-1] if row["path"] == "/Scene/Face")
    weights = {name: value for name, value in face_row["properties"].items() if name.startswith("blendShape:")}
    assert list(weights) == [f"blendShape:{name}" for name in ARKIT_BLEND_SHAPES]
    assert weights["blendShape:jawOpen"] == pytest.approx(0.6)
    assert weights["blendShape:eyeBlinkLeft"] == 0.0
    assert face_row["wired"] == {"blendShape:jawOpen": {"input": "prim_inputs", "element": 0}}


A_LEG_USDA = """#usda 1.0
def SkelRoot "Character"
{
    def Skeleton "Skeleton"
    {
        uniform token[] joints = ["Hip", "Hip/Knee"]
        uniform matrix4d[] bindTransforms = [( (1, 0, 0, 0), (0, 1, 0, 0), (0, 0, 1, 0), (0, 0, 0, 1) ), ( (1, 0, 0, 0), (0, 1, 0, 0), (0, 0, 1, 0), (0, -1, 0, 1) )]
        uniform matrix4d[] restTransforms = [( (1, 0, 0, 0), (0, 1, 0, 0), (0, 0, 1, 0), (0, 0, 0, 1) ), ( (1, 0, 0, 0), (0, 1, 0, 0), (0, 0, 1, 0), (0, -1, 0, 1) )]
    }
}
"""
LEG_ASSET = Asset("1e7b3c95-4d2a-4c8f-b6e1-8f3a2d9c5b07")

#: A quarter turn about Z, then a move one down, row by row multiplying a column.
A_BENT_KNEE = (0.0, -1.0, 0.0, 0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0)


def test_a_skeletons_row_shows_each_joints_pose_and_marks_the_one_a_transform_poses(
    tmp_path: Path, logged: "list[str]"
):
    each_frame, ctx, wired = a_room(tmp_path, A_LEG_USDA, LEG_ASSET)
    wired.elements = [
        PrimInput(points=PointsPin(), prim="/Character/Skeleton", attribute="joint:Hip:Knee", transform=Transform(A_BENT_KNEE))
    ]

    each_frame(ctx)

    skeleton = next(row for row in ctx.contents_reports[-1] if row["path"] == "/Character/Skeleton")
    assert skeleton["properties"]["joint:Hip"] == pytest.approx(
        [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]
    )
    assert skeleton["properties"]["joint:Hip:Knee"] == pytest.approx(list(A_BENT_KNEE))
    assert skeleton["wired"] == {"joint:Hip:Knee": {"input": "prim_inputs", "element": 0}}
