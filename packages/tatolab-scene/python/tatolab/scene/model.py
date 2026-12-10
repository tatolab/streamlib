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

import os
from pathlib import Path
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
    node,
)

from . import _native
from .scene_render_opened_stage import OpenedStage
from .scene_state import SCENE_INTERVAL_BETWEEN_DRIVES_MS, AddedObject, SceneState

#: The extensions of the USD files a Model reads the default prim of before adding one.
_USD_EXTENSIONS = (".usd", ".usda", ".usdc", ".usdz")


def _changed_at(path: str) -> "float | None":
    """When the file at `path` last changed, or `None` where there is none."""
    try:
        return os.stat(path).st_mtime
    except OSError:
        return None


def missing_part(scene: SceneState, part: str, prims: "list[str]") -> "str | None":
    """Why `part` is not driven in `scene`, whose prims are `prims` by path, naming the objects
    now under its nearest parent the scene holds; `None` where the scene holds it."""
    held = set(prims)
    if part in held:
        return None
    parent = part.rsplit("/", 1)[0] or "/"
    while parent != "/" and parent not in held:
        parent = parent.rsplit("/", 1)[0] or "/"
    depth = 1 if parent == "/" else parent.count("/") + 1
    under = [path for path in prims if path.startswith(parent.rstrip("/") + "/") and path.count("/") == depth]
    file = Path(scene.source).name if scene.source else "the scene"
    there = ", ".join(path.rsplit("/", 1)[1] for path in under) or "nothing"
    return (
        f"{part} is not in {file}. Under {parent} there is now: {there}. To fix: set `part` to "
        "one of them, or put the object back in the file"
    )


def missing_shape(path: str) -> "str | None":
    """Why the file at `path` adds nothing, or `None` where it adds its default prim."""
    if _changed_at(path) is None:
        return f"its shape {Path(path).name} is missing. To fix: import it again or pick another"
    if not path.lower().endswith(_USD_EXTENSIONS):
        return None
    try:
        default_prim = _native.default_prim_of(path)
    except ValueError as why:
        return f"its shape {Path(path).name} does not read: {why}"
    if default_prim is None:
        return (
            f"its shape {Path(path).name} names no default prim, so nothing of it can be added. "
            "To fix: give the file a default prim"
        )
    return None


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
        "`head_transform` to `place_at` to keep what is under it on the face.\n\n"
        "A Model whose part is not in the scene, or whose shape is missing or names no default "
        "prim, passes the scene on unchanged and says why, naming the objects under the part's "
        "parent now; it picks up again as soon as the part or file is back."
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
    # The prims of the scene a Part is looked for in, by the scene file, its change time and
    # the override layer they were read from.
    read_prims: "tuple[tuple[str, float | None, str], list[str]] | None" = None
    # Why the shape adds nothing, by the file and its change time it was read from.
    read_shape: "tuple[tuple[str, float | None], str | None] | None" = None
    not_ready: "str | None" = None

    def prims_of(scene_now: SceneState) -> "list[str]":
        nonlocal read_prims
        key = (scene_now.source, _changed_at(scene_now.source), scene_now.overrides)
        if read_prims is None or read_prims[0] != key:
            opened = OpenedStage(SceneState(scene_now.source, scene_now.overrides))
            read_prims = (key, [path for path, _ in opened.stage.prims()])
        return read_prims[1]

    def why_shape_adds_nothing(path: str) -> "str | None":
        nonlocal read_shape
        key = (path, _changed_at(path))
        if read_shape is None or read_shape[0] != key:
            read_shape = (key, missing_shape(path))
        return read_shape[1]

    def the_object(ctx: RuntimeContextLimitedAccess) -> "tuple[AddedObject | None, str | None]":
        """What this Model adds or drives, or why it adds nothing."""
        name = ctx.node_name
        placed = place_at.get()
        placement = None if placed is None else tuple(placed.numbers)
        driven = part.get().strip() or None
        if driven is not None:
            scene_now = newest if newest is not None else SceneState("")
            try:
                why = missing_part(scene_now, driven, prims_of(scene_now))
            except ValueError as failure:
                why = f"the scene it drives {driven} in does not open: {failure}"
            if why is not None:
                return None, why
            return AddedObject(name, "", placement, visible.get(), driven), None
        picked = shape.get()
        if picked is None:
            return None, None
        try:
            path = ctx.asset_content_path(picked.asset, picked.from_project)
        except (LookupError, ValueError) as why:
            return None, f"its shape is not in the project: {why}"
        why = why_shape_adds_nothing(path)
        if why is not None:
            return None, why
        return AddedObject(name, path, placement, visible.get()), None

    def each_look(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal newest, not_ready
        arrived = scene.read()
        if isinstance(arrived, SceneState):
            newest = arrived
        added, why = the_object(ctx)
        stage.write(scene_with_the_object_added(newest, added))
        if why != not_ready:
            if why is None:
                ctx.report_ready()
            else:
                ctx.report_not_ready(f"Model passes the scene on unchanged: {why}")
            not_ready = why

    return each_look
