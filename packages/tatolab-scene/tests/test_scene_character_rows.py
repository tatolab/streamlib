# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Scene's contents rows show a character's blend shape weights and its joints' poses."""

from __future__ import annotations

from pathlib import Path
from typing import Any

import pytest
from a_face_with_arkit_blend_shapes import ARKIT_BLEND_SHAPES, face_glb
from tatolab.sdk import Asset
from test_scene_node import ProjectContext, a_scene_node, logged

__all__ = ["logged"]


def a_room(tmp_path: Path, usda: str, asset: Asset) -> "tuple[Any, ProjectContext]":
    room = tmp_path / "room.usda"
    room.write_text(usda)
    ctx = ProjectContext({asset.asset: room})
    each_frame, _, _, _ = a_scene_node(asset)
    return each_frame, ctx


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


def test_an_animations_row_shows_each_blend_shape_weight(
    tmp_path: Path, logged: "list[str]"
):
    each_frame, ctx = a_room(tmp_path, A_CHARACTER_USDA, CHARACTER_ASSET)

    each_frame(ctx)

    animation = next(row for row in ctx.contents_reports[-1] if row["path"] == "/Character/Animation")
    assert animation["properties"]["blendShape:frown"] == pytest.approx(0.5)
    assert animation["properties"]["blendShape:smile"] == pytest.approx(0.75)


FACE_ASSET = Asset("9a4e2c71-6b0d-4f83-a5e9-3c1d7b2f8e46")


def test_a_gltf_faces_row_shows_a_weight_for_each_arkit_blend_shape(
    tmp_path: Path, logged: "list[str]"
):
    face = tmp_path / "face.glb"
    face.write_bytes(face_glb())
    ctx = ProjectContext({FACE_ASSET.asset: face})
    each_frame, _, _, _ = a_scene_node(FACE_ASSET)

    each_frame(ctx)

    face_row = next(row for row in ctx.contents_reports[-1] if row["path"] == "/Scene/Face")
    weights = {name: value for name, value in face_row["properties"].items() if name.startswith("blendShape:")}
    assert list(weights) == [f"blendShape:{name}" for name in ARKIT_BLEND_SHAPES]
    assert weights["blendShape:eyeBlinkLeft"] == 0.0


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


def test_a_skeletons_row_shows_each_joints_pose(
    tmp_path: Path, logged: "list[str]"
):
    each_frame, ctx = a_room(tmp_path, A_LEG_USDA, LEG_ASSET)

    each_frame(ctx)

    skeleton = next(row for row in ctx.contents_reports[-1] if row["path"] == "/Character/Skeleton")
    assert skeleton["properties"]["joint:Hip"] == pytest.approx(
        [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]
    )
    assert skeleton["properties"]["joint:Hip:Knee"] == pytest.approx(
        [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]
    )
