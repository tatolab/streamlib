# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Preview Surfaces whose textures feed different inputs drawn through one shader.

See-through surfaces are laid over each other farthest first, so where they are of many shaders the
draws of each are cut up by the others'. Those that can be read alike are: one shader reads each
input a texture feeds on any of them from a texture, and a surface with a value there reads it
through a texture's bias, whatever the texture holds."""

from __future__ import annotations

from collections import Counter
from collections.abc import Iterable
from typing import Any

from .preview_surface_materialx import AS_THEY_ARE, DISPLACEMENT, SURFACE_MODELS, SurfaceShape, TextureFed, is_textured

#: The fewest surfaces a shader read alike by several holds the values of, twice as many as often
#: as they need, so one more surface seldom takes another shader.
_FEWEST_SLOTS = 4
_MOST_SLOTS = 64

#: What an input left out holds: a surface names every other.
_ALONG_THE_SURFACE = [0.0, 0.0, 1.0]


def shapes_read_alike(shapes: "Iterable[SurfaceShape]") -> "dict[SurfaceShape, SurfaceShape]":
    """The shape each of `shapes`, one for each surface, is drawn as: the same for as many of them as
    one shader draws, with a slot for each surface."""
    surfaces = Counter(shapes)
    joined: "list[tuple[Any, dict[str, TextureFed], list[SurfaceShape]]]" = []
    # The ones feeding the most first, so the rest join them; in an order the surfaces' does not change.
    for shape in sorted(surfaces, key=lambda shape: (-len(shape.textures), shape)):
        feeding_a_value_too = {each.name: each for each in shape.textures if _holds_a_value_too(shape.model, each)}
        others = tuple(each for each in shape.textures if each.name not in feeding_a_value_too)
        told_apart_by = (shape.model, shape.glass, others)
        for apart, feeding, members in joined:
            fed_the_same_way = all(feeding.get(name, each) == each for name, each in feeding_a_value_too.items())
            if apart == told_apart_by and fed_the_same_way:
                feeding.update(feeding_a_value_too)
                members.append(shape)
                break
        else:
            joined.append((told_apart_by, dict(feeding_a_value_too), [shape]))
    drawn_as = {}
    for (model, glass, others), feeding, members in joined:
        slots, needed = _FEWEST_SLOTS, sum(surfaces[shape] for shape in members)
        while slots < min(needed, _MOST_SLOTS):
            slots *= 2
        alike = SurfaceShape(tuple(sorted((*others, *feeding.values()))), model, glass, slots)
        drawn_as.update(dict.fromkeys(members, alike))
    return drawn_as


def _holds_a_value_too(model: str, texture: TextureFed) -> bool:
    """Whether `texture`, feeding an input of `model`, can stand for any value of
    the input: not one channel spread over a color, nor heights, whose relief costs every surface."""
    if texture.name == DISPLACEMENT:
        return False
    return texture.channel == "rgb" or (SURFACE_MODELS[model].input_types[texture.name] == "float" and not texture.srgb)


def read_as(textures: "tuple[TextureFed, ...]", material: "dict[str, Any]") -> "dict[str, Any]":
    """`material`, a Preview Surface as `DrawingTextures.preview_surface_materials` names it, each of
    its inputs `textures` feeds that holds a value read from a texture
    whose scale leaves nothing of it and whose bias is the value."""
    inputs = dict(material["inputs"])
    for texture in textures:
        value = inputs.get(texture.name, _ALONG_THE_SURFACE)
        if is_textured(value):
            continue
        # A number is read by one channel, or by the first of a color's.
        bias = list(value) if len(value) == 3 else [value[0]] * 3
        inputs[texture.name] = {
            "image": 0,
            "channel": texture.channel,
            "scale": [0.0] * 4,
            "bias": [*bias, bias[0]],
            "srgb": texture.srgb,
            "wrap": ("repeat", "repeat"),
            "second_set": texture.second_set,
            "placement": AS_THEY_ARE if texture.placed else None,
        }
    return {**material, "inputs": inputs}
