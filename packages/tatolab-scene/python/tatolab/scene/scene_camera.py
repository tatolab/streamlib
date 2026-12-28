# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The Scene Camera node: adds a camera to the scene on the scene wire and passes the scene on, for a
Scene Render to look through as one of the scene's own."""

from __future__ import annotations

from dataclasses import replace
from typing import Annotated, Callable

from tatolab.sdk import (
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

from .scene_state import AddedCamera, SceneState


def scene_with_the_camera_added(arrived: "SceneState | None", camera: AddedCamera) -> SceneState:
    """The scene `arrived` with `camera` added after what the chain before added, or a scene
    holding `camera` alone where none arrived."""
    scene = arrived if arrived is not None else SceneState("")
    others = tuple(each for each in scene.cameras if each.name != camera.name)
    return replace(scene, cameras=(*others, camera))


@node.meta(
    category="Sources",
    description=(
        "Add a camera to the scene and pass the scene on, for a Scene Render to look through.\n\n"
        "Link a Scene node's `stage`, or a Model's, an Instances node's or a Light's `stage`, to "
        "its `scene`, and its own `stage` on to a Scene Render node. With nothing linked to "
        "`scene`, the scene starts here.\n\n"
        "A Scene Render looks through the scene's own first camera unless its `camera` names "
        "another. This one is under `/AddedCameras`, by the comp's name and the node's: "
        "`/AddedCameras/main_side` for the node `side` of the comp `main`, with `_` for what is no "
        "letter or digit. In a scene without a camera of its own it is looked through unnamed. "
        "Two Scene Render nodes naming two cameras show one scene from both.\n\n"
        "`place_at` moves and turns the camera, and the picture follows on the next frame. A "
        "camera faces down its own -Z with its +Y up, so with nothing in `place_at` it stands at "
        "the origin facing -Z."
    ),
)
@node(execution="continuous")
def SceneCamera(
    *,
    scene: InputPin[
        Annotated[
            SceneState,
            StreamDelivery("newest"),
            Description("The scene the camera stands in; with nothing linked, the scene starts here"),
        ]
    ],
    place_at: Input[
        Annotated[
            Transform | None,
            Description("Where the camera stands and how it is turned; it faces down its own -Z"),
        ]
    ] = Input(None),
    field_of_view: Input[
        Annotated[
            float,
            NumberRange(minimum=1.0, maximum=170.0),
            Description(
                "How much it sees, in degrees: up and down in a picture wider than it is high, "
                "and across in a taller one"
            ),
        ]
    ] = Input(40.0),
    stage: OutputPin[
        Annotated[
            SceneState,
            Description("The scene with this node's camera added, for the next node or a Scene Render"),
        ]
    ],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Sends on as `stage`, at every look, the newest scene arrived on `scene` with this camera
    added."""
    newest: "SceneState | None" = None

    def each_look(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal newest
        arrived = scene.read()
        if isinstance(arrived, SceneState):
            newest = arrived
        placed = place_at.get()
        camera = AddedCamera(
            name=ctx.node_name,
            placement=None if placed is None else tuple(placed.numbers),
            field_of_view=field_of_view.get(),
            node=ctx.node_uuid,
        )
        stage.write(scene_with_the_camera_added(newest, camera))

    return each_look
