# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The kernels of a Scene Render drawing a MaterialX document's material with its values built in,
and every surface without what the scene has none of.

A document's shader reads every input as a value, so an edit or a wire draws at once. It then holds
all the document's surface could be, such as a coat or a sheen, whatever the values are: about three
times what one with its values built in holds, whose compiler leaves out all a value of 0 turns off.
So once a material's values have rested a while, a kernel with them built in is made behind the
picture, and draws for as long as they stay. The first other value draws through the shader that
reads them again, in the same frame.

One draw of documents drawn alike reads the values of many materials, each from its own slot. What
they all hold alike, such as no coat on any cloth, is built in, and the rest is read.

What the scene is without is built in with them, as its compiler leaves out all that lights no
surface of it: a shader is ready for disk lights, for more lights than lie at hand, for cards that
cast shadows and for a dome's suns. The first of any the scene gains is such another value. A Preview
Surface's shader, whose values are always read, is made again for what the scene is without alone."""

from __future__ import annotations

import time
from collections import Counter
from collections.abc import Callable, Container
from dataclasses import dataclass, replace
from typing import Any

from tatolab.sdk import log

from .materialx_shaders import PIXEL_UNIFORM_BUFFER, GeneratedMaterialShader, SceneRenderBindings
from .preview_surface_materialx import READ_FROM_ITS_SLOT
from .scene_render_dome_suns import SUNS_SPECULAR_BINDING
from .scene_render_lights_at_hand import MOST_LIGHTS_AT_HAND
from .scene_render_surface_shaders import MaterialXDocument, SurfaceKind, shader_of, surface_fragment

#: How long a material's values stay as they are before a kernel is made with them, which takes
#: seconds: longer than a pause in dragging a slider.
RESTED_AFTER_SECONDS = 2.0

#: How many kernels a surface is given that soon. The engine keeps each for as long as the scene is
#: open, so its material rests twice as long before each one past them: a wire that rests every few
#: seconds is given a dozen in an hour, not hundreds.
KERNELS_MADE_SOON = 4

#: The Slang type of each MaterialX type whose values are built in.
_BUILT_IN_TYPES = {
    "float": "float",
    "integer": "int",
    "boolean": "bool",
    "vector2": "float2",
    "vector3": "float3",
    "color3": "float3",
    "vector4": "float4",
    "color4": "float4",
}


def with_values_built_in(
    shader: GeneratedMaterialShader, given: "dict[str, object]", still_read: "Container[str]" = ()
) -> GeneratedMaterialShader:
    """`shader`, a document's, reading its material's values as constants, those of its document or
    those `given` by their `cbuffer` members, but for the members `still_read`. The `cbuffer` stays
    laid out as it is, for what each frame writes in it and the images its textures are read from."""
    constants = []
    for member in shader.uniforms.members:
        value, slang = given.get(member.name, member.value), _BUILT_IN_TYPES.get(member.type_name)
        if slang is None or value is None or member.name in still_read:
            continue
        if member.name.startswith("u_") or member.name.endswith("_image"):
            continue
        constants.append(
            f"static const {slang} {member.name}_built_in = {_written(slang, value)};\n"
            f"#undef {member.name}\n#define {member.name} {member.name}_built_in\n"
        )
    source = shader.pixel_source
    # After the last line saying where a value is read, in the slot of its surface or in the `cbuffer`.
    last = source.rfind(READ_FROM_ITS_SLOT)
    if last < 0:
        last = source.index("}", source.index("{", source.index(f"cbuffer {PIXEL_UNIFORM_BUFFER}")))
    ends = source.index("\n", last) + 1
    return replace(shader, pixel_source=source[:ends] + "".join(constants) + source[ends:])


#: What the shaders read of a scene, by the Slang constant that says whether they do.
_SUNS_OF_THE_DOME = "THE_DOME_HOLDS_SUNS"


def what_it_is_without(textures: Any) -> "frozenset[str]":
    """The Slang constants of what the shaders read of a scene that the one of `textures` has none of."""
    kinds = [kind for _path, kind in textures.lights]
    holds = {
        "LIGHTS_PAST_THOSE_AT_HAND": len(kinds) > MOST_LIGHTS_AT_HAND,
        "DISK_LIGHTS": "disk" in kinds,
        "CARDS_CAST_SHADOWS": textures.card_shadow_casters[1] > 0,
        # Only an image a dome lights the scene from has suns to find.
        _SUNS_OF_THE_DOME: textures.environment is not None,
    }
    return frozenset(name for name, held in holds.items() if not held)


def reading_none_of(source: str, missing: "frozenset[str]") -> str:
    """The Slang `source` of a surface, of a scene without what the constants `missing` name."""
    for name in missing:
        source = source.replace(f"static const bool {name} = true;", f"static const bool {name} = false;")
    return source


def _written(slang: str, value: Any) -> str:
    """`value` as a constant of the type `slang`."""
    if slang == "bool":
        return "true" if value else "false"
    if slang == "int":
        return str(int(value))
    if slang == "float":
        return repr(float(value))
    return f"{slang}({', '.join(repr(float(number)) for number in value)})"


#: The surfaces of one draw: their kind, which of its kernels draws them, and each one's material by
#: its path and what its own shader is written from.
_Drawn = tuple[SurfaceKind, int, "tuple[tuple[str, Any], ...]"]


def _named(surface: _Drawn) -> str:
    """What is built into the kernel of the surfaces of one draw, in words."""
    _kind, _number, materials = surface
    return f"the values of {', '.join(path for path, _written_from in materials)}" if materials else "what the scene holds"


@dataclass
class _Rested:
    """What a draw's materials were last drawn with, since when, and its kernel once asked for."""

    given: Any
    since: float
    request: Any = None
    asked_at: float = 0.0
    #: Whether it draws with the kernel, which is built, whether the log says so, and whether the
    #: engine refused it.
    drawn: bool = False
    said_drawn: bool = False
    refused: bool = False


class ValuesBuiltIn:
    """The kernels with values built in, each made once its material's values have rested and every
    surface draws through its own shader. All asked for are drawn with from one frame on, once each
    is built, as the frame program is declared again whenever a pass's kernel changes."""

    def __init__(
        self,
        bindings: SceneRenderBindings,
        shader_of: "Callable[[SurfaceKind], GeneratedMaterialShader]",
        arguments_of: "Callable[[SurfaceKind, int], dict[str, Any]]",
        values_of: "Callable[[SurfaceKind, dict[str, Any]], dict[str, object]]",
    ) -> None:
        self._bindings = bindings
        self._shader_of = shader_of
        self._arguments_of = arguments_of
        self._values_of = values_of
        # By the kind of the surfaces of a draw, which of its kernels it draws with and what they draw.
        self._rested: "dict[_Drawn, _Rested]" = {}
        self._made: "Counter[_Drawn]" = Counter()
        self._asks_no_more = True
        # The drawing drawn, and what its scene is without.
        self._drawing: Any = None
        self._missing: "frozenset[str]" = frozenset()

    def begin_frame(self, others_are_built: bool, textures: Any) -> None:
        """Begin a frame of the drawing `textures`, in which one kernel may be asked for, where
        `others_are_built`."""
        if self._drawing is not textures:
            self._drawing, self._missing = textures, what_it_is_without(textures)
        asked = {
            surface: each
            for surface, each in self._rested.items()
            if each.request is not None and not (each.drawn or each.refused)
        }
        if asked and all(each.request.state in ("ready", "refused") for each in asked.values()):
            for surface, each in asked.items():
                each.drawn, each.refused = each.request.state == "ready", each.request.state == "refused"
                if each.refused:
                    log.info(f"Scene Render goes on reading {_named(surface)} in {surface[0].named}: {each.request.refusal}")
            log.info(
                f"Scene Render draws with {sum(each.drawn for each in asked.values())} kernels of what rested, the last in use "
                f"{time.monotonic() - min(each.asked_at for each in asked.values()):.1f} s after the first was asked for"
            )
        self._asks_no_more = not others_are_built

    def kernel(self, gpu: Any, kind: SurfaceKind, number: int, rows: "dict[int, dict[str, Any]]", reading: Any) -> Any:
        """The kernel to draw `rows` of `kind` with, `reading` the values or with them built in."""
        built_in = rows.values() if isinstance(kind.shader, MaterialXDocument) else ()
        if not built_in and not self._missing:
            return reading
        surface = (kind, number, tuple((row["path"], shader_of(row)) for row in built_in))
        held, given = self._rested.get(surface), (self._missing, [row["given"] for row in built_in])
        if held is None or held.given != given:
            self._rested[surface] = _Rested(given, time.monotonic())
            return reading
        if held.drawn:
            if not held.said_drawn:
                held.said_drawn = True
                log.info(f"Scene Render draws {kind.named} with {_named(surface)} built in from this frame on")
            return held.request.kernel()
        rests_for = RESTED_AFTER_SECONDS * 2 ** max(0, self._made[surface] + 1 - KERNELS_MADE_SOON)
        if held.request is None and not self._asks_no_more and time.monotonic() - held.since >= rests_for:
            self._asks_no_more = True
            self._made[surface] += 1
            held.asked_at = time.monotonic()
            held.request = self._asked_for(gpu, surface, rows)
        return reading

    def _asked_for(self, gpu: Any, surface: "_Drawn", rows: "dict[int, dict[str, Any]]") -> Any:
        kind, number, materials = surface
        shader = self._shader_of(kind)
        if materials:
            first, *others = (self._values_of(kind, row) for row in rows.values())
            told_apart_by = {name for name, value in first.items() if any(other[name] != value for other in others)}
            shader = with_values_built_in(shader, first, told_apart_by)
        arguments = self._arguments_of(kind, number)
        if _SUNS_OF_THE_DOME in self._missing:
            # The engine refuses a sampler for a binding the shader does not read.
            arguments["samplers"] = {name: of for name, of in arguments["samplers"].items() if name != SUNS_SPECULAR_BINDING}
        log.info(f"Scene Render builds {_named(surface)}, which rested, into the shader of {kind.named}")
        return gpu.request_graphics_kernel(
            fragment_source=reading_none_of(surface_fragment(kind, shader, self._bindings), self._missing),
            **{**arguments, "label": f"{arguments['label']} with {_named(surface)}"},
        )
