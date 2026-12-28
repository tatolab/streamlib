# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The joints and blend shapes of a character a Model node adds or drives, by the names a person
gives them, and the attributes its wires pose and weigh them through."""

from __future__ import annotations

import math
from dataclasses import dataclass, field
from typing import Annotated, Iterable

from tatolab.sdk import Description, Transform

from . import _native
from .scene_state import DrivenAttribute

#: The namespace of the attribute each blend shape's weight is read from, on the mesh or a prim
#: above it, or on its skeleton's animation: `blendShape:jawOpen`.
BLEND_SHAPE_WEIGHT_NAMESPACE = _native.BLEND_SHAPE_WEIGHT_NAMESPACE

#: The namespace of the attribute of a skeleton one of its joints is posed through, relative to
#: its parent, the joint's path with `:` for `/`: `joint:Armature:Hips`.
JOINT_POSE_NAMESPACE = _native.JOINT_POSE_NAMESPACE

#: How many of the names a character has its refusal of another lists.
MOST_NAMES_LISTED = 12


@dataclass(frozen=True)
class PosedJoint:
    """One element of a Model's `joints`: a joint of the object's skeleton and its pose."""

    joint: Annotated[
        str, Description("The joint, by its path in the skeleton, such as `Armature/Hips`.")
    ] = ""
    pose: Annotated[
        Transform | None,
        Description(
            "Where the joint is, relative to the joint above it. With none, it keeps its rest pose."
        ),
    ] = None


@dataclass(frozen=True)
class WeighedBlendShape:
    """One element of a Model's `blend_shapes`: a blend shape of the object and its weight."""

    blend_shape: Annotated[str, Description("The blend shape, by its name, such as `jawOpen`.")] = ""
    weight: Annotated[
        float | None,
        Description("How much of the shape shows: 0 is none of it, 1 all of it. With none, it keeps its own."),
    ] = None


@dataclass(frozen=True)
class Character:
    """Where the object at a path of a stage holds each joint and each blend shape's weight: the
    prims, each by its path under the object, empty for the object itself."""

    joints: "dict[str, list[str]]" = field(default_factory=dict)
    blend_shapes: "dict[str, list[str]]" = field(default_factory=dict)

    @classmethod
    def of(cls, stage: _native.SceneStage, object_path: str) -> "Character":
        found = cls()
        for path, _ in stage.prims():
            if path != object_path and not path.startswith(object_path + "/"):
                continue
            under = path.removeprefix(object_path)
            for attribute, _ in stage.joint_poses_of(path):
                found.joints.setdefault(attribute.removeprefix(f"{JOINT_POSE_NAMESPACE}:"), []).append(under)
            for name, _ in stage.blend_shape_weights_of(path):
                found.blend_shapes.setdefault(name, []).append(under)
        return found


def _has_no(kind: str, name: str, held: "Iterable[str]") -> str:
    names = list(held)
    listed = ", ".join(names[:MOST_NAMES_LISTED]) or "none"
    if len(names) > MOST_NAMES_LISTED:
        listed += f" and {len(names) - MOST_NAMES_LISTED} more"
    return f"its object has no {kind} {name}. To fix: name one of its own: {listed}"


def the_character_driven(
    character: Character, joints: "tuple[PosedJoint, ...]", blend_shapes: "tuple[WeighedBlendShape, ...]"
) -> "tuple[tuple[DrivenAttribute, ...], str | None]":
    """Each attribute of `character` that `joints` and `blend_shapes` drive, a later element
    winning over an earlier one of the same name, and why the first one that drives nothing does
    not."""
    driven: "dict[tuple[str, str], float | tuple[float, ...]]" = {}
    whys: "list[str]" = []
    for joint in joints:
        name = joint.joint.strip().strip("/").replace("/", ":")
        if not name or joint.pose is None:
            continue
        numbers = tuple(float(number) for number in joint.pose.numbers)
        if name not in character.joints:
            whys.append(_has_no("joint", joint.joint, (each.replace(":", "/") for each in character.joints)))
        else:
            for under in character.joints[name]:
                driven[(under, f"{JOINT_POSE_NAMESPACE}:{name}")] = numbers
    for shape in blend_shapes:
        name = shape.blend_shape.strip()
        if not name or shape.weight is None:
            continue
        if character.blend_shapes and name not in character.blend_shapes:
            whys.append(_has_no("blend shape", name, character.blend_shapes))
        elif not math.isfinite(shape.weight):
            whys.append(f"the weight of its blend shape {name} is not finite")
        else:
            # A mesh whose file gives its shapes no weight takes one from the object above it.
            for under in character.blend_shapes.get(name, [""]):
                driven[(under, f"{BLEND_SHAPE_WEIGHT_NAMESPACE}:{name}")] = float(shape.weight)
    return tuple((under, attribute, value) for (under, attribute), value in driven.items()), next(iter(whys), None)
