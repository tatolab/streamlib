# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The parts a Scene Render can leave out of its surfaces' shaders, one at a time, so that two
recordings of one picture, one without the part, say what it costs each pass.

A GPU times a pass, never a part of its shader. Each part is a Slang constant beside what reads it,
which the compiler takes at its word: a shader without the part holds none of it."""

from __future__ import annotations

from dataclasses import dataclass
from typing import Annotated, Literal

from tatolab.sdk import Description, Label

LeftOut = Literal["nothing", "lights", "shadows", "surroundings", "textures"]


@dataclass(frozen=True)
class PartOfAShader:
    """A part of the surfaces' shaders: the Slang constant that is true where they hold it, and what
    a surface is drawn without where they do not."""

    constant: str
    in_words: str


PARTS: "dict[LeftOut, PartOfAShader]" = {
    "lights": PartOfAShader("THE_LIGHTS_LIGHT", "the lights"),
    "shadows": PartOfAShader("THE_LIGHTS_CAST_SHADOWS", "the lights' shadows"),
    "surroundings": PartOfAShader("THE_SURROUNDINGS_LIGHT", "the light of the surroundings"),
    "textures": PartOfAShader("THE_TEXTURES_ARE_READ", "the materials' own textures and noise"),
}

SurfacesDrawnWithout = Annotated[
    LeftOut,
    Description(
        "A part to leave out of the surfaces' shaders, to measure what it costs: record once with "
        "`nothing` left out and once with the part, and compare the two recordings pass by pass. "
        "`lights` leaves out the lights and their shadows, `shadows` the shadows alone, "
        "`surroundings` the dome's light, the reflections and the light bounced between surfaces, "
        "and `textures` each material's own images, the relief they raise and its noise: a color is mid "
        "gray in place of its image, and a glow black. The picture "
        "stays as it was while the new shaders are built, which begins once the materials' values "
        "have rested, and the log says from when every surface is drawn without the part, and "
        "when one is drawn with it again, or nothing is left out."
    ),
    Label("Surfaces drawn without"),
]
