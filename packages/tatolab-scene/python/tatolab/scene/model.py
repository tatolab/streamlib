# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The Model node: adds a file's object to the scene on the scene wire and passes the scene on.

A Model takes the scene a Scene node, or another Model, sends, adds its Shape, a USD, USDZ,
glTF or GLB file from the project's assets, placed by Place at and drawn while Visible, and sends
the scene on, so Scene Render at the end of the chain draws every object the chain added with
the scene's own, through the same draw path, lights and shadows. With nothing wired into its
Scene, the scene starts at the Model.
"""

from __future__ import annotations

from typing import Annotated, Callable

from tatolab.stream import (
    Asset,
    AssetMedia,
    Description,
    Input,
    InputPin,
    OutputPin,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    Transform,
    log,
    node,
)

from .scene_state import AddedObject, SceneState

#: How often a Model looks at what it adds and sends the scene on, in milliseconds.
MODEL_INTERVAL_MS = 50


def placement_of(place_at: Transform) -> "tuple[float, ...]":
    """`place_at`, which multiplies a column, as the 16 numbers of a USD matrix4d, which
    multiplies a row: the same transform, its rows and columns swapped."""
    numbers = place_at.numbers
    return tuple(numbers[column * 4 + row] for row in range(4) for column in range(4))


def scene_with_the_object_added(
    arrived: "SceneState | None", added: "AddedObject | None"
) -> SceneState:
    """The scene `arrived` with `added` added after what the chain before added, or a scene
    holding `added` alone where none arrived; `arrived` as it is where nothing is added."""
    scene = arrived if arrived is not None else SceneState("")
    if added is None:
        return scene
    others = tuple(object_ for object_ in scene.added if object_.name != added.name)
    return SceneState(scene.source, scene.overrides, scene.driven, (*others, added))


@node.meta(
    category="Sources",
    description=(
        "Add a 3D object from a file to the scene and pass the scene on. Pick a .usd, .usda, "
        ".usdc, .usdz, .gltf or .glb file you imported in its `shape` input; its default prim "
        "is added under `/Added`, named for this node, placed by `place_at` and drawn while "
        "`visible`.\n\n"
        "Link a Scene node's `stage`, or another Model's `stage`, to its `scene`, and its own "
        "`stage` to the next Model or to a Scene Render node, which draws every object the "
        "chain added with the scene's own, lit and shadowed as they are. With nothing linked "
        "to `scene`, the scene starts here."
    ),
)
@node(execution="continuous", interval_ms=MODEL_INTERVAL_MS)
def Model(
    *,
    scene: InputPin[
        Annotated[
            SceneState,
            StreamDelivery("newest"),
            Description("The scene to add to; with nothing linked, the scene starts here"),
        ]
    ],
    shape: Input[Annotated[Asset, AssetMedia("scene")] | None] = Input(None),
    place_at: Input[
        Annotated[Transform, Description("Where the object is placed in the scene")]
    ] = Input(Transform.identity()),
    visible: Input[Annotated[bool, Description("Whether the object is drawn")]] = Input(True),
    stage: OutputPin[
        Annotated[
            SceneState,
            Description("The scene with this node's object added, for the next Model or a Scene Render"),
        ]
    ],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Sends on as `stage`, at every look, the newest scene arrived on `scene` with `shape` added, placed
    by `place_at` and drawn while `visible`; the scene arrived as it is while no shape is
    picked, and the object alone while no scene is linked."""
    newest: "SceneState | None" = None
    warned: "set[str]" = set()

    def the_object(ctx: RuntimeContextLimitedAccess) -> "AddedObject | None":
        name = ctx.node_name
        picked = shape.get()
        if picked is None:
            return None
        try:
            path = ctx.asset_content_path(picked.asset, picked.from_project)
        except (LookupError, ValueError) as why:
            if str(why) not in warned:
                warned.add(str(why))
                log.warning(f"Model {name!r} adds nothing: {why}")
            return None
        return AddedObject(name, path, placement_of(place_at.get()), visible.get())

    def each_look(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal newest
        arrived = scene.read()
        if isinstance(arrived, SceneState):
            newest = arrived
        stage.write(scene_with_the_object_added(newest, the_object(ctx)))

    return each_look
