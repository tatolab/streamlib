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
        "what a Model node named Car adds. With `*` in its last name, which stands for any letters, each "
        "object it fits is a body of its own: `/World/Crates/*` for all drawn right under that one, "
        "`/World/Crate*` for `/World/Crate1` and `/World/Crate2`.\n\n"
        "A body moved by `physics` falls, is pushed and tumbles; by `nothing`, such as the ground "
        "or a wall, it stays where it is for others to hit; by `rules`, such as a lift, it goes "
        "only where the World's rules put it and pushes others out of its way.\n\n"
        "To make a car, name its `wheels`, objects under it, such as `Wheel0, Wheel1` or `Wheel*`, "
        "and the way it `faces`. Each stands on a spring, rolls and grips, those in front steer, and "
        "the World's rules drive it: `world.bodies[\"Car\"].drive(force=6000, steer=0.3)`. "
        "Its `brake_lights`, such as `Body/Brakes*`, are drawn while it brakes "
        "and shrink to a speck at their own origins while it does not, so keep those inside the body.\n\n"
        "Name the objects under it that the scene's own animation moves, such as a car's rocking `Body`, in "
        "`held_still`, and they stay on it as the scene rests while the World moves it.\n\n"
        "It collides as a `shape` as large as the object, or of `size`. A `mesh` is the object's own "
        "triangles, such as a road with its curbs. Its `mass`, `friction` and "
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
                "for each one under it, or `/World/Crate*`"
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
            Literal["box", "sphere", "capsule", "mesh"],
            Description(
                "What it collides as; a capsule stands along the object's own Y, and a mesh is the object's "
                "own triangles, for what physics does not move"
            ),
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
    wheels: Input[
        Annotated[
            str,
            Description(
                "The objects it rolls on, by their paths from it with commas between, such as `Wheel*`; "
                "empty for a body without wheels"
            ),
        ]
    ] = Input(""),
    faces: Input[
        Annotated[
            Literal["-z", "+z", "-x", "+x"],
            Description("The way its front faces, along its own axes, its own Y up, for its wheels and a Chase Camera"),
        ]
    ] = Input("-z"),
    brake_lights: Input[
        Annotated[
            str,
            Description(
                "The objects drawn only while it brakes, as large as the scene ever has them, by their paths "
                "from it with commas between, such as `Body/Brakes*`; empty for none"
            ),
        ]
    ] = Input(""),
    held_still: Input[
        Annotated[
            str,
            Description(
                "The objects under it that keep still on it while the World runs, whatever the scene's animation "
                "does, by their paths from it with commas between, such as `Body`; empty for none"
            ),
        ]
    ] = Input(""),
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
                wheels.get().strip(),
                faces.get(),
                brake_lights.get().strip(),
                held_still.get().strip(),
            )
        )

    return each_look
