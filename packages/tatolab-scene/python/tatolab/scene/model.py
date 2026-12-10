# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The Model node: adds a file's object to the scene on the scene wire, or drives an object
already in it, and passes the scene on.

A Model takes the scene a Scene node, or another Model, sends, adds its Shape, a USD, USDZ,
glTF or GLB file from the project's assets, placed by Place at and drawn while Visible, and sends
the scene on, so Scene Render at the end of the chain draws every object the chain added with
the scene's own, through the same draw path, lights and shadows. With nothing wired into its
Scene, the scene starts at the Model. A Model whose Part names an object already in the scene
places, shows or hides that object instead; a face anchor's Place at is its head transform.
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

from .scene_state import SCENE_INTERVAL_BETWEEN_DRIVES_MS, AddedObject, SceneState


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
        "to `scene`, the scene starts here.\n\n"
        "To drive an object already in the scene instead, set `part` to its path, such as "
        "`/World/Lamp`: `place_at` places it and `visible` shows or hides it, and with nothing "
        "in `place_at` it keeps its own place. For a face anchor, link a Face landmarks node's "
        "`head_transform` to `place_at` to keep what is under it on the face."
    ),
)
@node(execution="continuous", interval_ms=SCENE_INTERVAL_BETWEEN_DRIVES_MS)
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
    part: Input[
        Annotated[
            str,
            Description(
                "An object already in the scene to drive in place of adding `shape`, by its "
                "path, such as `/World/Lamp`"
            ),
        ]
    ] = Input(""),
    place_at: Input[
        Annotated[
            Transform | None,
            Description(
                "Where the object is placed in the scene; with none, an added object sits at "
                "the origin and a part keeps its own place. A face anchor part takes it as its "
                "head transform, as a Face landmarks node's head transform"
            ),
        ]
    ] = Input(None),
    visible: Input[Annotated[bool, Description("Whether the object is drawn")]] = Input(True),
    stage: OutputPin[
        Annotated[
            SceneState,
            Description("The scene with this node's object added, for the next Model or a Scene Render"),
        ]
    ],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Sends on as `stage`, at every look, the newest scene arrived on `scene` with `shape` added, placed
    by `place_at` and drawn while `visible`, or with `part` driven by them in its place; the
    scene arrived as it is while neither is picked. Until a scene arrives the scene starts
    here; after one has, the newest one that arrived is kept, even once `scene` is unlinked."""
    newest: "SceneState | None" = None
    warned: "set[str]" = set()

    def the_object(ctx: RuntimeContextLimitedAccess) -> "AddedObject | None":
        name = ctx.node_name
        placed = place_at.get()
        placement = None if placed is None else tuple(placed.numbers)
        driven = part.get().strip() or None
        if driven is not None:
            return AddedObject(name, "", placement, visible.get(), driven)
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
        return AddedObject(name, path, placement, visible.get())

    def each_look(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal newest
        arrived = scene.read()
        if isinstance(arrived, SceneState):
            newest = arrived
        stage.write(scene_with_the_object_added(newest, the_object(ctx)))

    return each_look
