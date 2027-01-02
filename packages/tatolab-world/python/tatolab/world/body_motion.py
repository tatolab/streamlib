# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The Body Motion node: how one body of a World moves, as numbers for the rest of the graph."""

from __future__ import annotations

import json
import math
import struct
from collections.abc import Buffer
from dataclasses import dataclass
from typing import Annotated, Callable, Self

from tatolab.sdk import (
    Description,
    Input,
    InputPin,
    OutputPin,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    Transform,
    Vector3,
    named_pin_type,
    node,
)

from .game_rules import Numbers3, Turn, the_path_named

#: A body's numbers: where it is, its turn, its velocity and the force it feels.
_NUMBERS_OF_A_BODY = struct.Struct("<3d4d3dd")


@dataclass(frozen=True)
class MovingBody:
    """One body as it is drawn: where its middle is and how it is turned, a quaternion's x, y, z and
    w, how fast it goes each second, and the force it feels, in g."""

    position: Numbers3
    turn: Turn
    velocity: Numbers3
    g_force: float


@named_pin_type(description="How each body of a World moves: where it is, how fast it goes and the force it feels")
@dataclass(frozen=True)
class BodiesInMotion:
    """Each body a World moves, by its path. It travels as a JSON list of the paths and a line
    feed, then each body's numbers as little-endian 64-bit floats."""

    bodies: "dict[str, MovingBody]"

    @classmethod
    def from_bytes(cls, payload: Buffer) -> Self:
        paths, _, numbers = bytes(payload).partition(b"\n")
        bodies = {
            str(path): MovingBody((x, y, z), (i, j, k, w), (vx, vy, vz), g)
            for path, (x, y, z, i, j, k, w, vx, vy, vz, g) in zip(
                json.loads(paths), _NUMBERS_OF_A_BODY.iter_unpack(numbers), strict=True
            )
        }
        return cls(bodies)

    def to_bytes(self) -> bytes:
        numbers = b"".join(
            _NUMBERS_OF_A_BODY.pack(*each.position, *each.turn, *each.velocity, each.g_force)
            for each in self.bodies.values()
        )
        return json.dumps(list(self.bodies), separators=(",", ":")).encode() + b"\n" + numbers


def _placed(body: MovingBody) -> Transform:
    """A `Transform` that puts something at the body's middle, turned as it is."""
    (x, y, z, w), at = body.turn, body.position
    return Transform((
        1 - 2 * (y * y + z * z), 2 * (x * y - z * w), 2 * (x * z + y * w), at[0],
        2 * (x * y + z * w), 1 - 2 * (x * x + z * z), 2 * (y * z - x * w), at[1],
        2 * (x * z - y * w), 2 * (y * z + x * w), 1 - 2 * (x * x + y * y), at[2],
        0.0, 0.0, 0.0, 1.0,
    ))


@node.meta(
    category="Logic",
    description=(
        "Say how one body of a World moves, so anything in the graph can follow it: a sound by its "
        "`speed`, a graph or a flash by its `g_force`, a light by its `place`. Link a World node's "
        "`motion` to `motion`, and name the body by its path or the last name of it."
    ),
)
@node(execution="continuous")
def BodyMotion(
    *,
    motion: InputPin[
        Annotated[BodiesInMotion, StreamDelivery("newest"), Description("A World node's `motion`")]
    ],
    body: Input[Annotated[str, Description("The body, by its path or its name, such as `Car`")]] = Input(""),
    place: OutputPin[Annotated[Transform, Description("Where its middle is and how it is turned")]],
    velocity: OutputPin[Annotated[Vector3, Description("How far it goes along each axis each second")]],
    speed: OutputPin[Annotated[float, Description("How fast it goes, in the scene's units a second")]],
    g_force: OutputPin[
        Annotated[
            float,
            Description(
                "The force it feels, in g, over the last 20th of a second: 1 at rest on the ground, 0 as it "
                "falls, and many as it crashes; 0 for one physics does not move. A g is 9.81 "
                "of the scene's units a second each second, as in a scene in meters"
            ),
        ]
    ],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Sends on the numbers of the named body each time the World sends its bodies."""
    newest: "BodiesInMotion | None" = None

    def each_look(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal newest
        arrived = motion.read()
        if isinstance(arrived, BodiesInMotion):
            newest = arrived
        if newest is None:
            ctx.report_not_ready("Body Motion has no World. To fix: link a World node's `motion` to `motion`")
            return
        try:
            moving = newest.bodies[the_path_named(body.get().strip(), newest.bodies)]
        except KeyError as why:
            ctx.report_not_ready(f"Body Motion has no body to follow: {why.args[0]}")
            return
        ctx.report_ready()
        place.write(_placed(moving))
        velocity.write(Vector3(*moving.velocity))
        speed.write(math.hypot(*moving.velocity))
        g_force.write(moving.g_force)

    return each_look
