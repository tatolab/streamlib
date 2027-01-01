# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The Particles node: adds rain, snow, steam, dust or sparks to the scene on the scene wire and passes the
scene on. Scene Render draws them, each lit where it is by the scene's lights."""

from __future__ import annotations

from dataclasses import replace
from typing import Annotated, Callable

from tatolab.sdk import (
    Color,
    Description,
    Input,
    InputPin,
    NumberRange,
    OutputPin,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    Transform,
    Vector3,
    node,
)

from .light import linear_light_of
from .scene_render_particles_numbers import MOST_PARTICLES
from .scene_state import AddedParticles, SceneState


def scene_with_the_particles_added(arrived: "SceneState | None", particles: AddedParticles) -> SceneState:
    """The scene `arrived` with `particles` added after what the chain before added, or a scene holding
    them alone where none arrived."""
    scene = arrived if arrived is not None else SceneState("")
    others = tuple(each for each in scene.particles if each.name != particles.name)
    return replace(scene, particles=(*others, particles))


@node.meta(
    category="Sources",
    description=(
        "Add particles to the scene and pass the scene on: rain with its splashes, snow, steam, dust or "
        "sparks, each lit where it is by the scene's lights and in their shadows.\n\n"
        "Link a Scene node's `stage`, or another node's of the scene wire, to its `scene`, and its own "
        "`stage` on to a Scene Render node. The inputs start as rain.\n\n"
        "Particles are born all through a box, `area` wide, tall and deep, live for `lifetime`, and are "
        "born again. The box stands around the camera, so weather is wherever the camera goes, or with "
        "`around_the_camera` off where `place_at` puts it: a few large, soft ones over a manhole are its "
        "steam. `stretch` draws each along its way, as a shutter left open does.\n\n"
        "Scene Render draws the particles of up to 8 nodes, over its finished light and only for its own "
        "camera, not in the Scene view. Surfaces hide them, and on a GPU that traces rays what falls is kept "
        "off what stands under a roof. They are not seen in reflections and cast no shadows."
    ),
)
@node(execution="continuous")
def Particles(
    *,
    scene: InputPin[
        Annotated[
            SceneState,
            StreamDelivery("newest"),
            Description("The scene to add them to; with nothing linked, the scene starts here"),
        ]
    ],
    place_at: Input[
        Annotated[
            Transform | None,
            Description("Where the box they are born in stands and how it is turned; it moves and turns their way too"),
        ]
    ] = Input(None),
    area: Input[Annotated[Vector3, Description("How wide, tall and deep the box is, in the scene's units")]] = Input(
        Vector3(16.0, 8.0, 16.0)
    ),
    around_the_camera: Input[
        Annotated[bool, Description("Whether the box stands around the camera, and they fill the air wherever it goes")]
    ] = Input(True),
    count: Input[
        Annotated[int, NumberRange(minimum=0, maximum=MOST_PARTICLES), Description("How many there are at once")]
    ] = Input(6000),
    lifetime: Input[
        Annotated[float, NumberRange(minimum=0.01), Description("How long each lives, in seconds")]
    ] = Input(1.0),
    velocity: Input[
        Annotated[Vector3, Description("How far each moves a second as it is born, in the box's own axes")]
    ] = Input(Vector3(0.3, -8.0, 0.0)),
    spread: Input[
        Annotated[float, NumberRange(minimum=0.0), Description("How much faster some move than that, any way")]
    ] = Input(0.4),
    pull: Input[
        Annotated[Vector3, Description("How much their speed changes each second: gravity, or the lift of warm air")]
    ] = Input(Vector3(0.0, 0.0, 0.0)),
    swirl: Input[
        Annotated[float, NumberRange(minimum=0.0), Description("How far each strays from its way as it moves")]
    ] = Input(0.0),
    size: Input[Annotated[float, NumberRange(minimum=0.0), Description("How wide each is as it is born")]] = Input(0.004),
    size_at_end: Input[
        Annotated[
            float | None,
            NumberRange(minimum=0.0),
            Description("How wide each has grown by the end of its life; with none, as wide as it began"),
        ]
    ] = Input(None),
    stretch: Input[
        Annotated[float, NumberRange(minimum=0.0), Description("How many seconds of its way each is drawn along")]
    ] = Input(0.02),
    softness: Input[
        Annotated[
            float,
            NumberRange(minimum=0.0, maximum=1.0),
            Description("0 for a drop or a flake; above it a puff that fades into surfaces within that share of its width"),
        ]
    ] = Input(0.0),
    color: Input[Annotated[Color, Description("The color each sends light on in")]] = Input(Color(1.0, 1.0, 1.0)),
    opacity: Input[
        Annotated[float, NumberRange(minimum=0.0, maximum=1.0), Description("How much each hides of what is behind it")]
    ] = Input(0.35),
    glow: Input[
        Annotated[float, NumberRange(minimum=0.0), Description("How bright each is of itself, as a spark is")]
    ] = Input(0.0),
    onward: Input[
        Annotated[
            float,
            NumberRange(minimum=0.0, maximum=0.95),
            Description("How much of the light goes on the way it came, so that they are brightest before a light: 0 evenly"),
        ]
    ] = Input(0.6),
    splashes: Input[
        Annotated[
            float,
            NumberRange(minimum=0.0),
            Description("How many splashes there are on each square unit each second, where the picture shows what faces up"),
        ]
    ] = Input(40.0),
    splash_size: Input[Annotated[float, NumberRange(minimum=0.0), Description("How wide a splash is")]] = Input(0.05),
    ripples: Input[
        Annotated[
            float,
            NumberRange(minimum=0.0, maximum=1.0),
            Description("How steeply rings run out from the splashes over what mirrors, such as a puddle; Scene Render's reflections show them"),
        ]
    ] = Input(0.5),
    stopped_by_roofs: Input[
        Annotated[
            bool,
            Description("Whether what falls stays off what something solid stands over, such as an awning; from a box that stays in place, only what is between them and its top counts"),
        ]
    ] = Input(True),
    visible: Input[Annotated[bool, Description("Whether they are drawn")]] = Input(True),
    stage: OutputPin[
        Annotated[
            SceneState,
            Description("The scene with these particles added, for the next node or a Scene Render"),
        ]
    ],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Sends on as `stage`, at every look, the newest scene arrived on `scene` with these particles."""
    newest: "SceneState | None" = None

    def three(pin: "Input[Vector3]") -> "tuple[float, float, float]":
        held = pin.get()
        return held.x, held.y, held.z

    def each_look(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal newest
        arrived = scene.read()
        if isinstance(arrived, SceneState):
            newest = arrived
        placed, at_end = place_at.get(), size_at_end.get()
        shown = visible.get()
        stage.write(
            scene_with_the_particles_added(
                newest,
                AddedParticles(
                    name=ctx.node_name,
                    placement=None if placed is None else tuple(placed.numbers),
                    area=three(area),
                    around_the_camera=around_the_camera.get(),
                    count=count.get() if shown else 0,
                    lifetime=lifetime.get(),
                    velocity=three(velocity),
                    spread=spread.get(),
                    pull=three(pull),
                    swirl=swirl.get(),
                    size=size.get(),
                    size_at_end=size.get() if at_end is None else at_end,
                    stretch=stretch.get(),
                    softness=softness.get(),
                    color=linear_light_of(color.get()),
                    opacity=opacity.get(),
                    glow=glow.get(),
                    onward=onward.get(),
                    splashes=splashes.get() if shown else 0.0,
                    splash_size=splash_size.get(),
                    ripples=ripples.get(),
                    stopped_by_roofs=stopped_by_roofs.get(),
                    node=ctx.node_uuid,
                ),
            )
        )

    return each_look
