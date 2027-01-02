# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`BodyState`: what a Body node says of the objects it makes collide, the World module's own pin
type."""

from __future__ import annotations

import json
from collections.abc import Buffer
from dataclasses import dataclass
from typing import Any, Literal, Self

from tatolab.sdk import named_pin_type

#: What moves a body: nothing, gravity and what hits it, or the world's rules alone.
type MovedBy = Literal["nothing", "physics", "rules"]

#: The shape a body collides as.
type BodyShape = Literal["box", "sphere", "capsule", "mesh"]

#: The way an object faces, along its own axes.
type Facing = Literal["-z", "+z", "-x", "+x"]


@named_pin_type(
    description="A body: an object of the scene that collides, what moves it, its shape, its mass and its wheels"
)
@dataclass(frozen=True)
class BodyState:
    """An object of the scene as a World collides it, by its path, or each object right under one
    for a path ending in `/*`. With no `size` it is as large as the object.

    `wheels` names the objects under it that it rolls on, by their paths from it, with commas
    between them and `*` for any letters, `brake_lights` those drawn only
    while it brakes, and `held_still` those its World keeps as the scene rests.

    It travels as JSON in the terms of USD's own physics schema."""

    object: str
    moved_by: MovedBy = "physics"
    shape: BodyShape = "box"
    size: "tuple[float, float, float] | None" = None
    mass: float = 1.0
    friction: float = 0.5
    bounce: float = 0.0
    wheels: str = ""
    faces: Facing = "-z"
    brake_lights: str = ""
    held_still: str = ""

    @classmethod
    def from_bytes(cls, payload: Buffer) -> Self:
        packed: Any = json.loads(bytes(payload))
        if not isinstance(packed, dict) or not isinstance(packed.get("prim"), str):
            raise ValueError("a BodyState is one JSON object naming its `prim`")
        size = packed["size"]
        moved_by: MovedBy = "nothing"
        if packed["physics:rigidBodyEnabled"]:
            moved_by = "rules" if packed["physics:kinematicEnabled"] else "physics"
        return cls(
            packed["prim"],
            moved_by,
            packed["shape"],
            None if size is None else (float(size[0]), float(size[1]), float(size[2])),
            float(packed["physics:mass"]),
            float(packed["physics:dynamicFriction"]),
            float(packed["physics:restitution"]),
            str(packed["wheels"]),
            packed["faces"],
            str(packed["brake_lights"]),
            str(packed["held_still"]),
        )

    def to_bytes(self) -> bytes:
        return json.dumps(
            {
                "prim": self.object,
                "shape": self.shape,
                "size": self.size,
                "physics:rigidBodyEnabled": self.moved_by != "nothing",
                "physics:kinematicEnabled": self.moved_by == "rules",
                "physics:mass": self.mass,
                "physics:dynamicFriction": self.friction,
                "physics:restitution": self.bounce,
                "wheels": self.wheels,
                "faces": self.faces,
                "brake_lights": self.brake_lights,
                "held_still": self.held_still,
            },
            separators=(",", ":"),
            allow_nan=False,
        ).encode()
