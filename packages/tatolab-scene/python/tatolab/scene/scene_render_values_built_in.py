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
Surface's shader, whose values are always read, is made again for what the scene is without alone.

A part of the shaders asked to be left out, to measure what it costs, is left out of them the same way,
as if the scene had none of it."""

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
from .scene_render_frame_passes import HDR_COLOR_FORMAT
from .scene_render_lamps_landing import LEFT_FORMATS, leaves_its_lamps, leaving_its_lamps
from .scene_render_left_out import PARTS, LeftOut
from .scene_render_lights_at_hand import MOST_LIGHTS_AT_HAND
from .scene_render_shadows import SHADOW_ATLAS_BINDING
from .scene_render_surface_shaders import TINT_OF_A_DOCUMENT, MaterialXDocument, SurfaceKind, light_fragment, shader_of, surface_fragment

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


def samplers_read(samplers: "dict[str, Any]", missing: "frozenset[str]", surroundings: str) -> "dict[str, Any]":
    """Those of `samplers`, by the binding each is for, a shader without what the constants `missing`
    name reads, `surroundings` the binding of the dome's prefiltered light: the engine refuses one
    for a binding the shader does not read."""
    no_light_around = PARTS["surroundings"].constant in missing
    no_suns = no_light_around or _SUNS_OF_THE_DOME in missing
    unread = {
        surroundings: no_light_around,
        SUNS_SPECULAR_BINDING: no_suns,
        SHADOW_ATLAS_BINDING: PARTS["shadows"].constant in missing or (no_suns and PARTS["lights"].constant in missing),
    }
    return {name: sampler for name, sampler in samplers.items() if not unread.get(name, False)}


def _written(slang: str, value: Any) -> str:
    """`value` as a constant of the type `slang`."""
    if slang == "bool":
        return "true" if value else "false"
    if slang == "int":
        return str(int(value))
    if slang == "float":
        return repr(float(value))
    return f"{slang}({', '.join(repr(float(number)) for number in value)})"


#: The surfaces of one draw: their kind, which of its kernels draws them, each one's material by
#: its path and what its own shader is written from, and whether they leave the lamps' light to the
#: pass landing it: the picture and the editor view draw the same surfaces in one frame.
_Drawn = tuple[SurfaceKind, int, "tuple[tuple[str, Any], ...]", bool]


@dataclass
class _Rested:
    """What a draw's materials were last drawn with, since when, and its kernel once asked for."""

    given: Any
    since: float
    request: Any = None
    asked_at: float = 0.0
    #: What is built into the kernel, in words.
    named: str = ""
    #: Whether it draws with the kernel, which is built, whether the log says so, and whether the
    #: engine refused it.
    drawn: bool = False
    #: Whether its shader leaves the lamps' light to the pass landing it.
    leaves_its_lamps: bool = False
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
        # By the same, and the part left out of them.
        self._made: "Counter[tuple[_Drawn, LeftOut]]" = Counter()
        self._asks_no_more = True
        # The drawing drawn, and what its scene is without.
        self._drawing: Any = None
        self._missing: "frozenset[str]" = frozenset()
        # What the opaque surfaces drawn next leave the lamps' light in, and that by each kernel leaving it,
        # with the kernel, held so that no other has its id.
        self._left_in: "tuple[Any, ...]" = ()
        self._left_by: "dict[int, tuple[Any, tuple[Any, ...]]]" = {}
        #: Whether a surface drawn since `leave_the_lamps_in` left any.
        self.lamps_are_left = False
        #: The part of the surfaces' shaders to leave out from the next frame on.
        self.left_out: LeftOut = "nothing"
        # The part left out this frame, whether a surface was drawn since the last frame began, whether
        # one was with a shader that holds the part, how many frames in a row none was, and whether
        # the log says none is.
        self._left_out: LeftOut = "nothing"
        self._any_drawn = self._any_holds_it = self._said_left_out = False
        self._frames_without_it = 0

    def begin_frame(self, others_are_built: bool, textures: Any) -> None:
        """Begin a frame of the drawing `textures` without the part `left_out`, in which one kernel
        may be asked for, where `others_are_built`."""
        left_out = self.left_out
        if left_out != self._left_out or self._drawing is not textures:
            if left_out != self._left_out:
                self._said_left_out, self._any_drawn, self._frames_without_it = False, False, 0
                if left_out == "nothing":
                    log.info("Scene Render leaves nothing out of its surfaces from this frame on")
            self._drawing, self._left_out = textures, left_out
            part = {PARTS[left_out].constant} if left_out != "nothing" else set()
            self._missing = what_it_is_without(textures) | part
        if left_out != "nothing" and self._any_drawn:
            self._say_whether_it_is_left_out(PARTS[left_out].in_words)
        self._any_drawn = self._any_holds_it = False
        for surface, each in self._rested.items():
            if each.request is not None and not each.refused and each.request.state == "refused":
                each.refused = True
                log.info(f"Scene Render goes on drawing {surface[0].named} without {each.named} built in: {each.request.refusal}")
        asked = [each for each in self._rested.values() if each.request is not None and not (each.drawn or each.refused)]
        if asked and all(each.request.state == "ready" for each in asked):
            for each in asked:
                each.drawn = True
            log.info(
                f"Scene Render draws with {len(asked)} kernels of what rested, the last in use "
                f"{time.monotonic() - min(each.asked_at for each in asked):.1f} s after the first was asked for"
            )
        self._asks_no_more = not others_are_built

    def _say_whether_it_is_left_out(self, part: str) -> None:
        """Log that the surfaces are drawn without `part`, or with it again, where that is new. One
        frame is drawn in the picture and in the editor view, each begun by itself, so the
        surfaces of two in a row say that none of either holds it."""
        self._frames_without_it = 0 if self._any_holds_it else self._frames_without_it + 1
        if self._said_left_out and self._any_holds_it:
            self._said_left_out = False
            log.info(f"Scene Render draws a surface with {part} again, until its shader without is built")
        elif not self._said_left_out and self._frames_without_it == 2:
            self._said_left_out = True
            log.info(f"Scene Render draws every surface without {part} from now on")

    def leave_the_lamps_in(self, textures: "tuple[Any, ...]") -> None:
        """Have the opaque surfaces drawn next leave the lamps' light in `textures` for a pass to land,
        once a shader doing so is built for each; for none, they add it up themselves."""
        self._left_in, self.lamps_are_left, self._left_by = textures, False, {}

    def what_it_leaves_in(self, kernel: Any) -> "tuple[Any, ...]":
        """What `kernel` draws the lamps' light it leaves into, beside the light: none for most."""
        return self._left_by.get(id(kernel), (kernel, ()))[1]

    def holding_every_part(self, kernel: Any) -> Any:
        """`kernel`, which a surface is drawn with and no part is left out of."""
        self._any_drawn = self._any_holds_it = True
        return kernel

    def kernel(self, gpu: Any, kind: SurfaceKind, number: int, rows: "dict[int, dict[str, Any]]", reading: Any) -> Any:
        """The kernel to draw `rows` of `kind` with, `reading` the values or with them built in."""
        drawn_with = self._kernel_at_rest(gpu, kind, number, rows, reading)
        self._any_drawn = True
        self._any_holds_it |= drawn_with is reading
        return drawn_with

    def _kernel_at_rest(self, gpu: Any, kind: SurfaceKind, number: int, rows: "dict[int, dict[str, Any]]", reading: Any) -> Any:
        built_in = rows.values() if isinstance(kind.shader, MaterialXDocument) else ()
        leaving = bool(self._left_in) and not kind.see_through
        if not built_in and not self._missing and not leaving:
            return reading
        surface = (kind, number, tuple((row["path"], shader_of(row)) for row in built_in), leaving)
        held, given = self._rested.get(surface), (self._missing, [row["given"] for row in built_in])
        if held is None or held.given != given:
            self._rested[surface] = _Rested(given, time.monotonic())
            return reading
        if held.drawn:
            if not held.said_drawn:
                held.said_drawn = True
                log.info(f"Scene Render draws {kind.named} with {held.named} built in from this frame on")
            kernel = held.request.kernel()
            if held.leaves_its_lamps:
                self.lamps_are_left = True
                self._left_by[id(kernel)] = (kernel, self._left_in)
            return kernel
        rests_for = RESTED_AFTER_SECONDS * 2 ** max(0, self._made[surface, self._left_out] + 1 - KERNELS_MADE_SOON)
        if held.request is None and not self._asks_no_more and time.monotonic() - held.since >= rests_for:
            self._asks_no_more = True
            self._made[surface, self._left_out] += 1
            held.asked_at, held.named = time.monotonic(), self._named(surface)
            held.request, held.leaves_its_lamps = self._asked_for(gpu, surface, rows, held.named)
        return reading

    def _named(self, surface: _Drawn) -> str:
        """What is built into the kernel of the surfaces of one draw, in words."""
        _kind, _number, materials, _leaving = surface
        named = f"the values of {', '.join(path for path, _written_from in materials)}" if materials else "what the scene holds"
        return named if self._left_out == "nothing" else f"{named} but {PARTS[self._left_out].in_words}"

    def _asked_for(self, gpu: Any, surface: "_Drawn", rows: "dict[int, dict[str, Any]]", named: str) -> "tuple[Any, bool]":
        kind, number, materials, leaving = surface
        shader = self._shader_of(kind)
        if materials:
            first, *others = (self._values_of(kind, row) for row in rows.values())
            told_apart_by = {name for name, value in first.items() if any(other[name] != value for other in others)}
            shader = with_values_built_in(shader, first, told_apart_by)
        arguments = self._arguments_of(kind, number)
        arguments["samplers"] = samplers_read(arguments["samplers"], self._missing, self._bindings.specular)
        log.info(f"Scene Render builds {named}, which rested, into the shader of {kind.named}")
        # The pass landing the lamps adds to the picture's light alone, never to the light that soaks in.
        leaving = leaving and not shader.soaks
        light = reading_none_of(light_fragment(kind, shader, self._bindings), self._missing) if leaving else ""
        leaving = leaving and leaves_its_lamps(light)
        if leaving:
            fragment = leaving_its_lamps(light, TINT_OF_A_DOCUMENT if isinstance(kind.shader, MaterialXDocument) else None)
            arguments["color_attachment_formats"] = [HDR_COLOR_FORMAT, *LEFT_FORMATS]
        else:
            fragment = reading_none_of(surface_fragment(kind, shader, self._bindings), self._missing)
        return gpu.request_graphics_kernel(
            fragment_source=fragment, **{**arguments, "label": f"{arguments['label']} with {named}"}
        ), leaving
