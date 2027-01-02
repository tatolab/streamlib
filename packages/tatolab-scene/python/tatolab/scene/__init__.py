# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A 3D scene for Tatolab projects: `Scene`, one USD stage held in the runtime.

A `Scene` opens a .usd, .usda, .usdc or .usdz file from the project's assets as a USD stage, and
a .gltf or .glb file into the same kind of stage. Every edit lives in the stage's override layer,
which the node holds as USDA text in its `overrides` input: it is saved with the project and
changed like any other input, and the scene file itself is never written. The nodes its stage is
linked to drive it live: a Model an object, a Material a material. The stage is this wheel's
Rust; what lives here is the port surface and the log lines.
"""

from __future__ import annotations

import math
import os
import shutil
import tempfile
import weakref
from functools import cache, partial
from pathlib import Path
from time import monotonic
from typing import Annotated, Any, Callable, Mapping, NamedTuple

from tatolab.sdk import (
    Asset,
    AssetMedia,
    Description,
    Input,
    NodeContentsRow,
    NumberUnit,
    OutputPin,
    RuntimeContextLimitedAccess,
    log,
    node,
)

from . import _native
from .detections_to_boxes import Detection, DetectionsToBoxes
from .face_points_to_3d import FacePointsTo3D
from .file_animation import FileAnimation
from .instances import Instances
from .light import Light
from .material import Material
from .materialx_inputs import DocumentInput, DocumentsInputs, finite_numbers, numbers_for, what_the_input_takes
from .model import Model
from .particles import Particles
from .posed_character import BLEND_SHAPE_WEIGHT_NAMESPACE
from .scene_camera import SceneCamera
from .scene_render import SceneRender
from .scene_sound import SceneSound
from .scene_state import MaterialState, SceneState

__all__ = [
    "Detection",
    "DetectionsToBoxes",
    "FacePointsTo3D",
    "Instances",
    "Light",
    "Material",
    "MaterialState",
    "Model",
    "Particles",
    "Scene",
    "SceneCamera",
    "SceneRender",
    "SceneSound",
    "SceneState",
]

#: How often a `Scene` looks at the rest of what it holds: it tries again a file it could not
#: open, and hands on the prims, as its contents and `prims`, that an edit changed since. A
#: newly chosen file or override layer opens at the next drive, without waiting for a look.
SCENE_INTERVAL_BETWEEN_LOOKS_MS = 200

#: The most prims a `Scene` names in the log line of an opening, the first of the stage; `prims`
#: and the node's contents hold every one.
MOST_PRIMS_LOGGED = 100

#: The most prims a `Scene` hands on again with every change of them. The list of more takes long to
#: hand on, 0.7 s for the 47,000 of ALab, which would hold back each step of a drag, so it waits
#: until the scene has rested for `SCENE_RESTS_BEFORE_ITS_PRIMS_ARE_HANDED_ON_S`, or for one that
#: never rests until `SCENE_HOLDS_ITS_PRIMS_BACK_AT_MOST_S` have passed.
MOST_PRIMS_HANDED_ON_WITH_EVERY_CHANGE = 2_000
SCENE_RESTS_BEFORE_ITS_PRIMS_ARE_HANDED_ON_S = 0.5
SCENE_HOLDS_ITS_PRIMS_BACK_AT_MOST_S = 10.0

#: How long after answering its last edit a `Scene` keeps the stage that edit changed while its
#: `overrides` input has not yet caught up, waiting for the runtime to set what it answered. The
#: runtime sets an answer as soon as it lands, so this only bounds a set that never comes, as
#: for an answer given too late, or an undo of the edit that landed before the node looked: past
#: it, the stage reopens from the inputs as they are.
SCENE_WAITS_FOR_AN_EDIT_TO_REACH_ITS_INPUT_S = 2.0


class _OpenedFrom(NamedTuple):
    """What a stage was opened from: the asset and the override layer's text."""

    scene: Asset
    overrides: str


class _OpenedScene:
    """A stage and the scratch folder it reads its layers from, removed once the stage is
    dropped: when a newer opening replaces it, or when the node stops and lets go of it."""

    def __init__(self, source: str, overrides: str) -> None:
        folder = tempfile.mkdtemp(prefix="tatolab-scene-")
        self._remove_the_folder = weakref.finalize(self, shutil.rmtree, folder, True)
        self.source = source
        self._file_when_opened = _the_file_at(source)
        try:
            self.stage = _native.SceneStage(source, overrides, folder)
        except BaseException:
            self._remove_the_folder()
            raise

    def reads_its_file_as_it_is(self) -> bool:
        """Whether the scene file is the one the stage opened: an asset replaced in the project
        keeps its path."""
        return self._file_when_opened == _the_file_at(self.source)


def _the_file_at(path: str) -> "tuple[int, int, int] | None":
    """What tells the file at `path` from another written there: its inode, length and
    modification time; `None` where none can be read."""
    try:
        status = os.stat(path)
    except OSError:
        return None
    return status.st_ino, status.st_size, status.st_mtime_ns


#: The parts of a prim's pose a Scene reports and edits, each three numbers: where it is, its
#: turns in degrees about X, then Y, then Z, and its scale.
POSE_PROPERTIES = ("translate", "rotate", "scale")

#: Each Preview Surface input a Scene reports and edits on a prim bound to the material, and
#: how many numbers its value is, as the stage lists them.
MATERIAL_PROPERTIES = dict(_native.editable_material_inputs())

#: The type of the prims a MaterialX document's inputs are shown on.
MATERIAL = "Material"

#: What a pose part is where it does nothing, which a prim's line leaves out.
_POSE_IDENTITY = {"translate": [0.0, 0.0, 0.0], "rotate": [0.0, 0.0, 0.0], "scale": [1.0, 1.0, 1.0]}


def _names_taking(count: int) -> str:
    names = [name for name, arity in MATERIAL_PROPERTIES.items() if arity == count]
    return ", ".join(names[:-1]) + " and " + names[-1] if len(names) > 1 else "".join(names)


#: What an edit of a Scene's contents takes, as its refusal says it.
_WHAT_AN_EDIT_TAKES = (
    "Scene edits one prim's translate, rotate (degrees about X, then Y, then Z) and scale, each "
    f"[x, y, z], and its material's {_names_taking(3)}, each [r, g, b], and {_names_taking(1)}, "
    "each a number. To fix: send "
    '{"path": "/World/Chair", "properties": {"translate": [x, y, z], "rotate": [0, 90, 0]}}'
)


def _pose_properties_of(stage: _native.SceneStage, path: str) -> "dict[str, Any]":
    """The translate, rotate and scale of the prim at `path`, by name; none for one with no
    transform of its own."""
    pose = stage.pose_of(path)
    return {} if pose is None else {name: list(part) for name, part in zip(POSE_PROPERTIES, pose)}


def rows_of_the_prims(
    stage: _native.SceneStage,
    document_inputs: "Callable[[str, str | None], Mapping[str, DocumentInput]]" = lambda *_: {},
) -> "list[NodeContentsRow]":
    """Each prim of `stage` as a row of the node's contents, parents before their children,
    with its translate, rotate and scale when it has a transform of its own, the inputs of the
    Preview Surface it is bound to (each a value, or `{"texture": <file>}` where a texture feeds
    it), the weight of each blend shape it holds as `blendShape:<name>`, the transform each
    joint of a skeleton is posed by as `joint:<path>`, 16 numbers row by row multiplying a
    column.

    A material prim drawing through a MaterialX document has each of the document's inputs
    `document_inputs` answers for it as a property, described. The row of a prim drawn with such
    a material, or with a Preview Surface, names the material under `also_shows`, the path a
    Scene Render's `material_pictures` names an input of either by."""
    prims = stage.prims()
    inputs_of_the_material = {
        path: document_inputs(*source)
        for path, type_name in prims
        if type_name == MATERIAL and (source := stage.materialx_source_of(path)) is not None
    }
    material_inputs_of = {path: stage.material_inputs_of(path) for path, _ in prims}
    rows: "list[NodeContentsRow]" = []
    for path, type_name in prims:
        row: NodeContentsRow = {"path": path, "kind": type_name}
        properties = _pose_properties_of(stage, path)
        for name, weight in stage.blend_shape_weights_of(path):
            properties[f"{BLEND_SHAPE_WEIGHT_NAMESPACE}:{name}"] = weight
        for attribute, numbers in stage.joint_poses_of(path):
            properties[attribute] = list(numbers)
        material_inputs = material_inputs_of[path]
        for name, value, texture in material_inputs or ():
            if texture is not None:
                properties[name] = {"texture": texture}
            else:
                properties[name] = list(value) if isinstance(value, tuple) else value
        inputs = inputs_of_the_material.get(path, {})
        if inputs:
            given = dict(stage.given_materialx_values_of(path))
            for name, held in inputs.items():
                shown = held.count and name in given
                properties[name] = held.shown(given[name]) if shown else held.value
            row["described"] = {name: held.description for name, held in inputs.items()}
        elif material_inputs is not None or inputs_of_the_material:
            drawn_with = stage.bound_material_of(path)
            if drawn_with not in (None, path) and (material_inputs is not None or inputs_of_the_material.get(drawn_with)):
                row["also_shows"] = drawn_with
        if properties:
            row["properties"] = properties
        rows.append(row)
    return rows


class _PrimsRead:
    """The prims of a stage as a `Scene` hands them on: each one's row and line, parents before
    their children."""

    def __init__(self, rows: "list[NodeContentsRow]") -> None:
        self.rows = rows
        self.lines = [line_of_the_prim(row) for row in rows]
        self._index_of = {row["path"]: index for index, row in enumerate(rows)}

    def with_poses_read_again(self, stage: _native.SceneStage, moved: "set[str]") -> "_PrimsRead":
        """These with the pose of each prim `moved` names as `stage` has it now, where nothing
        else of the stage changed: a scene of many prims takes long to read whole."""
        again = _PrimsRead.__new__(_PrimsRead)
        again.rows, again.lines, again._index_of = [*self.rows], [*self.lines], self._index_of
        for path in moved:
            index = self._index_of[path]
            row = self.rows[index].copy()
            others = {name: value for name, value in row.pop("properties", {}).items() if name not in POSE_PROPERTIES}
            properties = {**_pose_properties_of(stage, path), **others}
            if properties:
                row["properties"] = properties
            again.rows[index], again.lines[index] = row, line_of_the_prim(row)
        return again


class PrimEdit(NamedTuple):
    """What one edit of a Scene's contents sets on one prim."""

    path: str
    #: The parts of its pose it sets, by name in `POSE_PROPERTIES`.
    pose: "dict[str, tuple[float, float, float]]"
    #: The material inputs it sets, by name in `MATERIAL_PROPERTIES`.
    material: "dict[str, float | tuple[float, float, float]]"
    #: The inputs of the MaterialX document it draws through it sets, by the name its contents
    #: show each by.
    document: "dict[str, tuple[float, ...]]" = {}


def the_edit_of_a_prim(
    edit: "dict[str, Any]",
    document_inputs: "Callable[[str], Mapping[str, DocumentInput]]" = lambda _: {},
) -> PrimEdit:
    """What an edit of a Scene's contents sets, from
    `{"path": "/World/Chair", "properties": {"translate": [x, y, z], "roughness": 0.4}}`, or on a
    material prim the inputs `document_inputs` answers for its path; raises `ValueError` for an
    edit of any other shape, naming what it takes."""
    path = edit.get("path")
    properties = edit.get("properties")
    if not isinstance(path, str) or not isinstance(properties, dict) or not properties:
        raise ValueError(_WHAT_AN_EDIT_TAKES)
    pose: "dict[str, tuple[float, float, float]]" = {}
    material: "dict[str, float | tuple[float, float, float]]" = {}
    document: "dict[str, tuple[float, ...]]" = {}
    # A pose or a Preview Surface input is named without the node a document's input names.
    of_the_document = document_inputs(path) if any(":" in name for name in properties) else {}
    for name, value in properties.items():
        if name in of_the_document:
            given = numbers_for(of_the_document[name], value)
            if given is None:
                raise ValueError(what_the_input_takes("Scene", name, value, of_the_document[name]))
            document[name] = given
            continue
        count = 3 if name in POSE_PROPERTIES else MATERIAL_PROPERTIES.get(name)
        numbers = finite_numbers(value, count) if count is not None else None
        if numbers is None:
            refused = (
                f"Scene has no property {name} to set"
                if count is None
                else f"Scene cannot set {name} to {value!r}"
            )
            raise ValueError(f"{refused}. {_WHAT_AN_EDIT_TAKES}")
        if name in POSE_PROPERTIES:
            x, y, z = numbers
            pose[name] = (x, y, z)
        elif count == 3:
            r, g, b = numbers
            material[name] = (r, g, b)
        else:
            material[name] = numbers[0]
    return PrimEdit(path, pose, material, document)


def line_of_the_prim(row: NodeContentsRow) -> str:
    """A prim's row as `<path> <type>`, with ` <name>=<value>` for each part of its pose that
    does something, such as ` translate=(x, y, z)`; the inputs of the Preview Surface it is bound
    to, and those of a material's MaterialX document, are left to its row."""
    line = f"{row['path']} {row['kind'] or 'typeless'}"
    properties = row.get("properties", {})
    described = row.get("described", {})
    for name, value in properties.items():
        if name in described or name in MATERIAL_PROPERTIES or _POSE_IDENTITY.get(name) == value:
            continue
        shown = (
            "(" + ", ".join(f"{component:g}" for component in value) + ")"
            if isinstance(value, list)
            else f"{value:g}"
        )
        line += f" {name}={shown}"
    return line


@node.meta(
    category="Sources",
    description=(
        "Open a 3D scene from the project's assets as a USD stage. Pick a .usd, .usda, .usdc, "
        ".usdz, .gltf or .glb file you imported in its `scene` input.\n\n"
        "Edits live in the stage's override layer, held as USDA text in `overrides` and saved "
        "with the project, so the scene file itself is never rewritten. `prims` hands on each "
        "prim of the composed stage, the node shows them as its contents, and each opening logs "
        "them, each with its translate, rotate and scale and the inputs of the Preview Surface "
        "it is bound to. An edit through the runtime's `edit_node_contents` moves, turns or "
        "scales a prim, or sets its material's diffuseColor, roughness, metallic, opacity or "
        "emissiveColor, and writes it into `overrides`. Setting a material input changes every "
        "prim bound to that material, and an input a texture feeds is refused. A material that "
        "draws through a MaterialX document shows every input of the document's nodes on its own "
        "prim, such as `parquet_surface:specular_roughness`, each edited there the same way.\n\n"
        "To drive an object live, link `stage` to a Model node with the object as its `part`: it "
        "places, shows or hides it, poses a character's joints and weighs its blend shapes. To "
        "drive a material, take it from the object into a Material node and link that to the "
        "Model.\n\n"
        "The file's own animation, of its objects' places, its characters' joints and its blend "
        "shapes, plays on the project's clock while `play` is on, at `speed` and over again "
        "while `loop` is on, or is held at `time` seconds in; until then the file is drawn as it "
        "rests. Of a glTF file's animations it is the first. `animation_time` says how far in it "
        "is and `animation_length` how long it is.\n\n"
        "Link `stage` to a Scene Render node to draw the scene."
    ),
    removed_inputs={
        "prim_inputs": (
            "To place, show or hide an object, add a Model node after this one with the object "
            "as its `part`; to drive a material's input, add a Material node that takes the "
            "material from the object, and link it to that Model."
        )
    },
)
@node(execution="continuous")
def Scene(
    *,
    scene: Input[Annotated[Asset, AssetMedia("scene")] | None] = Input(None),
    play: Input[
        Annotated[bool, Description("Plays the scene file's own animation while on; off, it stays where it is")]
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
    overrides: Input[
        Annotated[
            str,
            Description(
                "The stage's override layer as USDA text: every edit made to the scene, "
                "stronger than the file. Empty holds no edits."
            ),
        ]
    ] = Input(""),
    prims: OutputPin[
        Annotated[
            list[str],
            Description(
                "Each prim of the stage as its path and type, parents before their children, "
                "with each part of its pose that moves, turns or scales it"
            ),
        ]
    ],
    stage: OutputPin[
        Annotated[
            SceneState,
            Description(
                "The stage as it stands, its edits with it, for a Scene Render node to draw"
            ),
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
    """Opens the scene its `scene` names under the override layer its `overrides` holds, again
    whenever either changes, and hands on the stage's prims, and at every drive the stage itself
    as `stage`, for a Scene Render node to draw. The stage goes first, as a big scene takes long to
    list its prims again, and those follow once its changes rest.

    Each opening reports the stage's prims as the node's contents, so a client lists them on
    the node, and a client's edit of a prim's pose or material is made on the open stage and answered
    as the new `overrides`, which the runtime sets as the client's value set. While no
    scene is chosen, or the one chosen cannot be opened, the node reports itself not ready,
    saying why, holds no contents, and tries again at each look until it opens.
    """
    opened_from: "_OpenedFrom | None" = None
    # The open stage, and its scratch folder until a newer opening replaces it.
    opened: "_OpenedScene | None" = None
    # The open stage's prims as they were last handed on, and the paths of those moved since;
    # `None` in place of either has every prim read again.
    handed_on: "_PrimsRead | None" = None
    moved_since: "set[str] | None" = set()
    # When the prims last changed, and since when they wait to be handed on; and whether the stage
    # as the inputs last had it open is told of in the log, which is once its prims are handed on.
    changed_at = -math.inf
    waiting_since: "float | None" = None
    opening_is_told = True
    # While the value sets of edits made on the open stage are on their way, the `overrides`
    # texts the input passes through to catch up with the stage, oldest first: the text from
    # before the first edit, then each answered. The input showing any of them at or after the
    # last it showed is still catching up; any other text is a change from elsewhere.
    overrides_on_their_way: "list[str]" = []
    # Until when the input is given to catch up, from the last edit answered.
    on_their_way_until = 0.0
    editor_named = False
    # The scene file's own animation, and whether its span is the open stage's as it stands.
    animation = FileAnimation()
    span_is_read = False
    # The inputs of the MaterialX documents the stage's materials draw through.
    documents = DocumentsInputs(log.warning)
    # The context of the last look, which an edit finding the stage behind the inputs opens
    # them through.
    context_of_the_last_look: "RuntimeContextLimitedAccess | None" = None
    # When the node last looked, and at which inputs: inputs other than those open the stage
    # again at once, without waiting for the next look.
    last_looked_at = -math.inf
    last_looked_for: "_OpenedFrom | None" = None

    def stage_following(ctx: RuntimeContextLimitedAccess, wanted: _OpenedFrom) -> _OpenedScene:
        """The stage as `wanted` says: the open one under its override layer where the scene and
        its file are the same, so changing one prim reads no scene file again, or else one newly
        opened. A change that only places, hides or lights prims waits in the open stage until
        something else of it is read, so a big scene is not composed again for it. Notes which
        prims that moved. Raises `ValueError` or `LookupError` saying why it cannot open, the
        open stage keeping the override layer it had."""
        nonlocal changed_at
        if (
            opened is None
            or opened_from is None
            or wanted.scene != opened_from.scene
            or not opened.reads_its_file_as_it_is()
        ):
            source = ctx.asset_content_path(wanted.scene.asset, wanted.scene.from_project)
            opening = _OpenedScene(source, wanted.overrides)
            note_moved(None)
            # The prims of a stage newly opened wait for nothing.
            changed_at = -math.inf
            return opening
        moved = opened.stage.prims_alone_moved_by_overrides(wanted.overrides)
        if moved is None or not opened.stage.move_by_overrides(wanted.overrides):
            opened.stage.replace_overrides(wanted.overrides)
        note_moved(None if moved is None else {prim for prim, _ in moved})
        return opened

    def note_moved(prims_moved: "set[str] | None") -> None:
        """Have the prims at `prims_moved` read again before they are next handed on, or every
        prim and the span of the file's animation for `None`."""
        nonlocal moved_since, span_is_read, changed_at, waiting_since
        changed_at = monotonic()
        waiting_since = changed_at if waiting_since is None else waiting_since
        span_is_read = span_is_read and prims_moved is not None
        moved_since = None if moved_since is None or prims_moved is None else moved_since | prims_moved

    def edit_the_contents(edit: "dict[str, Any]") -> "dict[str, Any]":
        nonlocal opened, opened_from, on_their_way_until
        chosen = scene.get()
        if chosen is None or context_of_the_last_look is None:
            raise ValueError("Scene has no scene open, so it edits no prim")
        # Every value set made before this edit has reached the inputs, so a stage that is not
        # what they say holds a change it must not keep: an edit whose transaction was refused,
        # or one whose value set never came, or it misses one made elsewhere. It follows them.
        wanted = _OpenedFrom(chosen, overrides.get())
        editing = opened
        if editing is None or wanted != opened_from:
            editing = stage_following(context_of_the_last_look, wanted)
            # It follows the inputs, so an edit refused below leaves the stage what they say.
            opened, opened_from = editing, wanted
            overrides_on_their_way.clear()
        apply_the_edit(editing.stage, the_edit_of_a_prim(edit, partial(document_inputs_on, editing.stage)))
        # What undoing the edit would move is what it moved.
        moved_back = editing.stage.prims_alone_moved_by_overrides(wanted.overrides)
        note_moved(None if moved_back is None else {prim for prim, _ in moved_back})
        overrides_after_the_edit = editing.stage.overrides_usda()
        # The stage already holds the edit, so the value set it comes back as opens nothing
        # again, nor does any text the input passes through on its way there.
        if not overrides_on_their_way:
            overrides_on_their_way.append(wanted.overrides)
        overrides_on_their_way.append(overrides_after_the_edit)
        on_their_way_until = monotonic() + SCENE_WAITS_FOR_AN_EDIT_TO_REACH_ITS_INPUT_S
        opened_from = wanted._replace(overrides=overrides_after_the_edit)
        return {"overrides": overrides_after_the_edit}

    def document_inputs_on(stage: _native.SceneStage, path: str) -> "Mapping[str, DocumentInput]":
        """The inputs an edit of the prim at `path` sets of the MaterialX document it draws
        through, read by now or waited for."""
        source = stage.materialx_source_of(path)
        return {} if source is None else documents.of(*source, wait=True)

    def apply_the_edit(stage: _native.SceneStage, prim_edit: PrimEdit) -> None:
        """Make every part of `prim_edit` on `stage`, or none: a part the stage refuses puts
        the override layer back as it was before raising."""
        before = stage.overrides_usda()
        try:
            if prim_edit.pose:
                stage.set_pose(prim_edit.path, **prim_edit.pose)
            for name, value in prim_edit.material.items():
                stage.set_material_input(prim_edit.path, name, value)
            for name, numbers in prim_edit.document.items():
                stage.give_a_materialx_value(prim_edit.path, name, numbers)
        except ValueError:
            stage.replace_overrides(before)
            raise

    def still_catching_up_with_the_stage(wanted: _OpenedFrom) -> bool:
        """Whether `wanted` is the inputs on their way to the open stage's edits, dropping
        the texts it has passed; once caught up, given up on, or changed from elsewhere, none
        is on its way any more."""
        if opened_from is None or wanted.scene != opened_from.scene:
            overrides_on_their_way.clear()
            return False
        if wanted.overrides in overrides_on_their_way and monotonic() < on_their_way_until:
            del overrides_on_their_way[: overrides_on_their_way.index(wanted.overrides)]
            if len(overrides_on_their_way) > 1:
                return True
        overrides_on_their_way.clear()
        return False

    def prims_read(stage: _native.SceneStage) -> _PrimsRead:
        """The prims of `stage` as it stands, those alone read again that moved since they were
        last handed on where nothing else of it changed."""
        if handed_on is not None and moved_since is not None:
            return handed_on.with_poses_read_again(stage, moved_since)
        # Asked once for each document, as inputs read between two materials' rows would be told of to one.
        return _PrimsRead(rows_of_the_prims(stage, cache(documents.of)))

    def read_the_span(stage: _native.SceneStage) -> None:
        """Have the animation play the span `stage` has, where that may have changed since."""
        nonlocal span_is_read
        if not span_is_read:
            animation.of(stage.animation_span())
            span_is_read = True

    def the_prims_wait_for_the_scene_to_rest() -> bool:
        """Whether what changed of the prims is handed on later, so that a drag is not held up."""
        if handed_on is None or len(handed_on.rows) <= MOST_PRIMS_HANDED_ON_WITH_EVERY_CHANGE:
            return False
        now = monotonic()
        return (
            now - changed_at < SCENE_RESTS_BEFORE_ITS_PRIMS_ARE_HANDED_ON_S
            and waiting_since is not None
            and now - waiting_since < SCENE_HOLDS_ITS_PRIMS_BACK_AT_MOST_S
        )

    def hand_on_what_changed(ctx: RuntimeContextLimitedAccess, scene_open: _OpenedScene) -> None:
        """Hand on the prims of `scene_open`, and tell of its opening where that is still to do."""
        nonlocal handed_on, moved_since, waiting_since, opening_is_told
        lacked: "list[str]" = []
        try:
            # Moves alone leave the prims the edits lack as they were.
            if not opening_is_told and moved_since is None:
                lacked = scene_open.stage.overridden_prims_the_scene_lacks()
            read = prims_read(scene_open.stage)
        except (ValueError, LookupError) as failure:
            tell_it_cannot_open(ctx, failure)
            return
        handed_on, moved_since, waiting_since = read, set(), None
        prims.write(read.lines)
        ctx.report_contents(read.rows)
        if opening_is_told:
            return
        opening_is_told = True
        name, lines = Path(scene_open.source).name, read.lines
        logged = lines[:MOST_PRIMS_LOGGED]
        if len(lines) > len(logged):
            logged.append(f"and {len(lines) - len(logged)} more")
        log.info(f"Scene opened {name} with {len(lines)} prims:\n" + "\n".join(logged))
        if lacked:
            log.warning(
                f"Scene keeps its edits of {', '.join(lacked)}, which {name} lacks: they "
                "stay in its overrides and apply again to a scene that has those prims. Clear "
                "overrides to drop them."
            )
        ctx.report_ready()

    def take_the_contents_away(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal handed_on
        if handed_on is not None:
            ctx.report_contents(None)
        handed_on = None

    def tell_it_cannot_open(ctx: RuntimeContextLimitedAccess, failure: Exception) -> None:
        nonlocal opened_from, opened, moved_since, opening_is_told
        take_the_contents_away(ctx)
        opening_is_told = False
        # Forgotten, so going back to the inputs it last opened with opens them again.
        opened_from, opened, moved_since = None, None, None
        overrides_on_their_way.clear()
        ctx.report_not_ready(f"Scene cannot open: {failure}")

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal last_looked_at, last_looked_for
        now = monotonic()
        chosen = scene.get()
        wanted = None if chosen is None else _OpenedFrom(chosen, overrides.get())
        the_prims_may_follow = False
        if (
            wanted != last_looked_for
            or now - last_looked_at >= SCENE_INTERVAL_BETWEEN_LOOKS_MS / 1000
        ):
            last_looked_at, last_looked_for = now, wanted
            the_prims_may_follow = look(ctx)
        # Sent at every drive, so a node linked after the stage opened draws it at once.
        if opened is not None and opened_from is not None:
            now_ns = ctx.time if ctx.tick is None else ctx.tick.time_ns
            at = animation.look(now_ns, play.get(), speed.get(), loop.get(), time.get())
            stage.write(SceneState(opened.source, opened_from.overrides, animated_at=at))
        animation.send(animation_time, animation_length)
        if (
            the_prims_may_follow
            and opened is not None
            and moved_since != set()
            and not the_prims_wait_for_the_scene_to_rest()
        ):
            hand_on_what_changed(ctx, opened)

    def look(ctx: RuntimeContextLimitedAccess) -> bool:
        """Have the open stage follow the inputs, and answer whether its prims may be handed on."""
        nonlocal opened_from, opened, editor_named, context_of_the_last_look, moved_since, opening_is_told
        context_of_the_last_look = ctx
        if not editor_named:
            ctx.edit_contents_with(edit_the_contents)
            editor_named = True
        chosen = scene.get()

        if chosen is None:
            take_the_contents_away(ctx)
            opened_from, opened = None, None
            overrides_on_their_way.clear()
            ctx.report_not_ready(
                "Scene names no scene file. To fix: set its `scene` input to a .usd, .usda, "
                ".usdc, .usdz, .gltf or .glb file imported into the project"
            )
            return False
        wanted = _OpenedFrom(chosen, overrides.get())
        if (
            overrides_on_their_way
            and opened_from is not None
            and still_catching_up_with_the_stage(wanted)
        ):
            # The stage holds edits whose value sets are on their way; its prims are handed on
            # once they land, so an edit whose transaction is refused is never shown.
            return False
        if documents.some_became_ready():
            moved_since = None
        if wanted == opened_from:
            if opened is not None:
                read_the_span(opened.stage)
            return True
        try:
            opening = stage_following(ctx, wanted)
            # Ahead of the stage, which says how far into the animation it is.
            read_the_span(opening.stage)
        except (ValueError, LookupError) as failure:
            tell_it_cannot_open(ctx, failure)
            return False
        opened, opened_from = opening, wanted
        opening_is_told = moved_since == set()
        overrides_on_their_way.clear()
        return True

    return each_frame
