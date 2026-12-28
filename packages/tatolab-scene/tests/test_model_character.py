# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Model node poses the joints of its object and weighs its blend shapes, whether the object is
a file it adds or a part of the scene, and says which name its object does not have."""

from __future__ import annotations

from pathlib import Path
from typing import Any

import pytest
from a_face_with_arkit_blend_shapes import face_glb
from tatolab.scene.model import Model
from tatolab.scene.posed_character import PosedJoint, WeighedBlendShape
from tatolab.scene.scene_render_opened_stage import OpenedStage
from tatolab.scene.scene_state import SceneState
from tatolab.sdk import Asset, Transform
from test_model_node import ArrivingScenes, NamedProjectContext
from test_scene_character_rows import A_CHARACTER_USDA, A_LEG_USDA
from test_scene_node import RecordingOutputPin, ValueInput, the_animation_pins

SHAPE = Asset("6a1f3c58-9d24-4e7b-8c05-2b7e4d9f1a63")

#: A quarter turn about Z, then a move one down, row by row multiplying a column.
A_BENT_KNEE = (0.0, -1.0, 0.0, 0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0)
THE_KNEE_BENT = PosedJoint("Hip/Knee", Transform(A_BENT_KNEE))


class AModel:
    """A Model node named Dancer that adds `file`, or drives `part` of the scene it is."""

    def __init__(self, file: Path, part: str = "") -> None:
        self.ctx = NamedProjectContext({SHAPE.asset: file}, "Dancer")
        self.joints, self.blend_shapes = ValueInput(()), ValueInput(())
        self.stage = RecordingOutputPin()
        self.each_look: Any = Model.__wrapped__(
            scene=ArrivingScenes(SceneState(str(file)) if part else None),
            shape=ValueInput(None if part else SHAPE), part=ValueInput(part), place_at=ValueInput(None),
            material=ValueInput(None), visible=ValueInput(True),
            joints=self.joints, blend_shapes=self.blend_shapes, stage=self.stage,
            **the_animation_pins(),
        )

    def opened(self) -> OpenedStage:
        """The stage a Scene Render opens from what one look sends on."""
        self.each_look(self.ctx)
        sent = SceneState.from_bytes(self.stage.writes[-1].to_bytes())
        # Held here too, as its scratch folder goes with it.
        self.held = OpenedStage(sent)
        self.held.follow(sent)
        return self.held


@pytest.fixture
def leg(tmp_path: Path) -> Path:
    file = tmp_path / "leg.usda"
    file.write_text(A_LEG_USDA.replace("#usda 1.0", '#usda 1.0\n(\n    defaultPrim = "Character"\n)'))
    return file


@pytest.mark.parametrize("part", ["", "/Character"], ids=["a file it adds", "a part of the scene"])
def test_a_transform_poses_the_joint_it_names_until_it_is_taken_out(leg: Path, part: str):
    dancer = AModel(leg, part)
    skeleton = (part or "/Added/Dancer") + "/Skeleton"
    resting = dict(dancer.opened().stage.joint_poses_of(skeleton))

    dancer.joints.value = (PosedJoint(), PosedJoint("Hip"), THE_KNEE_BENT)
    opened = dancer.opened()

    assert dict(opened.stage.joint_poses_of(skeleton)) == {**resting, "joint:Hip:Knee": list(A_BENT_KNEE)}
    assert dancer.ctx.not_ready == []
    dancer.joints.value = ()
    dancer.each_look(dancer.ctx)
    opened.follow(dancer.stage.writes[-1])
    assert dict(opened.stage.joint_poses_of(skeleton)) == resting


def test_a_number_weighs_the_blend_shape_it_names_where_the_file_holds_its_weight(tmp_path: Path):
    face, character = tmp_path / "face.glb", tmp_path / "character.usda"
    face.write_bytes(face_glb())
    character.write_text(A_CHARACTER_USDA)

    talking = AModel(face)
    talking.blend_shapes.value = (WeighedBlendShape("jawOpen", 0.6),)
    smiling = AModel(character, "/Character")
    smiling.blend_shapes.value = (WeighedBlendShape("smile", 0.2),)

    assert dict(talking.opened().stage.blend_shape_weights_of("/Added/Dancer/Face"))["jawOpen"] == pytest.approx(0.6)
    weights = dict(smiling.opened().stage.blend_shape_weights_of("/Character/Animation"))
    assert weights == pytest.approx({"frown": 0.5, "smile": 0.2})


def test_a_name_the_object_does_not_have_is_said_and_the_others_are_driven(leg: Path):
    dancer = AModel(leg)
    dancer.joints.value = (PosedJoint("Elbow", THE_KNEE_BENT.pose), THE_KNEE_BENT)

    posed = dict(dancer.opened().stage.joint_poses_of("/Added/Dancer/Skeleton"))

    assert posed["joint:Hip:Knee"] == list(A_BENT_KNEE)
    assert dancer.ctx.not_ready == [
        "Model leaves part of its object undriven: its object has no joint Elbow. "
        "To fix: name one of its own: Hip, Hip/Knee"
    ]


def test_a_weight_that_is_not_finite_is_said_and_sent_nowhere(tmp_path: Path):
    face = tmp_path / "face.glb"
    face.write_bytes(face_glb())
    talking = AModel(face)
    talking.blend_shapes.value = (WeighedBlendShape("jawOpen", float("inf")),)

    assert dict(talking.opened().stage.blend_shape_weights_of("/Added/Dancer/Face"))["jawOpen"] == 0.0
    assert "the weight of its blend shape jawOpen is not finite" in talking.ctx.not_ready[0]
