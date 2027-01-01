# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The Material node: opens a MaterialX document, or takes an object's own material from a scene,
and hands it on for any number of objects to be drawn with.

It adds no shading of its own: a Model or Instances node linked to it carries it down the scene
wire, and Scene Render draws every object that names it with the one material.
"""

from __future__ import annotations

import json
import os
import time
from dataclasses import dataclass
from pathlib import Path
from typing import Annotated, Any, Callable, Mapping, NamedTuple

from tatolab.sdk import (
    Asset,
    Color,
    Description,
    Input,
    InputPin,
    Label,
    NodeContentsRow,
    OutputPin,
    PinGroup,
    PinMeaning,
    PropertyDescription,
    RuntimeContextFullAccess,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    Texture,
    TexturePixelFormats,
    Vector3,
    WiredProperty,
    computed,
    log,
    node,
)

from . import _native
from .light import linear_light_of
from .material_lit_ball import LitBall
from .materialx_inputs import DocumentInput, DocumentsInputs, numbers_for, what_the_input_takes
from .model import ScenePrims
from .scene_render_card_images import CARD_VIDEO_FORMAT
from .scene_render_targets import RENDER_TEXTURE_FORMAT
from .scene_state import GivenMaterialValue, MaterialState, PictureOfAMaterial, SceneState

#: The one row of a Material's contents: the material, with every input it has.
MATERIAL_ROW_PATH = "/Material"
MATERIAL_ROW_KIND = "Material"

#: How long after answering an edit a Material goes by what it answered while its `values` input
#: has not caught up with it.
MATERIAL_WAITS_FOR_AN_EDIT_TO_REACH_ITS_INPUT_S = 2.0

#: How many frames of each live picture are kept from being drawn over: the newest, and the one
#: before it, which a frame drawn from the material may still read.
PICTURES_HELD = 2


@dataclass(frozen=True)
class MaterialInput:
    """One element of a Material's `inputs`: an input of the material its wire drives."""

    picture: InputPin[
        Annotated[
            Texture,
            TexturePixelFormats(CARD_VIDEO_FORMAT),
            StreamDelivery("newest"),
            Description("A live picture the input reads in place of its file or its value"),
            Label("Picture"),
        ]
    ]
    input: Annotated[
        str,
        Description(
            "The input, as the node's contents name it: a node of the document and its input, such "
            "as `parquet_surface:specular_roughness`, or a Preview Surface's, such as `roughness`."
        ),
    ] = ""
    number: Annotated[
        float | None,
        Description("The number the input takes, in each of its components. With none, it keeps its own value."),
    ] = None
    color: Annotated[
        Color | None, Description("The color a color input takes, in place of a number.")
    ] = None
    vector: Annotated[
        Vector3 | None, Description("The three numbers a vector input takes, in place of a number.")
    ] = None


class TakenMaterial(NamedTuple):
    """The material a Material node hands on, before any value of the node's own."""

    #: The `.mtlx` document it draws through, or the scene file it is one of.
    document: str
    #: Its name in the document, or its prim's path in the scene file.
    material: str
    #: The values the scene it is taken from gives its inputs, by each input's name.
    values: "Mapping[str, tuple[float, ...]]"
    #: The prim under it that holds its inputs, empty for the material itself.
    held_by: str = ""
    #: Its inputs where it is a Preview Surface; one drawn through a document has the document's.
    inputs: "Mapping[str, DocumentInput] | None" = None


def _the_document(path: str, material: str) -> TakenMaterial:
    """`material` of the MaterialX document at `path`, or its first. Raises `ValueError` for a file
    that is none."""
    if not os.path.isfile(path):
        raise ValueError(f"its document {Path(path).name} is missing. To fix: import it again or pick another")
    if Path(path).suffix.lower() != ".mtlx":
        raise ValueError(
            f"{Path(path).name} is not a MaterialX document. To fix: pick a .mtlx file, or link a "
            "scene to `scene` and name one of its objects in `taken_from`"
        )
    if material.startswith("/"):
        raise ValueError(f"{material} is not the name of a material in {Path(path).name}")
    return TakenMaterial(path, material, {})


def _preview_surface_input(name: str, count: int, value: Any) -> DocumentInput:
    """An input of a Preview Surface as a client shows and edits it."""
    words = "".join(f" {letter.lower()}" if letter.isupper() else letter for letter in name)
    description: PropertyDescription = {
        "label": words.capitalize(),
        "kind": "image" if count == 0 else "color" if count == 3 else "number",
        "default": list(value) if isinstance(value, tuple) else value,
    }
    if count:
        description["minimum"] = 0.0
    if count == 1:
        description["maximum"] = 1.0
    return DocumentInput(description, count)


def material_of_the_object(scene: SceneState, stage: _native.SceneStage, path: str) -> TakenMaterial:
    """The material the object at `path` of `scene`, open as `stage`, is drawn with, holding the
    values the scene gives it. Raises `ValueError` where it has none of its own."""
    material = stage.bound_material_of(path)
    if material is None:
        raise ValueError(f"{path} is drawn with no material of its own")
    source = stage.materialx_source_of(material)
    if source is not None:
        document, name = source
        given = {name_: tuple(numbers) for name_, numbers in stage.given_materialx_values_of(material)}
        return TakenMaterial(document, name or "", given, inputs=None)
    surface = stage.bound_surface_of(path)
    if surface is None or not surface.startswith(material + "/"):
        raise ValueError(f"the material of {path}, {material}, holds no surface a Material can take")
    values: "dict[str, tuple[float, ...]]" = {}
    inputs: "dict[str, DocumentInput]" = {}
    for name, value, texture in stage.material_inputs_of(path) or ():
        if texture is None and value is not None:
            numbers = value if isinstance(value, tuple) else (value,)
            values[name] = tuple(float(number) for number in numbers)
            inputs[name] = _preview_surface_input(name, len(numbers), value)
        else:
            inputs[name] = _preview_surface_input(name, 0, {"texture": texture})
    return TakenMaterial(scene.source, material, values, surface.removeprefix(material + "/"), inputs)


def values_held_in(text: str) -> "dict[str, tuple[float, ...]]":
    """The values a Material's `values` input holds, by each input's name; raises `ValueError` for
    text that is not one JSON object of numbers."""
    if not text.strip():
        return {}
    held = json.loads(text)
    if not isinstance(held, dict):
        raise ValueError("it is not one JSON object")
    values: "dict[str, tuple[float, ...]]" = {}
    for name, value in held.items():
        numbers = value if isinstance(value, list) else [value]
        if not 1 <= len(numbers) <= 4 or not all(isinstance(number, (int, float)) for number in numbers):
            raise ValueError(f"{name} is not one to four numbers")
        values[name] = tuple(float(number) for number in numbers)
    return values


def text_holding(values: "Mapping[str, tuple[float, ...]]") -> str:
    """`values` as `values_held_in` reads them."""
    return json.dumps(
        {name: numbers[0] if len(numbers) == 1 else list(numbers) for name, numbers in values.items()}, sort_keys=True
    )


def wired_into(name: str, element: Any, takes: "DocumentInput | None") -> "tuple[float, ...] | None":
    """The numbers `element` drives the input `name` to, or `None` where nothing but a picture is
    wired into it. Raises `ValueError` for a color or vector an input of one number is given, or a
    number one that takes a picture alone is; `takes` is `None` while what it takes is not known."""
    if element.color is not None:
        numbers = linear_light_of(element.color)
        if takes is not None and takes.count == 4:
            numbers = (*numbers, element.color.alpha)
    elif element.vector is not None:
        numbers = (element.vector.x, element.vector.y, element.vector.z)
    elif element.number is not None:
        numbers = (float(element.number),)
    else:
        return None
    if takes is not None and (not takes.count or len(numbers) not in (1, takes.count)):
        kind = "a picture" if takes.description["kind"] == "image" else takes.description["kind"]
        raise ValueError(f"{name} takes {kind}, not the value wired into it")
    return numbers


class _Pictures:
    """The live pictures the elements of `inputs` hold, each kept from being drawn over by its
    producer while an object may be drawn from it."""

    def __init__(self) -> None:
        self._held: "dict[int, tuple[str, list[Texture]]]" = {}

    def take_up(self, elements: "list[Any]") -> "tuple[PictureOfAMaterial, ...]":
        """The newest frame of each element's picture, a new one read where it arrived."""
        self._held = {place: held for place, held in self._held.items() if place < len(elements)}
        for place, element in enumerate(elements):
            arrived = element.picture.read()
            named, frames = self._held.get(place, (element.input, []))
            if named != element.input:
                frames = []
            if isinstance(arrived, Texture):
                frames = [*frames, arrived][-PICTURES_HELD:]
            self._held[place] = (element.input, frames)
        return tuple(PictureOfAMaterial(name, frames[-1]) for name, frames in self._held.values() if name and frames)


@node.meta(
    category="Sources",
    description=(
        "Open a MaterialX material and draw any number of objects with it. Pick a .mtlx file you "
        "imported in its `document` input, and name one of its materials in `material_name` where "
        "it holds more than one. Link its `material` to the `material` of Model and Instances "
        "nodes: all of them are drawn with the one material, and a change shows on all of them.\n\n"
        "To start from an object's own material instead, link a Scene node's `stage` to `scene` and "
        "name the object in `taken_from`, such as `/World/Chair`. The Material keeps the values the "
        "material has there.\n\n"
        "The node's contents hold every input of the material, each edited through the runtime's "
        "`edit_node_contents`, which keeps the value in `values`. Wire a number, a color, a vector "
        "or a live picture into an element of `inputs` that names one of them, and it drives that "
        "input live without saving it.\n\n"
        "Turn on `preview` and `lit_ball` is a small picture of the material on a lit ball, drawn "
        "again as the material changes."
    ),
    conversion={"inputs.picture": "material"},
)
@node(execution="continuous")
def Material(
    *,
    document: Input[
        Annotated[Asset, Description("The .mtlx file the material is of, imported into the project")] | None
    ] = Input(None),
    material_name: Input[
        Annotated[str, Description("The name of the material in the document; empty for its first")]
    ] = Input(""),
    scene: InputPin[
        Annotated[
            SceneState,
            StreamDelivery("newest"),
            Description("A scene to take an object's own material from, with `taken_from`"),
        ]
    ],
    taken_from: Input[
        Annotated[
            str,
            Description(
                "An object of the scene linked to `scene` whose own material this is, by its path, "
                "such as `/World/Chair`, in place of `document`"
            ),
        ]
    ] = Input(""),
    values: Input[
        Annotated[
            str,
            Description(
                "The values edited over the material's own, as one JSON object by input. Empty "
                "holds no edits."
            ),
        ]
    ] = Input(""),
    inputs: PinGroup[MaterialInput],
    preview: Input[
        Annotated[
            bool,
            Description(
                "Whether `lit_ball` is drawn, as a client showing it turns on; off, it costs nothing"
            ),
        ]
    ] = Input(False),
    material: OutputPin[
        Annotated[
            MaterialState,
            PinMeaning("a material"),
            Description("The material, for any Model or Instances node to be drawn with"),
        ]
    ],
    lit_ball: OutputPin[
        Annotated[
            Texture,
            TexturePixelFormats(RENDER_TEXTURE_FORMAT),
            Description("A small picture of the material on a lit ball, while `preview` is on"),
        ]
    ],
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Sends on as `material`, at every look, the material `document` or `taken_from` names with the
    values edited and wired over its own, and reports its inputs as the node's contents. While
    neither names one it sends nothing, and says why. While `preview` is on, it draws the material
    on a small lit ball too."""
    # Built off the frame thread, and only once a client asks for it.
    ball = computed(lambda: LitBall(ctx, lit_ball) if preview.get() else None)
    newest: "SceneState | None" = None
    scene_prims = ScenePrims()
    documents = DocumentsInputs(log.warning)
    pictures = _Pictures()
    taken: "TakenMaterial | None" = None
    taken_for: Any = None
    not_ready: "str | None" = "never looked"
    reported: "list[NodeContentsRow] | None" = None
    editor_named = False
    # The texts `values` passes through to catch up with the edits answered, oldest first, and
    # until when it is given to.
    on_their_way: "list[str]" = []
    on_their_way_until = 0.0

    def the_material(ctx: RuntimeContextLimitedAccess) -> TakenMaterial:
        """The material the inputs name. Raises `ValueError` saying why there is none."""
        nonlocal taken, taken_for
        path = taken_from.get().strip()
        if path:
            if newest is None:
                raise ValueError(f"no scene has arrived to take the material of {path} from")
            wanted: Any = (newest.source, newest.overrides, path)
            if taken is None or wanted != taken_for:
                prims = scene_prims.of(newest)
                if path not in prims:
                    raise ValueError(f"{path} is not in {Path(newest.source).name or 'the scene'}")
                taken = material_of_the_object(newest, scene_prims.stage_of(newest), path)
                taken_for = wanted
            return taken
        chosen = document.get()
        if chosen is None:
            raise ValueError(
                "it names no material. To fix: set `document` to a .mtlx file imported into the "
                "project, or link a scene and name one of its objects in `taken_from`"
            )
        try:
            file = ctx.asset_content_path(chosen.asset, chosen.from_project)
        except (LookupError, ValueError) as why:
            raise ValueError(f"its document is not in the project: {why}") from why
        taken, taken_for = _the_document(file, material_name.get().strip()), None
        return taken

    def inputs_of(material_: TakenMaterial, *, wait: bool = False) -> "Mapping[str, DocumentInput]":
        if material_.inputs is not None:
            return material_.inputs
        return documents.of(material_.document, material_.material or None, wait=wait)

    def values_as_edited() -> str:
        """The text of `values`, or of the last edit answered while the input catches up."""
        text = values.get()
        if on_their_way:
            if text in on_their_way[:-1] and time.monotonic() < on_their_way_until:
                del on_their_way[: on_their_way.index(text)]
                return on_their_way[-1]
            on_their_way.clear()
        return text

    def edit_the_contents(edit: "dict[str, Any]") -> "dict[str, Any]":
        nonlocal on_their_way_until
        properties = edit.get("properties")
        if edit.get("path") != MATERIAL_ROW_PATH or not isinstance(properties, dict) or not properties:
            raise ValueError(
                "Material edits its inputs. To fix: send "
                f'{{"path": "{MATERIAL_ROW_PATH}", "properties": {{"<input>": <value>}}}}'
            )
        if taken is None:
            raise ValueError("Material has no material open, so it edits no input")
        held = inputs_of(taken, wait=True)
        text = values_as_edited()
        edited = values_held_in(text)
        for name, value in properties.items():
            if name not in held:
                raise ValueError(f"Material has no input {name} to set")
            numbers = numbers_for(held[name], value)
            if numbers is None:
                raise ValueError(what_the_input_takes("Material", name, value, held[name]))
            edited[name] = numbers
        answered = text_holding(edited)
        if not on_their_way:
            on_their_way.append(text)
        on_their_way.append(answered)
        on_their_way_until = time.monotonic() + MATERIAL_WAITS_FOR_AN_EDIT_TO_REACH_ITS_INPUT_S
        return {"values": answered}

    def row_of(
        held: "Mapping[str, DocumentInput]",
        given: "Mapping[str, tuple[float, ...]]",
        wired: "Mapping[str, int]",
    ) -> NodeContentsRow:
        row: NodeContentsRow = {"path": MATERIAL_ROW_PATH, "kind": MATERIAL_ROW_KIND}
        if held:
            row["properties"] = {
                name: each.shown(given[name]) if each.count and name in given else each.value
                for name, each in held.items()
            }
            row["described"] = {name: each.description for name, each in held.items()}
        marks: "dict[str, WiredProperty]" = {
            name: {"input": "inputs", "element": place} for name, place in wired.items() if name in held
        }
        if marks:
            row["wired"] = marks
        return row

    def each_look(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal newest, not_ready, reported, editor_named
        if not editor_named:
            ctx.edit_contents_with(edit_the_contents)
            editor_named = True
        arrived = scene.read()
        if isinstance(arrived, SceneState):
            newest = arrived
        elements = list(inputs.get())
        frames = pictures.take_up(elements)
        why: "str | None" = None
        contents: "list[NodeContentsRow] | None" = None
        try:
            opened = the_material(ctx)
        except ValueError as failure:
            why = f"Material hands on no material: {failure}"
        else:
            held = inputs_of(opened)
            given = dict(opened.values)
            try:
                given.update(values_held_in(values_as_edited()))
            except ValueError as failure:
                why = f"Material leaves out its edited values: {failure}"
            wired: "dict[str, int]" = {}
            for place, element in enumerate(elements):
                if not element.input:
                    continue
                if held and element.input not in held:
                    why = why or f"Material has no input {element.input} for the wire into it"
                    continue
                try:
                    numbers = wired_into(element.input, element, held.get(element.input))
                except ValueError as failure:
                    why = why or f"Material leaves out a wire: {failure}"
                    continue
                if numbers is not None:
                    given[element.input] = numbers
                if numbers is not None or any(frame.input == element.input for frame in frames):
                    wired[element.input] = place
            each_given: "tuple[GivenMaterialValue, ...]" = tuple(
                (opened.held_by, f"inputs:{name}", numbers)
                for name, numbers in sorted(given.items())
                if not held or (name in held and held[name].count)
            )
            state = MaterialState(ctx.node_name, opened.document, opened.material, each_given, frames)
            material.write(state)
            shown_on = ball.get()
            if shown_on is not None:
                shown_on.show(ctx, state)
            contents = [row_of(held, given, wired)]
        if contents != reported:
            ctx.report_contents(contents)
            reported = contents
        if why != not_ready:
            if why is None:
                ctx.report_ready()
            else:
                ctx.report_not_ready(why)
            not_ready = why

    return each_look
