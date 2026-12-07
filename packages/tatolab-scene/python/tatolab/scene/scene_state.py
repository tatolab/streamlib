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


#: Points a wire drives an attribute with, three numbers each.
Points = tuple[tuple[float, float, float], ...]

#: What a wire drives an attribute with: a number, a transform's 16 numbers, or points.
WiredValue = float | tuple[float, ...] | Points


def _wired_value_of(packed: Any) -> WiredValue:
    """A wired value as JSON holds it: a number, a transform's numbers as a list, or points as a
    list of lists of three numbers."""
    if isinstance(packed, list):
        if packed and all(isinstance(point, list) for point in packed):
            return tuple((float(x), float(y), float(z)) for x, y, z in packed)
        return tuple(float(number) for number in packed)
    return float(packed)


@named_pin_type(
    description=(
        "A Scene node's stage: the scene file it opens, its override layer and the attributes "
        "its wires drive"
    )
)
@dataclass(frozen=True)
class SceneState:
    """A Scene node's stage as a node opens it again: the scene file's path, the override layer's
    USDA text, and each prim attribute a wire drives with its number, transform or points,
    travelling as UTF-8 JSON."""

    source: str
    overrides: str = ""
    driven: "tuple[tuple[str, str, WiredValue], ...]" = field(default_factory=tuple)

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
        )

    def to_bytes(self) -> bytes:
        return json.dumps(
            {"source": self.source, "overrides": self.overrides, "driven": list(self.driven)},
            separators=(",", ":"),
            allow_nan=False,
        ).encode()
