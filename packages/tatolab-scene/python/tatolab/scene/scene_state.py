# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`SceneState`: what a Scene node's stage is opened from and driven with, the Scene module's own
pin type, so a node it links to opens the same stage in its own process."""

from __future__ import annotations

import base64
import json
from collections.abc import Buffer
from dataclasses import asdict, dataclass, field
from typing import Any, Literal, Self

from tatolab.sdk import named_pin_type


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
#: and its color's red, green and blue.
NUMBERS_PER_COPY = 9


@dataclass(frozen=True)
class ObjectCopies:
    """The copies of the instanced object `name`, as an Instances node places them this frame:
    `NUMBERS_PER_COPY` little-endian 32-bit floats for each, where it is, its size along each
    axis and its color."""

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


#: The kinds of light a Light node adds.
type LightKind = Literal["distant", "sphere", "spot", "rect", "disk", "dome"]


@dataclass(frozen=True)
class AddedLight:
    """A light a Light node down the scene wire adds: its node's name for it, its kind, where it
    is placed and which way it faces as a `Transform`'s 16 numbers, and whether it lights the
    scene. Its `color` is linear light. It gives off as much light whatever its size.

    `width` is a sphere's, spot's or disk's diameter and a rect's side along its X, `height` a
    rect's side along its Y, `angle` how wide across the sky a distant light is seen,
    `cone_angle` how far from the way it faces a spot shines, both in degrees, and `image` the
    path of what a dome lights the scene from or a rect shines through."""

    name: str
    kind: LightKind
    placement: "tuple[float, ...] | None" = None
    visible: bool = True
    color: "tuple[float, float, float]" = (1.0, 1.0, 1.0)
    intensity: float = 1.0
    width: float = 1.0
    height: float = 1.0
    angle: float = 0.53
    cone_angle: float = 30.0
    cone_softness: float = 0.0
    casts_shadow: bool = True
    shadow_softness: float = 1.0
    image: "str | None" = None

    def __post_init__(self) -> None:
        if self.placement is not None and len(self.placement) != 16:
            raise ValueError(f"an added light's placement is 16 numbers, not {len(self.placement)}")
        if len(self.color) != 3:
            raise ValueError(f"an added light's color is 3 numbers, not {len(self.color)}")

    @classmethod
    def from_packed(cls, packed: Any) -> "AddedLight":
        placement = packed.get("placement")
        return cls(
            **{
                **packed,
                "placement": None if placement is None else tuple(placement),
                "color": tuple(packed["color"]),
            }
        )


def _wired_value_of(packed: Any) -> "float | tuple[float, ...]":
    """A wired value as JSON holds it: a number, or a transform's numbers as a list."""
    if isinstance(packed, list):
        return tuple(float(number) for number in packed)
    return float(packed)


@named_pin_type(
    description=(
        "A Scene node's stage: the scene file it opens, its override layer, the attributes "
        "its wires drive and the objects and lights nodes down the wire add"
    )
)
@dataclass(frozen=True)
class SceneState:
    """A Scene node's stage as a node opens it again: the scene file's path, the override layer's
    USDA text, and each prim attribute a wire drives with its number or transform, traveling as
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
    lights: "tuple[AddedLight, ...]" = field(default_factory=tuple)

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
            lights=tuple(AddedLight.from_packed(light) for light in packed.get("lights", [])),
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
                **({"lights": [asdict(light) for light in self.lights]} if self.lights else {}),
            },
            separators=(",", ":"),
            allow_nan=False,
        ).encode()
