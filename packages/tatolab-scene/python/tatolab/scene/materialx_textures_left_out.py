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


#: What an image reaches: a normal as a whole, or an input of the surface by its name.
_A_WHOLE_NORMAL = "a whole normal"

#: The types of a value that may be a whole normal.
_OF_THREE_CHANNELS = ("vector3", "color3", "vector4", "color4")


def _nodes_taking(graph: Any, input_name: str) -> "Iterator[Any]":
    """Each node of `graph` with an input the graph's own input `input_name` is handed on to."""
    for node in graph.getNodes():
        if any(each.getInterfaceName() == input_name for each in node.getInputs()):
            yield node


def _taken_from(graph: Any, output_name: str) -> "Iterator[Any]":
    """Each input fed by the output `output_name` of `graph`, or of a node `graph` stands for."""
    definition = graph.getNodeDef()
    if definition is None:
        ports = graph.getDownstreamPorts()
    else:
        nodes = [node for node in graph.getDocument().traverseTree() if node.isA(type(graph.getNodes()[0]))]
        named = definition.getName()
        ports = [
            port
            for node in nodes
            if node.getNodeDef() is not None and node.getNodeDef().getName() == named
            for port in node.getDownstreamPorts()
        ]
    for port in ports:
        if port.getOutputString() in ("", output_name):
            yield port


def _reached_by(nodes: "list[Any]") -> "Iterator[str]":
    """What the outputs of `nodes` reach: the name of each input of a surface, `emission` for light
    given off, and `_A_WHOLE_NORMAL` for all three channels as a normal map's."""
    seen: "set[tuple[str, bool]]" = set()
    ahead = [(node, True) for node in nodes]
    while ahead:
        source, whole = ahead.pop()
        whole &= source.getType() in _OF_THREE_CHANNELS
        if (source.getNamePath(), whole) in seen:
            continue
        seen.add((source.getNamePath(), whole))
        for port in source.getDownstreamPorts():
            # An output of a graph reaches the inputs that take it.
            fed = [port] if port.getCategory() == "input" else _taken_from(port.getParent(), port.getName())
            for each in fed:
                name, taken_by = each.getName(), each.getParent()
                if taken_by.getCategory() == "normalmap":
                    yield _A_WHOLE_NORMAL if whole and name == "in" else "normal"
                elif taken_by.getType() in ("surfaceshader", "BSDF"):
                    yield _A_WHOLE_NORMAL if whole and "normal" in name else name
                elif taken_by.getType() == "EDF":
                    yield "emission"
                elif taken_by.getCategory() == "nodegraph":
                    ahead.extend((node, whole) for node in _nodes_taking(taken_by, name))
                else:
                    ahead.append((taken_by, whole))


def stand_in_for(doc: Any, file_input: str) -> str:
    """The texel that stands in for the texture whose file the input at `file_input` in `doc` names."""
    held = doc.getDescendant(file_input) if file_input else None
    if held is None:
        return _A_FLAT_NORMAL
    reader = held.getParent()
    readers = list(_nodes_taking(reader, held.getName())) if reader.getCategory() == "nodegraph" else [reader]
    reached = set(_reached_by(readers))
    if _A_WHOLE_NORMAL in reached or all("normal" in name for name in reached):
        return _A_FLAT_NORMAL
    if any("emissi" in name for name in reached):
        return _BLACK
    if all("opacity" in name or "alpha" in name for name in reached):
        return _OPAQUE
    return _MID_GRAY


def with_stand_ins(source: str, stand_ins: "Mapping[str, str]") -> str:
    """`source`, whose image nodes are each called in a statement of one line, with the texel of
    `stand_ins` for the texture each names set ahead of it."""
    for texture, texel in stand_ins.items():
        called = re.compile(rf"^( *)(?=\w+\([^;\n]*\b{texture}\b[^;\n]*;)", re.M)
        source = called.sub(rf"\1{IN_PLACE_OF_A_TEXTURE} = {texel};\n\1", source)
    return source
