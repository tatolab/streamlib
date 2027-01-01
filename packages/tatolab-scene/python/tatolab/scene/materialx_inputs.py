# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The inputs of a MaterialX document's nodes, as a client shows and edits them, and the values a
stage gives them as the document's shader takes them.

An input is named by its node and its own name with `:` between them, such as
`parquet_surface:specular_roughness`, a node in a node graph with its graph's name before it.
"""

from __future__ import annotations

import os
import re
from collections.abc import Callable, Sequence
from concurrent.futures import Future, ThreadPoolExecutor
from dataclasses import dataclass
from numbers import Real
from pathlib import Path
from typing import Any

from tatolab.sdk import PropertyDescription

from .materialx_relief import with_the_documents_relief
from .materialx_shaders import (
    ENVIRONMENT_TEXTURES,
    PIXEL_UNIFORM_BUFFER,
    GeneratedMaterialShader,
    generated_shader_of,
    the_document_at,
)

#: What each MaterialX type is shown as and how many numbers its value is. A value of any other
#: type, such as a matrix or a name, is not shown.
_KINDS: "dict[str, tuple[str, int]]" = {
    "float": ("number", 1),
    "integer": ("integer", 1),
    "boolean": ("toggle", 1),
    "color3": ("color", 3),
    "color4": ("color", 4),
    "vector2": ("vector", 2),
    "vector3": ("vector", 3),
    "vector4": ("vector", 4),
}

#: The input of an image that picks a frame of a file sequence, which no shader reads.
_FRAME_OF_A_SEQUENCE = "frameoffset"


#: The greatest whole number an input is given: a stage holds a given value in 32-bit floats, which
#: hold every whole number up to it.
GREATEST_WHOLE_NUMBER = 1 << 24


@dataclass(frozen=True)
class DocumentInput:
    """One input of a document's nodes: what a client shows it as, and how many numbers its value
    is, 0 for a picture."""

    description: PropertyDescription
    count: int

    @property
    def value(self) -> Any:
        """The document's own value."""
        return self.description["default"]  # type: ignore[typeddict-item]

    def shown(self, numbers: "Sequence[float]") -> Any:
        """The value `numbers`, one of them going to every component, in the shape it is shown;
        the document's own where they are as many as no input of its kind takes, or one no shader
        holds, as it is drawn."""
        if len(numbers) not in (1, self.count) or not _a_shader_holds(numbers):
            return self.value
        if self.count > 1:
            of_each = numbers if len(numbers) == self.count else [numbers[0]] * self.count
            return [_as_written(number) for number in of_each]
        if self.description["kind"] == "toggle":
            return numbers[0] >= 0.5
        return _whole(numbers[0]) if self.description["kind"] == "integer" else _as_written(numbers[0])


def _whole(number: float) -> int:
    """`number` as the whole number a shader holds in 32 bits."""
    return max(-(1 << 31), min(round(number), (1 << 31) - 1))


#: The largest number a shader's 32-bit member holds.
LARGEST_32_BIT_FLOAT = 3.4028234663852886e38


def _a_shader_holds(numbers: "Sequence[float]") -> bool:
    """Whether a shader's 32-bit members hold every one of `numbers`: neither too large nor no number."""
    return all(abs(number) <= LARGEST_32_BIT_FLOAT for number in numbers)


#: The inputs of a document's material, by name.
DocumentInputs = dict[str, DocumentInput]


def members_given(
    shader: GeneratedMaterialShader, given: "Sequence[tuple[str, Sequence[float]]]"
) -> "dict[str, object]":
    """The values `given`, as `SceneStage.given_materialx_values_of` lists them, by the `cbuffer`
    member of `shader` each is held in: one number goes to every component of its input, and a
    value of another number of components than its input's, or one its member cannot hold, is left
    out."""
    values: "dict[str, object]" = {}
    if not given:
        return values
    types = {member.name: member.type_name for member in shader.uniforms.members}
    for name, numbers in given:
        for member in shader.members_by_input.get(name.replace(":", "/"), ()):
            kind, count = _KINDS.get(types.get(member, ""), ("", 0))
            if len(numbers) not in (1, count) or count == 0:
                continue
            if not _a_shader_holds(numbers):
                continue
            if count > 1:
                values[member] = tuple(numbers) if len(numbers) == count else (numbers[0],) * count
            else:
                values[member] = {"toggle": numbers[0] >= 0.5, "integer": _whole(numbers[0])}.get(kind, numbers[0])
    return values


def finite_numbers(value: Any, count: int) -> "tuple[float, ...] | None":
    """`value` as `count` numbers a 32-bit float holds: a list of them, or a lone number where `count` is 1."""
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
    # Comparing NaN is never true, so it holds neither that nor an infinity.
    return numbers if all(abs(number) <= LARGEST_32_BIT_FLOAT for number in numbers) else None


def numbers_for(document_input: DocumentInput, value: Any) -> "tuple[float, ...] | None":
    """`value` as the numbers `document_input` takes, or `None` for a value it does not."""
    kind = document_input.description["kind"]
    if kind == "toggle":
        return (float(value),) if isinstance(value, bool) else None
    numbers = finite_numbers(value, document_input.count) if document_input.count else None
    if numbers is not None and kind == "integer" and not (numbers[0].is_integer() and abs(numbers[0]) <= GREATEST_WHOLE_NUMBER):
        return None
    return numbers


def what_the_input_takes(node: str, name: str, value: Any, document_input: DocumentInput) -> str:
    kind = document_input.description["kind"]
    if kind == "image":
        return f"{node} cannot set {name}: it takes a picture, which the MaterialX document names"
    takes = {"number": "a number", "integer": "a whole number", "toggle": "true or false"}.get(
        kind, f"a list of {document_input.count} numbers"
    )
    return f"{node} cannot set {name} to {value!r}. To fix: send {takes}"


def inputs_of_the_document(document: Path, material: "str | None") -> DocumentInputs:
    """Each input `material` of `document`, or its first, draws with that its shader reads, in the
    shader's order. Raises `MaterialXShaderNotGenerated` where MaterialX writes it no shader."""
    doc = the_document_at(document)
    shader = with_the_documents_relief(
        generated_shader_of(doc, str(document), material, every_input_a_value=True), doc, document, material
    )
    members = {member.name: member for member in shader.uniforms.members}
    opened = shader.pixel_source.index(f"cbuffer {PIXEL_UNIFORM_BUFFER}")
    read = set(re.findall(r"\w+", shader.pixel_source[shader.pixel_source.index("}", opened) :]))
    inputs: DocumentInputs = {}
    for path, held_in in shader.members_by_input.items():
        node_path, _, name = path.rpartition("/")
        node = doc.getDescendant(node_path) if node_path else None
        # The values the generator adds of its own belong to no node of the document's.
        if node is None or node.getSourceUri() or not read.intersection(held_in):
            continue
        declared = _declared(node, name)
        if declared is None or name == _FRAME_OF_A_SEQUENCE:
            continue
        member = held_in[0]
        if member in shader.textures:
            if member in ENVIRONMENT_TEXTURES:
                continue
            kind, count, value = "image", 0, {"texture": shader.textures[member]}
        else:
            # A name the generator writes a number for, such as an image's wrap, is not a number
            # to a person.
            if declared.getType() != members[member].type_name or declared.getType() not in _KINDS:
                continue
            kind, count = _KINDS[declared.getType()]
            value = _shown_by_the_document(members[member].value, kind, count)
        inputs[path.replace("/", ":")] = DocumentInput(
            _description(node, node_path, name, declared, kind, value), count
        )
    return inputs


def _declared(node: Any, name: str) -> Any:
    """What declares `node`'s input `name`: its node definition's, or for a node graph its own."""
    definition = node.getNodeDef() if hasattr(node, "getNodeDef") else None
    return (definition.getActiveInput(name) if definition is not None else None) or node.getActiveInput(name)


def _shown_by_the_document(value: Any, kind: str, count: int) -> Any:
    if count > 1:
        return [_as_written(number) for number in value] if value is not None else [0.0] * count
    if kind == "toggle":
        return bool(value)
    return int(value or 0) if kind == "integer" else _as_written(value or 0.0)


def _as_written(number: float) -> float:
    """`number`, held in 32 bits, as a person wrote it: 0.3, not 0.30000001192092896."""
    return float(f"{number:.7g}")


def _description(node: Any, node_path: str, name: str, declared: Any, kind: str, value: Any) -> PropertyDescription:
    """What a client shows the input `name` of `node` as, by what the document's own input says of
    it, over what its `declared` one does."""
    own = node.getInput(name)

    def said(*attributes: str) -> str:
        for attribute in attributes:
            for element in (own, declared):
                if element is not None and element.getAttribute(attribute):
                    return element.getAttribute(attribute)
        return ""

    description: PropertyDescription = {
        "label": said("uiname") or name.replace("_", " ").strip().capitalize(),
        "kind": kind,  # type: ignore[typeddict-item]
        "default": value,
    }
    folder = said("uifolder")
    # A surface's inputs stand by their own folders, and every other node's under its name.
    of_the_node = "" if node.getType() == "surfaceshader" else node_path
    if group := "/".join(part for part in (of_the_node, folder) if part):
        description["group"] = group
    least, most = _one_number(said("uisoftmin", "uimin")), _one_number(said("uisoftmax", "uimax"))
    if least is not None and kind not in ("toggle", "image"):
        description["minimum"] = least
    if most is not None and kind not in ("toggle", "image"):
        description["maximum"] = most
    return description


def _one_number(written: str) -> "float | None":
    """The number each component of the value `written` is, or `None` where they differ."""
    try:
        numbers = {float(number) for number in written.split(",")}
    except ValueError:
        return None
    return numbers.pop() if len(numbers) == 1 else None


class DocumentsInputs:
    """The inputs of each MaterialX document's material asked for, read once for each writing of
    its file, off the thread that asks: writing its shader takes longer than a frame. A document
    MaterialX writes no shader for has none, `refused` being told why once."""

    def __init__(self, refused: "Callable[[str], None]") -> None:
        self._refused = refused
        self._reading = ThreadPoolExecutor(max_workers=1, thread_name_prefix="materialx-inputs")
        self._read: "dict[tuple[str, str | None], tuple[int, Future[DocumentInputs]]]" = {}
        self._awaited: "set[tuple[str, str | None]]" = set()

    def of(self, document: str, material: "str | None", *, wait: bool = False) -> DocumentInputs:
        """The inputs of `material` of `document`: none while they are being read, unless `wait`."""
        key = (document, material)
        try:
            written = os.stat(document).st_mtime_ns
        except OSError:
            written = 0
        held = self._read.get(key)
        if held is None or held[0] != written:
            held = (written, self._reading.submit(self._inputs_or_none, document, material))
            self._read[key] = held
        if not wait and not held[1].done():
            self._awaited.add(key)
            return {}
        if not wait:
            # Waited for, they are still to be said ready: what was handed on lacks them.
            self._awaited.discard(key)
        return held[1].result()

    def some_became_ready(self) -> bool:
        """Whether inputs `of` answered none for, as they were being read, are read since this
        last said so."""
        ready = {key for key in self._awaited if self._read[key][1].done()}
        self._awaited -= ready
        return bool(ready)

    def _inputs_or_none(self, document: str, material: "str | None") -> DocumentInputs:
        try:
            return inputs_of_the_document(Path(document), material)
        except Exception as failure:  # MaterialX raises its own kinds, each an Exception
            self._refused(f"Scene shows no inputs of the MaterialX document {Path(document).name}: {failure}")
            return {}
