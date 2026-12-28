# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The Light node: adds a light to the scene on the scene wire and passes the scene on.

Scene Render reads the light as one of the scene's own, the USD light of its kind, so it shades,
casts its soft shadow and costs what the same light in the scene file does.
"""

from __future__ import annotations

import os
from dataclasses import replace
from typing import Annotated, Callable, Literal

from tatolab.sdk import (
    Asset,
    AssetMedia,
    Color,
    Description,
    Input,
    InputPin,
    NumberRange,
    OutputPin,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    Transform,
    node,
)

from .scene_state import AddedLight, SceneState

#: The smallest side of a light, in the scene's units: one with no size has no face to shine from.
SMALLEST_SIZE = 0.001


def linear_light_of(color: Color) -> "tuple[float, float, float]":
    """`color`, sRGB as a Color holds it, as linear red, green and blue."""

    def linear(value: float) -> float:
        value = max(value, 0.0)
        return value / 12.92 if value <= 0.04045 else ((value + 0.055) / 1.055) ** 2.4

    return linear(color.red), linear(color.green), linear(color.blue)


def scene_with_the_light_added(arrived: "SceneState | None", light: AddedLight) -> SceneState:
    """The scene `arrived` with `light` added after what the chain before added, or a scene
    holding `light` alone where none arrived."""
    scene = arrived if arrived is not None else SceneState("")
    others = tuple(each for each in scene.lights if each.name != light.name)
    return replace(scene, lights=(*others, light))


@node.meta(
    category="Sources",
    description=(
        "Add a light to the scene and pass the scene on: a distant light such as the sun, a "
        "sphere, a spot, a rect or disk panel, or a dome of light all around, each a USD light "
        "drawn as one in the scene file is, with the same soft shadow.\n\n"
        "Link a Scene node's `stage`, or a Model's, an Instances node's or another Light's "
        "`stage`, to its `scene`, and its own `stage` on to a Scene Render node. With nothing "
        "linked to `scene`, the scene starts here.\n\n"
        "`place_at` moves and turns the light, and its shadow follows on the next frame. A "
        "light faces down its own -Z, so with nothing in `place_at` it sits at the origin "
        "facing -Z; where a distant or dome light stands makes no difference, only how it is "
        "turned. A light gives off the same light whatever its size: a larger one casts softer "
        "shadows. `image` lights the scene from a sky's latlong HDRI through a dome light, or "
        "is what a rect light shows across its face. A scene is lit from the image of one dome, "
        "the first that has one."
    ),
)
@node(execution="continuous")
def Light(
    *,
    scene: InputPin[
        Annotated[
            SceneState,
            StreamDelivery("newest"),
            Description("The scene to light; with nothing linked, the scene starts here"),
        ]
    ],
    kind: Input[
        Annotated[
            Literal["distant", "sphere", "spot", "rect", "disk", "dome"],
            Description("What kind of light it is"),
        ]
    ] = Input("distant"),
    place_at: Input[
        Annotated[
            Transform | None,
            Description("Where the light is and how it is turned; it faces down its own -Z"),
        ]
    ] = Input(None),
    color: Input[Annotated[Color, Description("The light's color")]] = Input(Color(1.0, 1.0, 1.0)),
    intensity: Input[
        Annotated[float, NumberRange(minimum=0.0), Description("How bright the light is")]
    ] = Input(1.0),
    size: Input[
        Annotated[
            float,
            NumberRange(minimum=SMALLEST_SIZE),
            Description(
                "How wide a sphere, spot, disk or rect light is, in the scene's units; a larger "
                "light casts softer shadows"
            ),
        ]
    ] = Input(1.0),
    height: Input[
        Annotated[
            float | None,
            NumberRange(minimum=SMALLEST_SIZE),
            Description("How tall a rect light is; with none, as tall as it is wide"),
        ]
    ] = Input(None),
    angle: Input[
        Annotated[
            float,
            NumberRange(minimum=0.0, maximum=180.0),
            Description(
                "How wide across the sky a distant light is seen, in degrees: the sun's 0.53. A "
                "wider one casts softer shadows"
            ),
        ]
    ] = Input(0.53),
    cone_angle: Input[
        Annotated[
            float,
            NumberRange(minimum=0.0, maximum=179.0),
            Description("How far to each side of the way it faces a spot shines, in degrees"),
        ]
    ] = Input(30.0),
    cone_softness: Input[
        Annotated[
            float,
            NumberRange(minimum=0.0, maximum=1.0),
            Description("How much of a spot's cone fades out toward its edge"),
        ]
    ] = Input(0.0),
    shadow: Input[Annotated[bool, Description("Whether what it lights casts a shadow")]] = Input(True),
    shadow_softness: Input[
        Annotated[
            float,
            NumberRange(minimum=0.0),
            Description("How soft its shadow's edges are: 1 as its size makes them, 0 for hard ones"),
        ]
    ] = Input(1.0),
    image: Input[
        Annotated[
            Asset,
            AssetMedia("image"),
            Description("The latlong HDRI a dome lights the scene from, or what a rect light shows"),
        ]
        | None
    ] = Input(None),
    visible: Input[Annotated[bool, Description("Whether the light is on")]] = Input(True),
    stage: OutputPin[
        Annotated[
            SceneState,
            Description("The scene with this node's light added, for the next node or a Scene Render"),
        ]
    ],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Sends on as `stage`, at every look, the newest scene arrived on `scene` with this light
    added. A light whose image cannot be found is added without it."""
    newest: "SceneState | None" = None
    not_ready: "str | None" = None

    def the_image(ctx: RuntimeContextLimitedAccess) -> "tuple[str | None, str | None]":
        """The path of the light's image, and why it is lit without one it names."""
        picked = image.get()
        if picked is None or kind.get() not in ("dome", "rect"):
            return None, None
        try:
            path = ctx.asset_content_path(picked.asset, picked.from_project)
        except (LookupError, ValueError) as why:
            return None, f"its image is not in the project: {why}"
        if not os.path.isfile(path):
            return None, "its image's file is missing. To fix: import it again or pick another"
        return path, None

    def each_look(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal newest, not_ready
        arrived = scene.read()
        if isinstance(arrived, SceneState):
            newest = arrived
        placed = place_at.get()
        tall = height.get()
        path, why = the_image(ctx)
        light = AddedLight(
            name=ctx.node_name,
            kind=kind.get(),
            placement=None if placed is None else tuple(placed.numbers),
            visible=visible.get(),
            color=linear_light_of(color.get()),
            intensity=intensity.get(),
            width=size.get(),
            height=size.get() if tall is None else tall,
            angle=angle.get(),
            cone_angle=cone_angle.get(),
            cone_softness=cone_softness.get(),
            casts_shadow=shadow.get(),
            shadow_softness=shadow_softness.get(),
            image=path,
            node=ctx.node_uuid,
        )
        stage.write(scene_with_the_light_added(newest, light))
        if why != not_ready:
            if why is None:
                ctx.report_ready()
            else:
                ctx.report_not_ready(f"Light shines without its image: {why}")
            not_ready = why

    return each_look
