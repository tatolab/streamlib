# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What each texture of a material reads as while `scene_render_left_out` leaves the textures out:
what does least to the picture, which goes by the inputs of the surface its node reaches, so a
recording without the textures measures their reads and not a picture that glows where it did not."""

from __future__ import annotations

import re
from collections.abc import Iterator, Mapping
from typing import Any

#: The texel that stands in for a texture: one of a normal map as it lies flat, and one of each other.
_A_FLAT_NORMAL = "float4(0.5, 0.5, 1.0, 1.0)"
_BLACK = "float4(0.0, 0.0, 0.0, 1.0)"
_OPAQUE = "float4(1.0, 1.0, 1.0, 1.0)"
_MID_GRAY = "float4(0.5, 0.5, 0.5, 1.0)"

#: The variable a texture's reads answer while the textures are left out.
IN_PLACE_OF_A_TEXTURE = "in_place_of_a_texture"


def _reached_by(doc: Any, node: Any) -> "Iterator[str]":
    """The name of each input of a surface `node`'s output reaches, in `doc`, and `normal` for a
    normal map on the way."""
    seen, ahead = set(), [node]
    while ahead:
        source = ahead.pop()
        if source.getNamePath() in seen:
            continue
        seen.add(source.getNamePath())
        if source.getCategory() == "normalmap":
            yield "normal"
            continue
        for port in source.getDownstreamPorts():
            graph = port.getParent()
            # An output of a graph reaches the inputs that name it.
            reached = [port] if port.getCategory() == "input" else [
                each for each in graph.getDownstreamPorts() if each.getOutputString() in ("", port.getName())
            ]
            for each in reached:
                taken_by = each.getParent()
                if taken_by.getType() == "surfaceshader":
                    yield each.getName()
                else:
                    ahead.append(taken_by)


def stand_in_for(doc: Any, file_input: str) -> str:
    """The texel that stands in for the texture whose file the input at `file_input` in `doc` names."""
    held = doc.getDescendant(file_input) if file_input else None
    reached = list(_reached_by(doc, held.getParent())) if held is not None else []
    if any("normal" in name for name in reached):
        return _A_FLAT_NORMAL
    if any("emissi" in name for name in reached):
        return _BLACK
    if reached and all("opacity" in name or "alpha" in name for name in reached):
        return _OPAQUE
    return _MID_GRAY


def with_stand_ins(source: str, stand_ins: "Mapping[str, str]") -> str:
    """`source`, whose image nodes are each called in a statement of `fragmentMain`, with the texel
    of `stand_ins` for the texture each names set ahead of it."""
    start = source.index("fragmentMain(")
    for texture, texel in stand_ins.items():
        called = re.compile(rf"^( *)(?=\w+\([^;\n]*\b{texture}\b[^;\n]*;)", re.M)
        source = source[:start] + called.sub(rf"\1{IN_PLACE_OF_A_TEXTURE} = {texel};\n\1", source[start:])
    return source
