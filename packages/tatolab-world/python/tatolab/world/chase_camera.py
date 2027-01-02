# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The Chase Camera node: a camera that follows a body of a World."""

from __future__ import annotations

import json
from collections.abc import Buffer
from dataclasses import asdict, dataclass
from typing import Annotated, Callable, Self

from tatolab.sdk import (
    Description,
    Input,
    NumberRange,
    NumberUnit,
    OutputPin,
    RuntimeContextLimitedAccess,
    named_pin_type,
    node,
)


@named_pin_type(description="A camera that follows a body of a World: the body, and from how far and how closely")
@dataclass(frozen=True)
class ChaseCameraState:
    """A Chase Camera node's camera, as a World places it in the scene it passes on, by the node's
    `name` and its UUID, `node`. Lengths are the scene's units. It travels as JSON."""

    name: str
    node: str
    body: str
    behind: float = 6.0
    above: float = 2.2
    looks_above: float = 1.0
    swings_in: float = 0.35
    field_of_view: float = 50.0

    @classmethod
    def from_bytes(cls, payload: Buffer) -> Self:
        packed = json.loads(bytes(payload))
        if not isinstance(packed, dict):
            raise ValueError("a ChaseCameraState is one JSON object")
        return cls(**packed)

    def to_bytes(self) -> bytes:
        return json.dumps(asdict(self), separators=(",", ":"), allow_nan=False).encode()


@node.meta(
    category="Logic",
    description=(
        "Follow a body of a World with a camera. Link its `camera` to one of a World node's "
        "`cameras`; the World adds the camera to the scene on its `stage`.\n\n"
        "A Scene Render looks through it where its `camera` names it: `/AddedCameras/main_chase` for "
        "the node `chase` of the comp `main`. Two of them on two bodies, and a Scene Render for each, "
        "show one world to two players.\n\n"
        "`body` is the body's path or the last name of it, as in `world.bodies`. The camera stands "
        "`behind` the way the body `faces`, `above` its middle, and swings around after it as it "
        "turns. It cuts to the body where the body is put somewhere else, and comes nearer where a body "
        "nothing moves, such as a wall, is in its way."
    ),
)
@node(execution="continuous")
def ChaseCamera(
    *,
    body: Input[
        Annotated[str, Description("The body it follows, by its path or its name, such as `Car`")]
    ] = Input(""),
    behind: Input[
        Annotated[float, NumberRange(minimum=0.1), Description("How far behind the body it is, in the scene's units")]
    ] = Input(6.0),
    above: Input[Annotated[float, Description("How far above the body's middle it is")]] = Input(2.2),
    looks_above: Input[
        Annotated[float, Description("How far above the body's middle it looks at")]
    ] = Input(1.0),
    swings_in: Input[
        Annotated[
            float,
            NumberRange(minimum=0.0),
            NumberUnit("s"),
            Description("About how long it takes to swing after a body that turns; 0 is at once"),
        ]
    ] = Input(0.35),
    field_of_view: Input[
        Annotated[
            float,
            NumberRange(minimum=1.0, maximum=170.0),
            Description("How much it sees along the shorter side of the picture, in degrees"),
        ]
    ] = Input(50.0),
    camera: OutputPin[Annotated[ChaseCameraState, Description("The camera, for a World node's `cameras`")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Sends the camera its inputs describe, at every look."""

    def each_look(ctx: RuntimeContextLimitedAccess) -> None:
        camera.write(
            ChaseCameraState(
                ctx.node_name,
                ctx.node_uuid,
                body.get().strip(),
                behind.get(),
                above.get(),
                looks_above.get(),
                swings_in.get(),
                field_of_view.get(),
            )
        )

    return each_look
