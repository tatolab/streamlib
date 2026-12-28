# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A 3D scene for Tatolab projects: `Scene`, one USD stage held in the runtime.

A `Scene` opens a .usd, .usda, .usdc or .usdz file from the project's assets as a USD stage, and
a .gltf or .glb file into the same kind of stage. Every edit lives in the stage's override layer,
which the node holds as USDA text in its `overrides` input: it is saved with the project and
changed like any other input, and the scene file itself is never written. A wire into an element
of its `prim_inputs` drives one prim attribute live, in a layer over the override layer that is
never saved. The stage is this wheel's Rust; what lives here is the port surface and the log
lines.
"""

from __future__ import annotations

import math
import os
import shutil
import tempfile
import time
import weakref
from dataclasses import dataclass
from functools import cache, partial
from pathlib import Path
from numbers import Real
from typing import Annotated, Any, Callable, Mapping, NamedTuple

from tatolab.sdk import (
    Asset,
    AssetMedia,
    Description,
    Input,
    NodeContentsRow,
    OutputPin,
    PinGroup,
    RuntimeContextLimitedAccess,
    Transform,
    WiredProperty,
    log,
    node,
)

from . import _native
from .detections_to_boxes import Detection, DetectionsToBoxes
from .face_points_to_3d import FacePointsTo3D
from .instances import Instances
from .materialx_inputs import GREATEST_WHOLE_NUMBER, LARGEST_32_BIT_FLOAT, DocumentInput, DocumentsInputs
from .model import Model
from .scene_render import SceneRender
from .scene_state import SceneState

__all__ = ["Detection", "DetectionsToBoxes", "FacePointsTo3D", "Instances", "Model", "PrimInput", "Scene", "SceneRender", "SceneState"]

#: How often a `Scene` looks at the rest of what it holds: it tries again a file it could not
#: open, and hands on the prims, as its contents and `prims`, that wired numbers moved since. A
#: newly chosen file or override layer opens at the next drive, without waiting for a look.
SCENE_INTERVAL_BETWEEN_LOOKS_MS = 200

#: The most prims a `Scene` names in the log line of an opening, the first of the stage; `prims`
#: and the node's contents hold every one.
MOST_PRIMS_LOGGED = 100

#: How long after answering its last edit a `Scene` keeps the stage that edit changed while its
#: `overrides` input has not yet caught up, waiting for the runtime to set what it answered. The
#: runtime sets an answer as soon as it lands, so this only bounds a set that never comes, as
#: for an answer given too late, or an undo of the edit that landed before the node looked: past
#: it, the stage reopens from the inputs as they are.
SCENE_WAITS_FOR_AN_EDIT_TO_REACH_ITS_INPUT_S = 2.0


@dataclass(frozen=True)
class PrimInput:
    """One element of a Scene's `prim_inputs`: a prim attribute its wire drives."""

    prim: Annotated[
        str, Description("The prim the wire drives, by its path, such as `/World/Lens`.")
    ] = ""
    attribute: Annotated[
        str,
        Description(
            "The prim's attribute the wire drives, such as `tint`: a float, double, int, bool, "
            "which a number of a half or more turns on, or three-component one, such as a "
            "color3f, which takes the number in each component. One the prim lacks is made a "
            "double."
        ),
    ] = ""
    value: Annotated[
        float | None,
        Description(
            "The number that drives the attribute, live. With none, the prim keeps its own value."
        ),
    ] = None
    transform: Annotated[
        Transform | None,
        Description(
            "A transform that drives a matrix attribute, live, in place of a number, as a Face "
            "landmarks node's head transform drives a face anchor's `headTransform`. One the "
            "prim lacks is made a matrix4d."
        ),
    ] = None


#: A prim attribute a wire drives, by the prim's path and the attribute's name.
_DrivenAttribute = tuple[str, str]


def the_attributes_the_wires_drive(elements: "tuple[PrimInput, ...]") -> "dict[_DrivenAttribute, float | tuple[float, ...]]":
    """What each element of `prim_inputs` naming a prim, an attribute and a transform or a
    number drives, its transform over its number, a later element winning over an earlier one
    that drives the same attribute."""
    wired: "dict[_DrivenAttribute, float | tuple[float, ...]]" = {}
    for element in elements:
        if not (element.prim and element.attribute):
            continue
        if element.transform is not None:
            wired[(element.prim, element.attribute)] = tuple(float(number) for number in element.transform.numbers)
        elif element.value is not None:
            wired[(element.prim, element.attribute)] = float(element.value)
    return wired


def the_elements_driving(elements: "tuple[PrimInput, ...]") -> "dict[_DrivenAttribute, int]":
    """Which element of `prim_inputs` drives each attribute, by its index: the one whose
    transform or number `the_attributes_the_wires_drive` takes."""
    driving: "dict[_DrivenAttribute, int]" = {}
    for index, element in enumerate(elements):
        if element.prim and element.attribute and (element.transform is not None or element.value is not None):
            driving[(element.prim, element.attribute)] = index
    return driving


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

#: The transform operation a wire names to set each part of a prim's pose.
_POSE_OPERATIONS = {"translate": "xformOp:translate", "rotate": "xformOp:rotateXYZ", "scale": "xformOp:scale"}

#: Each Preview Surface input a Scene reports and edits on a prim bound to the material, and
#: how many numbers its value is, as the stage lists them.
MATERIAL_PROPERTIES = dict(_native.editable_material_inputs())

#: The type of the prims a MaterialX document's inputs are shown on.
MATERIAL = "Material"

#: The namespace of the attribute each blend shape's weight is read from, and a wire drives, on
#: the mesh or a prim above it, or on its skeleton's animation: `blendShape:jawOpen`.
BLEND_SHAPE_WEIGHT_NAMESPACE = _native.BLEND_SHAPE_WEIGHT_NAMESPACE

#: The namespace of the attribute of a skeleton a transform wired onto it poses one of its
#: joints relative to its parent through, the joint's path with `:` for `/`:
#: `joint:Armature:Hips`.
JOINT_POSE_NAMESPACE = _native.JOINT_POSE_NAMESPACE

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


def rows_of_the_prims(
    stage: _native.SceneStage,
    driven: "Mapping[_DrivenAttribute, int]" = {},
    unshown: "Callable[[str, str, int, str], None]" = lambda *_: None,
    document_inputs: "Callable[[str, str | None], Mapping[str, DocumentInput]]" = lambda *_: {},
) -> "list[NodeContentsRow]":
    """Each prim of `stage` as a row of the node's contents, parents before their children,
    with its translate, rotate and scale when it has a transform of its own, the inputs of the
    Preview Surface it is bound to (each a value, or `{"texture": <file>}` where a texture feeds
    it), the weight of each blend shape it holds as `blendShape:<name>`, the transform each
    joint of a skeleton is posed by as `joint:<path>`, 16 numbers row by row multiplying a
    column, and the value of each
    attribute of it in `driven`, each driven by the element of `prim_inputs` it maps to.

    A material prim drawing through a MaterialX document has each of the document's inputs
    `document_inputs` answers for it as a property, described. The row of a prim drawn with such
    a material, or with a Preview Surface, names the material under `also_shows`, the path a
    Scene Render's `material_pictures` names an input of either by.

    A row marks each of its properties a wire drives under `wired`, with that element: a
    material input when a wire drives its Preview Surface's `inputs:` attribute. An
    attribute driven by a name the row already shows for something else, such as a material's
    `roughness`, is a separate attribute of the prim, and a material input a texture feeds is
    not changed by a wire on its `inputs:` attribute; the row neither shows nor marks either:
    `unshown` is called with the prim and attribute the wire names, its element, and why and
    what to name instead."""
    driven_by_prim: "dict[str, list[tuple[str, int]]]" = {}
    for (prim, attribute), element in driven.items():
        driven_by_prim.setdefault(prim, []).append((attribute, element))
    prims = stage.prims()
    inputs_of_the_material = {
        path: document_inputs(*source)
        for path, type_name in prims
        if type_name == MATERIAL and (source := stage.materialx_source_of(path)) is not None
    }
    material_inputs_of = {path: stage.material_inputs_of(path) for path, _ in prims}
    surface_of = {
        path: stage.bound_surface_of(path)
        for path, material_inputs in material_inputs_of.items()
        if material_inputs is not None
    }
    texture_feeding: "dict[_DrivenAttribute, str]" = {
        (surface, f"inputs:{name}"): texture
        for path, surface in surface_of.items()
        if surface is not None
        for name, _, texture in material_inputs_of[path] or ()
        if texture is not None
    }

    def unshown_as_a_texture_feeds_it(prim: str, attribute: str, element: int) -> None:
        name = attribute.removeprefix("inputs:")
        texture = texture_feeding[(prim, attribute)]
        unshown(
            prim,
            attribute,
            element,
            f"A texture feeds it, so the number changes nothing. To fix: take {texture} off its {name}",
        )

    rows: "list[NodeContentsRow]" = []
    for path, type_name in prims:
        row: NodeContentsRow = {"path": path, "kind": type_name}
        properties: "dict[str, Any]" = {}
        wired: "dict[str, WiredProperty]" = {}
        pose = stage.pose_of(path)
        if pose is not None:
            for name, part in zip(POSE_PROPERTIES, pose):
                properties[name] = list(part)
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
        surface = surface_of.get(path)
        for name, _, texture in material_inputs or ():
            element = driven.get((surface or "", f"inputs:{name}"))
            if element is None:
                continue
            if texture is not None:
                unshown_as_a_texture_feeds_it(surface or "", f"inputs:{name}", element)
                continue
            wired[name] = {"input": "prim_inputs", "element": element}
        for attribute, element in driven_by_prim.get(path, ()):
            if (path, attribute) in texture_feeding:
                unshown_as_a_texture_feeds_it(path, attribute, element)
                continue
            of_the_document = inputs.get(attribute.removeprefix("inputs:")) if attribute.startswith("inputs:") else None
            if of_the_document is not None:
                if of_the_document.count:
                    wired[attribute.removeprefix("inputs:")] = {"input": "prim_inputs", "element": element}
                else:
                    unshown(path, attribute, element, "It takes a picture, so the number changes nothing. To fix: name an input that takes a number")
                continue
            pose_part = stage.pose_part_set_by(path, attribute)
            if pose_part is not None:
                wired[pose_part] = {"input": "prim_inputs", "element": element}
                continue
            value = stage.driven_value_of(path, attribute)
            if value is None:
                continue
            if attribute.startswith((f"{BLEND_SHAPE_WEIGHT_NAMESPACE}:", f"{JOINT_POSE_NAMESPACE}:")) and attribute in properties:
                # A blend shape's weight or a joint's pose, shown under its own name with the
                # value driven.
                wired[attribute] = {"input": "prim_inputs", "element": element}
                continue
            if attribute in properties:
                instead = (
                    f"to set its {attribute}, name `{_POSE_OPERATIONS[attribute]}`"
                    if attribute in _POSE_OPERATIONS
                    else f"to drive its material's {attribute}, name `{surface}` and `inputs:{attribute}`"
                )
                unshown(
                    path,
                    attribute,
                    element,
                    f"It is an attribute of its own, not the {attribute} its contents show. To fix: {instead}",
                )
                continue
            properties[attribute] = list(value) if isinstance(value, tuple) else value
            wired[attribute] = {"input": "prim_inputs", "element": element}
        if properties:
            row["properties"] = properties
        if wired:
            row["wired"] = wired
        rows.append(row)
    return rows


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


def _numbers(value: Any, count: int) -> "tuple[float, ...] | None":
    """`value` as `count` numbers a 32-bit float holds: a list, or a lone one where `count` is 1."""
    if count == 1:
        items = [value]
    elif isinstance(value, list):
        items = value
    else:
        return None
    if (
        len(items) != count
        or not all(isinstance(item, Real) and not isinstance(item, bool) for item in items)
    ):
        return None
    numbers = tuple(float(item) for item in items)
    return numbers if all(abs(number) <= LARGEST_32_BIT_FLOAT for number in numbers) else None


def _numbers_for(document_input: DocumentInput, value: Any) -> "tuple[float, ...] | None":
    """`value` as the numbers `document_input` takes, or `None` for a value it does not."""
    kind = document_input.description["kind"]
    if kind == "toggle":
        return (float(value),) if isinstance(value, bool) else None
    numbers = _numbers(value, document_input.count) if document_input.count else None
    if numbers is not None and kind == "integer" and not (
        numbers[0].is_integer() and abs(numbers[0]) <= GREATEST_WHOLE_NUMBER
    ):
        return None
    return numbers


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
            given = _numbers_for(of_the_document[name], value)
            if given is None:
                raise ValueError(_what_the_input_takes(name, value, of_the_document[name]))
            document[name] = given
            continue
        count = 3 if name in POSE_PROPERTIES else MATERIAL_PROPERTIES.get(name)
        numbers = _numbers(value, count) if count is not None else None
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


def _what_the_input_takes(name: str, value: Any, document_input: DocumentInput) -> str:
    kind = document_input.description["kind"]
    if kind == "image":
        return f"Scene cannot set {name}: it takes a picture, which the MaterialX document names"
    takes = {"number": "a number", "integer": "a whole number", "toggle": "true or false"}.get(
        kind, f"a list of {document_input.count} numbers"
    )
    return f"Scene cannot set {name} to {value!r}. To fix: send {takes}"


def line_of_the_prim(row: NodeContentsRow, bound: bool) -> str:
    """A prim's row as `<path> <type>`, with ` <name>=<value>` for each part of its pose that
    does something, such as ` translate=(x, y, z)`, and each attribute a wire drives; the
    material inputs of a prim `bound` to a Preview Surface, and those of a material's MaterialX
    document, are left to its row, and an unbound prim's property named as one is an attribute a
    wire drives."""
    line = f"{row['path']} {row['kind'] or 'typeless'}"
    properties = row.get("properties", {})
    described = row.get("described", {})
    for name, value in properties.items():
        if name in described or (bound and name in MATERIAL_PROPERTIES) or _POSE_IDENTITY.get(name) == value:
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
        "Wire a number into an element of `prim_inputs`, naming a prim and one of its "
        "attributes, and the number drives that attribute live, without saving it in "
        "`overrides`. Take the element out and the prim keeps its own value. Wire a "
        "Transform into an element's `transform` instead, such as Face landmarks' "
        "`head_transform`, and it drives a `matrix4d`, such as a FaceAnchor's "
        "`headTransform`, over the element's number.\n\n"
        "A character's blend shapes are weighed by numbers wired into the "
        "`blendShape:<name>` attribute of its mesh, or of the node above it, such as "
        "`blendShape:jawOpen`, and its skeleton's joints are posed by Transforms wired into "
        "the skeleton's `joint:<path>` attributes, such as `joint:Armature:Hips`, each relative "
        "to the joint above it. A file's own animation is not played: a SkelAnimation gives "
        "only the blend shape weights it holds, and the skeleton rests in its rest pose until "
        "a wire poses it.\n\n"
        "Link `stage` to a Scene Render node to draw the scene."
    ),
)
@node(execution="continuous")
def Scene(
    *,
    scene: Input[Annotated[Asset, AssetMedia("scene")] | None] = Input(None),
    overrides: Input[
        Annotated[
            str,
            Description(
                "The stage's override layer as USDA text: every edit made to the scene, "
                "stronger than the file. Empty holds no edits."
            ),
        ]
    ] = Input(""),
    prim_inputs: PinGroup[PrimInput],
    prims: OutputPin[
        Annotated[
            list[str],
            Description(
                "Each prim of the stage as its path and type, parents before their children, "
                "with each part of its pose that moves, turns or scales it, and each attribute "
                "a wire drives"
            ),
        ]
    ],
    stage: OutputPin[
        Annotated[
            SceneState,
            Description(
                "The stage as it stands, its edits and wired numbers with it, for a Scene "
                "Render node to draw"
            ),
        ]
    ],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Opens the scene its `scene` names under the override layer its `overrides` holds, again
    whenever either changes, and hands on the stage's prims, and at every drive the stage itself
    as `stage`, for a Scene Render node to draw.

    Each opening reports the stage's prims as the node's contents, so a client lists them on
    the node, and a client's edit of a prim's pose or material is made on the open stage and answered
    as the new `overrides`, which the runtime sets as the client's value set. Each drive, once a
    frame, drives the prim attributes `prim_inputs` names with the numbers wired into them, in
    the stage's wired layer, and lets go of each no element drives any more; the prims they move
    are handed on at the next look, as a client reads the contents at a person's pace. While no
    scene is chosen, or the one chosen cannot be opened, the node reports itself not ready,
    saying why, holds no contents, and tries again at each look until it opens.
    """
    opened_from: "_OpenedFrom | None" = None
    # The open stage, and its scratch folder until a newer opening replaces it.
    opened: "_OpenedScene | None" = None
    # Whether an edit changed the open stage since its prims were last handed on.
    edited_since_the_prims_were_handed_on = False
    # While the value sets of edits made on the open stage are on their way, the `overrides`
    # texts the input passes through to catch up with the stage, oldest first: the text from
    # before the first edit, then each answered. The input showing any of them at or after the
    # last it showed is still catching up; any other text is a change from elsewhere.
    overrides_on_their_way: "list[str]" = []
    # Until when the input is given to catch up, from the last edit answered.
    on_their_way_until = 0.0
    editor_named = False
    # What the open stage's wired layer drives each attribute to.
    driving: "dict[_DrivenAttribute, float | tuple[float, ...]]" = {}
    # Why each attribute a wire names is not driven, so each reason is logged once.
    not_driven: "dict[_DrivenAttribute, str]" = {}
    # Each driven attribute whose row shows another property by its name, logged once.
    unshown_wires: "set[_DrivenAttribute]" = set()
    # The element driving each attribute, as the rows last handed on mark it.
    marked: "dict[_DrivenAttribute, int]" = {}
    # The inputs of the MaterialX documents the stage's materials draw through.
    documents = DocumentsInputs(log.warning)
    # The context of the last look, which an edit finding the stage behind the inputs opens
    # them through.
    context_of_the_last_look: "RuntimeContextLimitedAccess | None" = None
    # When the node last looked, and at which inputs: inputs other than those open the stage
    # again at once, without waiting for the next look.
    last_looked_at = -math.inf
    last_looked_for: "_OpenedFrom | None" = None

    def open_from(ctx: RuntimeContextLimitedAccess, wanted: _OpenedFrom) -> "tuple[_OpenedScene, str]":
        """The stage `wanted` opens to and the scene file's path; raises `ValueError` or
        `LookupError` saying why it cannot open."""
        source = ctx.asset_content_path(wanted.scene.asset, wanted.scene.from_project)
        return _OpenedScene(source, wanted.overrides), source

    def stage_following(ctx: RuntimeContextLimitedAccess, wanted: _OpenedFrom) -> "tuple[_OpenedScene, str]":
        """The stage as `wanted` says, driven by no wire, and the scene file's path: the open one
        under its override layer where the scene and its file are the same, so changing one prim
        reads no scene file again, or else one newly opened. Raises as `open_from` does, the open stage keeping
        the override layer it had."""
        if (
            opened is None
            or opened_from is None
            or wanted.scene != opened_from.scene
            or not opened.reads_its_file_as_it_is()
        ):
            opening = open_from(ctx, wanted)
            driving.clear()
            return opening
        opened.stage.replace_overrides(wanted.overrides)
        for attribute in list(driving):
            opened.stage.stop_driving(*attribute)
            del driving[attribute]
        return opened, opened.source

    def edit_the_contents(edit: "dict[str, Any]") -> "dict[str, Any]":
        nonlocal opened, opened_from, edited_since_the_prims_were_handed_on, on_their_way_until
        chosen = scene.get()
        if chosen is None or context_of_the_last_look is None:
            raise ValueError("Scene has no scene open, so it edits no prim")
        # Every value set made before this edit has reached the inputs, so a stage that is not
        # what they say holds a change it must not keep: an edit whose transaction was refused,
        # or one whose value set never came, or it misses one made elsewhere. It follows them.
        wanted = _OpenedFrom(chosen, overrides.get())
        editing = opened
        if editing is None or wanted != opened_from:
            editing, _ = stage_following(context_of_the_last_look, wanted)
            # It follows the inputs, so an edit refused below leaves the stage what they say.
            opened, opened_from = editing, wanted
            overrides_on_their_way.clear()
            edited_since_the_prims_were_handed_on = True
        apply_the_edit(editing.stage, the_edit_of_a_prim(edit, partial(document_inputs_on, editing.stage)))
        overrides_after_the_edit = editing.stage.overrides_usda()
        # The stage already holds the edit, so the value set it comes back as opens nothing
        # again, nor does any text the input passes through on its way there.
        if not overrides_on_their_way:
            overrides_on_their_way.append(wanted.overrides)
        overrides_on_their_way.append(overrides_after_the_edit)
        on_their_way_until = time.monotonic() + SCENE_WAITS_FOR_AN_EDIT_TO_REACH_ITS_INPUT_S
        opened_from = wanted._replace(overrides=overrides_after_the_edit)
        edited_since_the_prims_were_handed_on = True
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
        if wanted.overrides in overrides_on_their_way and time.monotonic() < on_their_way_until:
            del overrides_on_their_way[: overrides_on_their_way.index(wanted.overrides)]
            if len(overrides_on_their_way) > 1:
                return True
        overrides_on_their_way.clear()
        return False

    def warn_of_an_unshown_wire(prim: str, attribute: str, element: int, why: str) -> None:
        if (prim, attribute) in unshown_wires:
            return
        unshown_wires.add((prim, attribute))
        log.warning(f"Scene's `prim_inputs` element {element} drives {attribute!r} of {prim}, which its contents do not show. {why}")

    def drive_the_wired_attributes(
        stage: _native.SceneStage, wired: "dict[_DrivenAttribute, float | tuple[float, ...]]"
    ) -> bool:
        """Drive each attribute in `wired` to its number or transform on `stage`, and let go of
        each it drove that `wired` leaves out; whether anything it drives changed."""
        changed = False
        for attribute in [attribute for attribute in driving if attribute not in wired]:
            stage.stop_driving(*attribute)
            del driving[attribute]
            changed = True
        for attribute in [attribute for attribute in not_driven if attribute not in wired]:
            del not_driven[attribute]
        unshown_wires.intersection_update(wired)
        for attribute, value in wired.items():
            if driving.get(attribute) == value:
                continue
            try:
                numbers = value if isinstance(value, tuple) else (value,)
                if not all(math.isfinite(number) for number in numbers):
                    # No stage value, nor the state a Scene Render reads, holds one.
                    raise ValueError(f"a wired number must be finite, and this one is {value}")
                if any(abs(number) > LARGEST_32_BIT_FLOAT for number in numbers):
                    raise ValueError(f"a wired number must fit a 32-bit float, and this one is {value}")
                stage.drive(*attribute, value)
            except ValueError as refusal:
                if not_driven.get(attribute) != str(refusal):
                    not_driven[attribute] = str(refusal)
                    prim, name = attribute
                    log.warning(f"Scene drives no {name} of {prim}: {refusal}")
                if attribute in driving:
                    stage.stop_driving(*attribute)
                    del driving[attribute]
                    changed = True
                continue
            not_driven.pop(attribute, None)
            driving[attribute] = value
            changed = True
        return changed

    def hand_on_the_prims(
        ctx: RuntimeContextLimitedAccess, stage: _native.SceneStage, rows: "list[NodeContentsRow]"
    ) -> "list[str]":
        lines = [line_of_the_prim(row, stage.material_inputs_of(row["path"]) is not None) for row in rows]
        prims.write(lines)
        ctx.report_contents(rows)
        return lines

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal last_looked_at, last_looked_for, edited_since_the_prims_were_handed_on
        now = time.monotonic()
        chosen = scene.get()
        wanted = None if chosen is None else _OpenedFrom(chosen, overrides.get())
        if (
            wanted != last_looked_for
            or now - last_looked_at >= SCENE_INTERVAL_BETWEEN_LOOKS_MS / 1000
        ):
            last_looked_at, last_looked_for = now, wanted
            look(ctx)
        elif opened is not None and drive_the_wired_attributes(
            opened.stage, the_attributes_the_wires_drive(prim_inputs.get())
        ):
            edited_since_the_prims_were_handed_on = True
        # Sent at every drive, so a node linked after the stage opened draws it at once.
        if opened is not None and opened_from is not None:
            stage.write(
                SceneState(
                    opened.source,
                    opened_from.overrides,
                    tuple((prim, name, value) for (prim, name), value in driving.items()),
                )
            )

    def look(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal opened_from, opened, edited_since_the_prims_were_handed_on, editor_named
        nonlocal context_of_the_last_look
        context_of_the_last_look = ctx
        if not editor_named:
            ctx.edit_contents_with(edit_the_contents)
            editor_named = True
        chosen = scene.get()
        elements = prim_inputs.get()
        wired = the_attributes_the_wires_drive(elements)
        driving_elements = the_elements_driving(elements)

        def marks() -> "dict[_DrivenAttribute, int]":
            return {attribute: driving_elements[attribute] for attribute in driving if attribute in driving_elements}

        def rows_of(stage: _native.SceneStage) -> "list[NodeContentsRow]":
            nonlocal marked
            marked = marks()
            # Asked once for each document, as inputs read between two materials' rows would be told of to one.
            return rows_of_the_prims(stage, marked, warn_of_an_unshown_wire, cache(documents.of))
        if chosen is None:
            if opened is not None:
                ctx.report_contents(None)
            opened_from, opened = None, None
            overrides_on_their_way.clear()
            ctx.report_not_ready(
                "Scene names no scene file. To fix: set its `scene` input to a .usd, .usda, "
                ".usdc, .usdz, .gltf or .glb file imported into the project"
            )
            return
        wanted = _OpenedFrom(chosen, overrides.get())
        if (
            overrides_on_their_way
            and opened_from is not None
            and still_catching_up_with_the_stage(wanted)
        ):
            # The stage holds edits whose value sets are on their way; its prims are handed on
            # once they land, so an edit whose transaction is refused is never shown. The wired
            # numbers drive it meanwhile, as they never reach the override layer.
            if opened is not None and drive_the_wired_attributes(opened.stage, wired):
                edited_since_the_prims_were_handed_on = True
            return
        if wanted == opened_from:
            if opened is not None and (
                drive_the_wired_attributes(opened.stage, wired)
                or edited_since_the_prims_were_handed_on
                or marks() != marked
                or documents.some_became_ready()
            ):
                hand_on_the_prims(ctx, opened.stage, rows_of(opened.stage))
                edited_since_the_prims_were_handed_on = False
            return
        try:
            opening, source = stage_following(ctx, wanted)
            drive_the_wired_attributes(opening.stage, wired)
            rows = rows_of(opening.stage)
            lacked = opening.stage.overridden_prims_the_scene_lacks()
        except (ValueError, LookupError) as failure:
            if opened is not None:
                ctx.report_contents(None)
            # Forgotten, so going back to the inputs it last opened with opens them again.
            opened_from, opened = None, None
            overrides_on_their_way.clear()
            ctx.report_not_ready(f"Scene cannot open: {failure}")
            return
        opened, opened_from = opening, wanted
        edited_since_the_prims_were_handed_on = False
        overrides_on_their_way.clear()
        lines = hand_on_the_prims(ctx, opening.stage, rows)
        logged = lines[:MOST_PRIMS_LOGGED]
        if len(lines) > len(logged):
            logged.append(f"and {len(lines) - len(logged)} more")
        log.info(f"Scene opened {Path(source).name} with {len(lines)} prims:\n" + "\n".join(logged))
        if lacked:
            log.warning(
                f"Scene keeps its edits of {', '.join(lacked)}, which {Path(source).name} lacks: they "
                "stay in its overrides and apply again to a scene that has those prims. Clear "
                "overrides to drop them."
            )
        ctx.report_ready()

    return each_frame
