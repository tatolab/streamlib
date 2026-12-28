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
Either way, a character's Joints are posed and its Blend shapes weighed by their names.
"""

from __future__ import annotations

import os
from dataclasses import replace
from pathlib import Path
from typing import Annotated, Any, Callable

from tatolab.sdk import (
    Asset,
    AssetMedia,
    Description,
    Input,
    InputPin,
    NumberUnit,
    OutputPin,
    PinGroup,
    PinMeaning,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    Transform,
    log,
    node,
)

from . import _native
from .file_animation import FileAnimation, animation_span_of
from .posed_character import Character, PosedJoint, WeighedBlendShape, the_character_driven
from .scene_render_opened_stage import OpenedStage
from .scene_state import AddedObject, MaterialState, SceneState

#: The extensions of the USD files a Model reads the default prim of before adding one.
_USD_EXTENSIONS = (".usd", ".usda", ".usdc", ".usdz")


def _changed_at(path: str) -> "float | None":
    """When the file at `path` last changed, or `None` where there is none."""
    try:
        return os.stat(path).st_mtime
    except OSError:
        return None


#: How many of the objects under a missing part's parent its reason names.
MOST_CANDIDATES_NAMED = 12


def missing_part(scene: SceneState, part: str, prims: "list[str]") -> "str | None":
    """Why `part` is not driven in `scene`, whose prims are `prims` by path, naming the objects
    now under its nearest parent the scene holds; `None` where the scene holds it."""
    if not part.startswith("/") or part == "/":
        return f"`part` {part!r} is not a path from the top of the scene, such as /World/Lamp"
    held = set(prims)
    if part in held:
        return None
    parent = part.rstrip("/").rsplit("/", 1)[0] or "/"
    while parent != "/" and parent not in held:
        parent = parent.rsplit("/", 1)[0] or "/"
    depth = 1 if parent == "/" else parent.count("/") + 1
    under = [path for path in prims if path.startswith(parent.rstrip("/") + "/") and path.count("/") == depth]
    file = Path(scene.source).name if scene.source else "the scene"
    names = [path.rsplit("/", 1)[1] for path in under]
    there = ", ".join(names[:MOST_CANDIDATES_NAMED]) or "nothing"
    if len(names) > MOST_CANDIDATES_NAMED:
        there += f" and {len(names) - MOST_CANDIDATES_NAMED} more"
    return (
        f"{part} is not in {file}. Under {parent} there is now: {there}. To fix: set `part` to "
        "one of them, or put the object back in the file"
    )


class ScenePrims:
    """The prims of the scenes a Model looks for its part in: one stage open per scene file and
    its change time, its override layer replaced as the scene's changes, and a scene that does
    not open read once for each change."""

    def __init__(self) -> None:
        self._opened: "OpenedStage | None" = None
        self._file: "tuple[str, float | None] | None" = None
        self._overrides: "str | None" = None
        self._prims: "list[str] | None" = None
        self._failure: "str | None" = None

    def of(self, scene: SceneState) -> "list[str]":
        """`scene`'s prims by path. Raises `ValueError` for a scene that does not open."""
        file = (scene.source, _changed_at(scene.source))
        if file != self._file or (self._opened is None and scene.overrides != self._overrides):
            self._file, self._overrides, self._prims, self._failure = file, scene.overrides, None, None
            self._opened = None
            try:
                self._opened = OpenedStage(SceneState(scene.source, scene.overrides))
            except ValueError as failure:
                self._failure = str(failure)
        elif scene.overrides != self._overrides and self._opened is not None:
            self._overrides, self._prims, self._failure = scene.overrides, None, None
            try:
                self._opened.stage.replace_overrides(scene.overrides)
            except ValueError as failure:
                self._failure = str(failure)
        if self._failure is not None:
            raise ValueError(self._failure)
        if self._prims is None:
            assert self._opened is not None
            self._prims = [path for path, _ in self._opened.stage.prims()]
        return self._prims

    def stage_of(self, scene: SceneState) -> "_native.SceneStage":
        """The open stage of `scene`. Raises `ValueError` for a scene that does not open."""
        self.of(scene)
        assert self._opened is not None
        return self._opened.stage


def missing_shape(path: str) -> "str | None":
    """Why the file at `path` adds nothing, or `None` where it adds its default prim."""
    # The project finds a missing asset's file first; this covers one removed since.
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
    arrived: "SceneState | None", added: "AddedObject | None", material: "MaterialState | None" = None
) -> SceneState:
    """The scene `arrived` with `added` added after what the chain before added, or a scene
    holding `added` alone where none arrived; `arrived` as it is where nothing is added. With a
    `material`, `added` is drawn with it."""
    scene = arrived if arrived is not None else SceneState("")
    if added is None:
        return scene
    others = tuple(object_ for object_ in scene.added if object_.name != added.name)
    if material is None:
        return replace(scene, added=(*others, added))
    materials = tuple(each for each in scene.materials if each.name != material.name)
    pictures = tuple(each for each in scene.pictures if each[0] != material.name)
    return replace(
        scene,
        added=(*others, replace(added, material=material.name)),
        materials=(*materials, replace(material, pictures=())),
        pictures=(*pictures, *((material.name, picture) for picture in material.pictures)),
    )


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
        "A character's joints are posed by Transforms wired into its `joints`, each naming a "
        "joint such as `Armature/Hips` and relative to the joint above it, and its blend shapes "
        "are weighed by numbers wired into its `blend_shapes`, each naming one such as "
        "`jawOpen`.\n\n"
        "The shape's own animation, of its objects' places, its characters' joints and its blend "
        "shapes, plays on the project's clock while `play` is on, at `speed` and over again "
        "while `loop` is on, or is held at `time` seconds in; until then the shape is drawn as "
        "it rests. Of a glTF file's animations it is the first. `animation_time` says how far "
        "in it is and `animation_length` how long it is.\n\n"
        "Link a Material node's `material` to `material` to draw the object with it in place of "
        "its own; one Material can go to any number of objects.\n\n"
        "A Model whose part is not in the scene, or whose shape is missing or names no default "
        "prim, passes the scene on unchanged and says why, naming the objects under the part's "
        "parent now; it picks up again as soon as the part or file is back."
    ),
)
@node(execution="continuous")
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
    material: Input[
        Annotated[
            MaterialState | None,
            PinMeaning("a material"),
            Description("A Material node's `material` the object is drawn with; with none, its file's own"),
        ]
    ] = Input(None),
    visible: Input[Annotated[bool, Description("Whether the object is drawn")]] = Input(True),
    play: Input[
        Annotated[bool, Description("Plays the shape's own animation while on; off, it stays where it is")]
    ] = Input(False),
    speed: Input[
        Annotated[
            float,
            Description("How fast the animation plays: 1 as the file has it, 2 twice as fast, -1 backward"),
        ]
    ] = Input(1.0),
    loop: Input[
        Annotated[bool, Description("Whether the animation starts again at its end, or stays there")]
    ] = Input(True),
    time: Input[
        Annotated[
            float | None,
            NumberUnit("s"),
            Description(
                "How far into the animation it is, in place of playing it on the project's clock; "
                "wire a number to drive the animation from another node"
            ),
        ]
    ] = Input(None),
    joints: PinGroup[PosedJoint],
    blend_shapes: PinGroup[WeighedBlendShape],
    stage: OutputPin[
        Annotated[
            SceneState,
            Description("The scene with this node's object added, for the next Model or a Scene Render"),
        ]
    ],
    animation_time: OutputPin[
        Annotated[float, NumberUnit("s"), Description("How far into its animation the file is drawn")]
    ],
    animation_length: OutputPin[
        Annotated[
            float, NumberUnit("s"), Description("How long the file's animation is; 0 for a file with none")
        ]
    ],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Sends on as `stage`, at every look, the newest scene arrived on `scene` with `shape` added, placed
    by `place_at` and drawn while `visible`, or with `part` driven by them in its place; the
    scene arrived as it is while neither is picked. The object's `joints` are posed and its
    `blend_shapes` weighed, and one it does not have is said, the rest still driven. Until a scene arrives the scene starts
    here; after one has, the newest one that arrived is kept, even once `scene` is unlinked."""
    newest: "SceneState | None" = None
    scene_prims = ScenePrims()
    # Why the shape adds nothing, by the file and its change time it was read from.
    read_shape: "tuple[tuple[str, float | None], str | None] | None" = None
    not_ready: "str | None" = None
    # The shape's own prims, and the character the object is, by what it was read from.
    shape_prims = ScenePrims()
    read_character: "tuple[Any, Character] | None" = None
    # The shape's own animation, and the file and its change time its span was read from.
    animation = FileAnimation()
    read_animation: "tuple[str, float | None] | None" = None
    written: "tuple[float, float] | None" = None

    def the_character(added: AddedObject) -> Character:
        """Where the object holds its joints and blend shapes, read once for each scene or file."""
        nonlocal read_character
        if added.part is not None:
            assert newest is not None
            prims_read, read_in, path = scene_prims, newest, added.part
        else:
            prims_read, read_in, path = shape_prims, SceneState(added.shape), None
        key = (read_in.source, _changed_at(read_in.source), read_in.overrides, path)
        if read_character is None or read_character[0] != key:
            stage_read = prims_read.stage_of(read_in)
            # A file is added by its default prim; a glTF file's is the first the stage lists.
            of_the_file = None if path is not None or not added.shape.lower().endswith(_USD_EXTENSIONS) else (
                _native.default_prim_of(added.shape)
            )
            top = path or (f"/{of_the_file}" if of_the_file else stage_read.prims()[0][0])
            read_character = (key, Character.of(stage_read, top))
        return read_character[1]

    def with_the_character_driven(added: AddedObject) -> "tuple[AddedObject, str | None]":
        """`added` with its joints posed and its blend shapes weighed, and why one of them is not."""
        posed, weighed = joints.get(), blend_shapes.get()
        if all(each.pose is None for each in posed) and all(each.weight is None for each in weighed):
            return added, None
        try:
            character = the_character(added)
        except ValueError as failure:
            return added, str(failure)
        drives, why = the_character_driven(character, posed, weighed)
        return replace(added, drives=drives), why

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
            if newest is None:
                # A part is looked for once the scene it is in arrives.
                return None, None
            try:
                why = missing_part(newest, driven, scene_prims.of(newest))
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

    def with_its_animation(ctx: RuntimeContextLimitedAccess, added: "AddedObject | None") -> "AddedObject | None":
        """`added` with its file's own animation where it is now; a part's is its scene's."""
        nonlocal read_animation, written
        file = None if added is None or added.part is not None else (added.shape, _changed_at(added.shape))
        if file != read_animation:
            try:
                span = None if file is None else animation_span_of(file[0])
            except ValueError as failure:
                log.warning(f"Model does not play the animation of its shape: {failure}")
                span = None
            read_animation = file
            animation.of(span)
        now_ns = ctx.time if ctx.tick is None else ctx.tick.time_ns
        at = animation.look(now_ns, play.get(), speed.get(), loop.get(), time.get())
        if (animation.position, animation.length) != written:
            written = (animation.position, animation.length)
            animation_time.write(animation.position)
            animation_length.write(animation.length)
        return added if added is None or at is None else replace(added, animated_at=at)

    def each_look(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal newest, not_ready
        arrived = scene.read()
        if isinstance(arrived, SceneState):
            newest = arrived
        added, why = the_object(ctx)
        added = with_its_animation(ctx, added)
        what = "Model passes the scene on unchanged"
        if added is not None:
            added, why = with_the_character_driven(added)
            what = "Model leaves part of its object undriven"
        stage.write(scene_with_the_object_added(newest, added, material.get()))
        if why != not_ready:
            if why is None:
                ctx.report_ready()
            else:
                ctx.report_not_ready(f"{what}: {why}")
            not_ready = why

    return each_look
