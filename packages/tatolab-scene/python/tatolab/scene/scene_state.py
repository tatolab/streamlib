# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`SceneState`: what a Scene node's stage is opened from and driven with, the Scene module's own
pin type, so a node it links to opens the same stage in its own process."""

from __future__ import annotations

import base64
import json
from collections.abc import Buffer
from dataclasses import dataclass, field
from typing import Any, Self

from tatolab.stream import named_pin_type

#: How often a `Scene` drives its prims with the numbers wired into `prim_inputs` and sends its
#: stage, and a `Model` sends the scene on: once a frame at 60 frames a second, so a prop a wire
#: moves, such as one a face moves, keeps up with the picture it is drawn over.
SCENE_INTERVAL_BETWEEN_DRIVES_MS = 16


@dataclass(frozen=True)
class AddedObject:
    """An object a node down the scene wire adds, such as a Model node: its node's name for it,
    its file, where it is placed as a `Transform`'s 16 numbers, and whether it is drawn. One
    naming a `part`, the path of an object already in the scene, drives that object instead of
    adding its file; with no placement, an added object sits at the origin and a part keeps its
    own place. One `instanced`, such as an Instances node's shape, is drawn as many copies, each
    where the scene's `copies` of its name put it, rather than once where it is placed."""

    name: str
    shape: str
    placement: "tuple[float, ...] | None"
    visible: bool = True
    part: "str | None" = None
    instanced: bool = False

    @classmethod
    def from_packed(cls, packed: Any) -> "AddedObject":
        name, shape, placement, visible, *rest = packed
        numbers = None if placement is None else tuple(float(number) for number in placement)
        if numbers is not None and len(numbers) != 16:
            raise ValueError(f"an added object's placement is 16 numbers, not {len(numbers)}")
        part = rest[0] if rest else None
        instanced = bool(rest[1]) if len(rest) > 1 else False
        return cls(str(name), str(shape), numbers, bool(visible), None if part is None else str(part), instanced)

    def packed(self) -> "list[Any]":
        placement = None if self.placement is None else list(self.placement)
        return [self.name, self.shape, placement, self.visible, self.part, self.instanced]


#: The numbers each copy of an instanced object takes: where it is, its size along each axis,
#: and its colour's red, green and blue.
NUMBERS_PER_COPY = 9


@dataclass(frozen=True)
class ObjectCopies:
    """The copies of the instanced object `name`, as an Instances node places them this frame:
    `NUMBERS_PER_COPY` little-endian 32-bit floats for each, where it is, its size along each
    axis and its colour."""

    name: str
    numbers: bytes

    def __post_init__(self) -> None:
        if len(self.numbers) % (4 * NUMBERS_PER_COPY):
            raise ValueError(
                f"the copies of {self.name!r} are {len(self.numbers)} bytes, not a whole number of "
                f"copies of {NUMBERS_PER_COPY} floats"
            )

    @property
    def count(self) -> int:
        """How many copies there are."""
        return len(self.numbers) // (4 * NUMBERS_PER_COPY)


def _wired_value_of(packed: Any) -> "float | tuple[float, ...]":
    """A wired value as JSON holds it: a number, or a transform's numbers as a list."""
    if isinstance(packed, list):
        return tuple(float(number) for number in packed)
    return float(packed)


@named_pin_type(
    description=(
        "A Scene node's stage: the scene file it opens, its override layer, the attributes "
        "its wires drive and the objects nodes down the wire add"
    )
)
@dataclass(frozen=True)
class SceneState:
    """A Scene node's stage as a node opens it again: the scene file's path, the override layer's
    USDA text, and each prim attribute a wire drives with its number or transform, travelling as
    UTF-8 JSON.

    `copies` places the copies of each instanced object this frame. Two states that differ in
    them alone are equal: what the stage lays out is the same, and only where the copies are
    drawn changes, so a renderer takes the copies up each frame without laying the stage out
    again."""

    source: str
    overrides: str = ""
    driven: "tuple[tuple[str, str, float | tuple[float, ...]], ...]" = field(default_factory=tuple)
    added: "tuple[AddedObject, ...]" = field(default_factory=tuple)
    copies: "tuple[ObjectCopies, ...]" = field(default_factory=tuple, compare=False)

    @classmethod
    def from_bytes(cls, payload: Buffer) -> Self:
        packed = json.loads(bytes(payload))
        if not isinstance(packed, dict) or not isinstance(packed.get("source"), str):
            raise ValueError("a SceneState is one JSON object naming its `source`")
        return cls(
            source=packed["source"],
            overrides=str(packed.get("overrides", "")),
            driven=tuple(
                (str(prim), str(attribute), _wired_value_of(value))
                for prim, attribute, value in packed.get("driven", [])
            ),
            added=tuple(AddedObject.from_packed(object_) for object_ in packed.get("added", [])),
            copies=tuple(
                ObjectCopies(str(name), base64.b64decode(numbers)) for name, numbers in packed.get("copies", [])
            ),
        )

    def to_bytes(self) -> bytes:
        return json.dumps(
            {
                "source": self.source,
                "overrides": self.overrides,
                "driven": list(self.driven),
                **({"added": [object_.packed() for object_ in self.added]} if self.added else {}),
                **(
                    {"copies": [[copies.name, base64.b64encode(copies.numbers).decode()] for copies in self.copies]}
                    if self.copies
                    else {}
                ),
            },
            separators=(",", ":"),
            allow_nan=False,
        ).encode()
