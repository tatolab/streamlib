# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The Body node: makes an object of the scene collide in a World."""

from __future__ import annotations

from typing import Annotated, Callable, Literal

from tatolab.sdk import (
    Description,
    Input,
    NumberRange,
    NumberUnit,
    OutputPin,
    RuntimeContextLimitedAccess,
    Vector3,
    node,
)

from .body_state import BodyState


@node.meta(
    category="Logic",
    description=(
        "Make an object of the scene a body that collides. Link its `body` to one of a World "
        "node's `bodies`.\n\n"
        "`object` is the object's path in the scene, such as `/World/Crate`, or `/Added/Car` for "
        "what a Model node named Car adds. End it with `/*`, as in `/World/Crates/*`, to make each "
        "object drawn right under that one a body of its own.\n\n"
        "A body moved by `physics` falls, is pushed and tumbles; by `nothing`, such as the ground "
        "or a wall, it stays where it is for others to hit; by `rules`, such as a lift, it goes "
        "only where the World's rules put it and pushes others out of its way.\n\n"
        "It collides as a `shape` as large as the object, or of `size`. Its `mass`, `friction` and "
        "`bounce` change as the World runs; any other change starts the World over."
    ),
)
@node(execution="continuous")
def Body(
    *,
    object: Input[
        Annotated[
            str,
            Description(
                "The object, by its path in the scene, such as `/World/Crate`, or `/World/Crates/*` "
                "for each one under it"
            ),
        ]
    ] = Input(""),
    moved_by: Input[
        Annotated[
            Literal["nothing", "physics", "rules"],
            Description("What moves it: nothing, gravity and hits, or the World's rules alone"),
        ]
    ] = Input("physics"),
    shape: Input[
        Annotated[
            Literal["box", "sphere", "capsule"],
            Description("What it collides as; a capsule stands along the object's own Y"),
        ]
    ] = Input("box"),
    size: Input[
        Annotated[
            Vector3 | None,
            Description("How large it is along each of its axes, in the scene's units; with none, as the object is"),
        ]
    ] = Input(None),
    mass: Input[
        Annotated[float, NumberRange(minimum=0.001), NumberUnit("kg"), Description("How heavy it is")]
    ] = Input(1.0),
    friction: Input[
        Annotated[float, NumberRange(minimum=0.0), Description("How much it grips: 0 slides as ice, 1 holds as rubber")]
    ] = Input(0.5),
    bounce: Input[
        Annotated[float, NumberRange(minimum=0.0), Description("How much it bounces back: 0 not at all, 1 as fast as it came")]
    ] = Input(0.0),
    body: OutputPin[Annotated[BodyState, Description("The body, for a World node's `bodies`")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Sends the body its inputs describe, at every look."""

    def each_look(ctx: RuntimeContextLimitedAccess) -> None:
        del ctx
        given = size.get()
        body.write(
            BodyState(
                object.get().strip(),
                moved_by.get(),
                shape.get(),
                None if given is None else (given.x, given.y, given.z),
                mass.get(),
                friction.get(),
                bounce.get(),
            )
        )

    return each_look
