# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`SceneState`: what a Scene node's stage is opened from and driven with, the Scene module's own
pin type, so a node it links to opens the same stage in its own process."""

from __future__ import annotations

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
    own place."""

    name: str
    shape: str
    placement: "tuple[float, ...] | None"
    visible: bool = True
    part: "str | None" = None

    @classmethod
    def from_packed(cls, packed: Any) -> "AddedObject":
        name, shape, placement, visible, *rest = packed
        numbers = None if placement is None else tuple(float(number) for number in placement)
        if numbers is not None and len(numbers) != 16:
            raise ValueError(f"an added object's placement is 16 numbers, not {len(numbers)}")
        part = rest[0] if rest else None
        return cls(str(name), str(shape), numbers, bool(visible), None if part is None else str(part))

    def packed(self) -> "list[Any]":
        placement = None if self.placement is None else list(self.placement)
        return [self.name, self.shape, placement, self.visible, self.part]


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
    UTF-8 JSON."""

    source: str
    overrides: str = ""
    driven: "tuple[tuple[str, str, float | tuple[float, ...]], ...]" = field(default_factory=tuple)
    added: "tuple[AddedObject, ...]" = field(default_factory=tuple)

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
        )

    def to_bytes(self) -> bytes:
        return json.dumps(
            {
                "source": self.source,
                "overrides": self.overrides,
                "driven": list(self.driven),
                **({"added": [object_.packed() for object_ in self.added]} if self.added else {}),
            },
            separators=(",", ":"),
            allow_nan=False,
        ).encode()
