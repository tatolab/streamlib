# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What the graph and a recording call each pass drawing a scene's surfaces: a surface's says which
materials it draws."""

from __future__ import annotations

from typing import Iterable, Sequence

#: What the names of the passes drawing materials begin with, so that none passes for another pass.
_OF_MATERIALS = "material: "

LIGHT_BEHIND_THE_GLASS_PASS = "light behind the glass"
FAR_SIDES_OF_THE_GLASS_PASS = "far sides of the glass"
SOLID_PARTS_OF_CUT_OUTS_PASS = "solid parts of cut-outs"
WAITING_FOR_THEIR_SHADERS_PASS = "surfaces waiting for their shaders"
FINDING_THE_COVERED_PARTICLES_PASS = "particles covered"
RIPPLES_PASS = "ripples"

#: What the surfaces no material is bound to go by.
_NO_MATERIAL = "none"

#: The bytes of UTF-8 a recording keeps of a name.
_MOST_BYTES = 64


def names_of_materials(paths: "Iterable[str]") -> "dict[str, str]":
    """What to call the material at each of `paths` of the stage: its own name, or its path, the end of
    one too long, where another has that name too. A scene file may name one anything, so what does not print is left out."""
    called: "dict[str, list[str]]" = {}
    for path in dict.fromkeys(paths):
        called.setdefault(_printed(path.rpartition("/")[2]) or _NO_MATERIAL, []).append(path)
    return {
        path: name if len(sharing) == 1 else _the_end_of(_printed(path)) or name
        for name, sharing in called.items()
        for path in sharing
    }


def pass_drawing(materials: "Sequence[str]") -> str:
    """The name of a pass drawing the surfaces of `materials`, by what `names_of_materials` calls
    them: as many as fit, and how many more there are. One shader draws several in one pass."""
    if not materials:
        return WAITING_FOR_THEIR_SHADERS_PASS
    for named in range(len(materials), 0, -1):
        more = f" and {len(materials) - named} more" if named < len(materials) else ""
        name = f"{_OF_MATERIALS}{', '.join(materials[:named])}{more}"
        if len(name.encode()) <= _MOST_BYTES:
            return name
    more = f" and {len(materials) - 1} more" if len(materials) > 1 else ""
    room = _MOST_BYTES - len(_OF_MATERIALS) - len(more)
    return f"{_OF_MATERIALS}{materials[0].encode()[:room].decode(errors='ignore')}{more}"


def _the_end_of(path: str) -> str:
    room = _MOST_BYTES - len(_OF_MATERIALS)
    return path if len(path.encode()) <= room else f"…{path.encode()[3 - room:].decode(errors='ignore')}"


def _printed(text: str) -> str:
    return "".join(character for character in text if character.isprintable()).strip()
