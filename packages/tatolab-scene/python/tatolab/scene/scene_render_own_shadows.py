# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A project's own shadows, read by every surface in place of Scene Render's built-in ones.

What each light sees is drawn as ever, into the shadow atlas. The project's function answers how
much of a light reaches a point from what that light saw, asked for every light at every pixel
while the scene is shaded, so it is compiled into the color pass's kernel and into the kernel of
every surface drawn through MaterialX. The color pass's is built first; once it draws, each
MaterialX kernel is built with the same text, and all of them change in one frame once every one is
built, drawing as they did until then. The shadows camera
cards cast are read by the built-in reading whatever the project's function answers, so a
presenter keeps theirs.
"""

from __future__ import annotations

from dataclasses import dataclass
from typing import Any, Callable, Iterable

from .scene_render_frame_passes import HDR_COLOR_FORMAT, SHOWN_AS_IT_ARRIVES_FORMAT, VIDEO_LIGHT_FORMAT
from .scene_render_own_shader import OwnShader, OwnShaderPart
from .scene_render_shaders import SCENE_RENDER_COLOR_FRAGMENT_SLANG, SCENE_RENDER_SHADOW_READ_SLANG
from .scene_render_targets import COLOR_BLEND

#: The function a project's own shadows file holds.
OWN_SHADOW_FUNCTION = "shadow"
OWN_SHADOW_SIGNATURE = "float shadow(ShadowedPoint point)"

#: Where the built-in shadows are read from the scene's atlas, and the function it is in.
_BUILT_IN_READ = """    float lit = soft_shadow_over(false, tile, st, depth, search, bias, texel_span, slope, span,
                                 softness, perspective, dome_sun);
"""
_READING_FUNCTION = "// How much of the light whose entry is texel `entry`"

#: What a project's own shadows read a light's view through. The project's text lies in a
#: namespace, so a name of its own never meets one of Scene Render's or of MaterialX's.
_WHAT_THE_FUNCTION_READS_SLANG = """
// A point of a surface that a light's view shows, about to be lit by that light.
struct ShadowedPoint {
    // The light, by its place among the scene's, then the dome's suns after them.
    uint light;
    // The point, its surface's normal on the light's side and the way to the light, in the stage.
    float3 position;
    float3 normal;
    float3 towards_the_light;
    // How far the point lies from the light, along its view.
    float depth;
    // How soft the light's shadows are: its size, or the angle's share of a distant one.
    float softness;
    // Where the point lies in the light's view, and how the built-in shadows read it.
    float2 st;
    uint tile;
    float search;
    float bias;
    float texel_span;
    float slope;
    float span;
    bool perspective;
    // Whether the light is one of the dome's suns.
    bool dome_sun;
};

// The texel `offset` texels from where `point` lies in its light's view, kept inside that view.
float2 shadow_texel(ShadowedPoint point, float2 offset) {
    float2 origin = float2(float(point.tile % SHADOW_ATLAS_TILES), float(point.tile / SHADOW_ATLAS_TILES))
                  * SHADOW_TILE_SIZE;
    return origin + clamp(point.st * SHADOW_TILE_SIZE + offset, 0.5, SHADOW_TILE_SIZE - 0.5);
}

// How lit `point` is by what its light saw `offset` texels of the shadow map away: 1 where
// nothing stands before it, 0 where something does, between over the texel at an edge.
float lit_at_offset(ShadowedPoint point, float2 offset) {
    float2 at = shadow_texel(point, offset);
    // Read farther along a slope, the surface itself lies nearer the light.
    return lit_at(at, point.depth - point.bias - point.texel_span * point.slope * length(offset));
}

// How far from the light the nearest thing it saw `offset` texels away is, along its view.
float caster_depth_at_offset(ShadowedPoint point, float2 offset) {
    return caster_at(false, int2(shadow_texel(point, offset)));
}

// How wide one texel of the shadow map is at `point`, in the scene's units.
float shadow_texel_width(ShadowedPoint point) {
    return point.texel_span;
}

// What the built-in shadows answer for `point`.
float built_in_shadow(ShadowedPoint point) {
    return soft_shadow_over(false, point.tile, point.st, point.depth, point.search, point.bias,
                            point.texel_span, point.slope, point.span, point.softness, point.perspective,
                            point.dome_sun);
}

namespace the_project_s_own_shadows {
"""

#: The built-in reading's place taken by the project's function, whose answer is kept from 0 to 1.
_OWN_READ = """    ShadowedPoint shadowed;
    shadowed.light = entry_texel < view.light_count
                   ? entry_texel
                   : view.light_count + (entry_texel - view.light_count) / TEXELS_PER_DOME_SUN;
    shadowed.position = world;
    shadowed.normal = n;
    shadowed.towards_the_light = towards_the_light;
    shadowed.depth = depth;
    shadowed.softness = softness;
    shadowed.st = st;
    shadowed.tile = tile;
    shadowed.search = search;
    shadowed.bias = bias;
    shadowed.texel_span = texel_span;
    shadowed.slope = slope;
    shadowed.span = span;
    shadowed.perspective = perspective;
    shadowed.dome_sun = dome_sun;
    float lit = the_project_s_own_shadows::shadow(shadowed);
    // An answer below 0, or that is no number, leaves the point to the built-in shadows.
    if (!(lit >= 0.0)) lit = built_in_shadow(shadowed);
    lit = min(lit, 1.0);
"""


def _around_the_function() -> "tuple[str, str]":
    """The color pass's shadow reading, split where the project's text goes."""
    for expected in (_BUILT_IN_READ, _READING_FUNCTION):
        if SCENE_RENDER_SHADOW_READ_SLANG.count(expected) != 1:
            raise RuntimeError(f"Scene Render's shadows are read otherwise than its own shadows expect: no `{expected}`")
    before, after = SCENE_RENDER_SHADOW_READ_SLANG.split(_READING_FUNCTION)
    return (
        before + _WHAT_THE_FUNCTION_READS_SLANG,
        "}\n\n" + _READING_FUNCTION + after.replace(_BUILT_IN_READ, _OWN_READ),
    )


SHADOW_READ_BEFORE_THE_OWN_SLANG, SHADOW_READ_AFTER_THE_OWN_SLANG = _around_the_function()
_COLOR_BEFORE, _COLOR_AFTER = SCENE_RENDER_COLOR_FRAGMENT_SLANG.split(SCENE_RENDER_SHADOW_READ_SLANG)


def own_shadows_part(kernel_arguments: "dict[str, Any]", bindings_handed: "Iterable[str]") -> OwnShaderPart:
    """The color pass with a project's own shadows, its kernel built with `kernel_arguments` and
    handed the textures `bindings_handed` names."""
    return OwnShaderPart(
        "shadows",
        OWN_SHADOW_FUNCTION,
        OWN_SHADOW_SIGNATURE,
        _COLOR_BEFORE + SHADOW_READ_BEFORE_THE_OWN_SLANG,
        SHADOW_READ_AFTER_THE_OWN_SLANG + _COLOR_AFTER,
        kernel_arguments,
        frozenset(bindings_handed),
    )


class ColorKernel:
    """The color pass's kernel: the built-in one, or the one with the project's own shadows."""

    def __init__(self, gpu: Any, project_directory: str, kernel_arguments: "dict[str, Any]") -> None:
        kernel_arguments = {
            "color_attachment_formats": [HDR_COLOR_FORMAT, SHOWN_AS_IT_ARRIVES_FORMAT, VIDEO_LIGHT_FORMAT],
            "color_blend": COLOR_BLEND,
            **kernel_arguments,
        }
        self._built_in = gpu.create_graphics_kernel(
            fragment_source=SCENE_RENDER_COLOR_FRAGMENT_SLANG, label="scene-render-color", **kernel_arguments
        )
        #: The shader the project names to read the shadows with.
        self.own_shader = OwnShader(
            own_shadows_part(kernel_arguments, self._built_in.binding_names), project_directory
        )

    def take_up(self, gpu: Any, shader_name: str, materials: "OwnShadowsOfMaterials") -> Any:
        """The kernel this frame's color pass draws with, following the project's shader file
        `shader_name` names, none where it is empty, and `materials` following the same text."""
        self.own_shader.take_up(gpu, shader_name)
        own = self.own_shader.kernel
        text = self.own_shader.drawn_text
        materials.follow(
            None
            if own is None or text is None
            else SHADOW_READ_BEFORE_THE_OWN_SLANG + text + SHADOW_READ_AFTER_THE_OWN_SLANG
        )
        return self._built_in if own is None else own


@dataclass(frozen=True)
class _AskedFor:
    """A surface's kernel with the shadows followed: the request, none where its shader could not
    be written with them, for `why_not`, and what the kernel is called."""

    label: str
    request: Any = None
    why_not: object = None

    def answered(self) -> bool:
        return self.request is None or self.request.state in ("ready", "refused")


class OwnShadowsOfMaterials:
    """The kernels of the surfaces drawn through MaterialX with the project's own shadows, asked
    for once the color pass draws with them and each surface's built-in one is ready.

    One surface's shader is written a frame, and every surface changes in one frame, once all of
    them are built: writing a shader takes milliseconds, and the frame program is declared again
    whenever a pass's kernel changes, so either would skip frames if done surface by surface."""

    def __init__(self, warn_once: "Callable[[str], None]") -> None:
        self._warn_once = warn_once
        self._shadow_read: "str | None" = None
        # By surface: the kernel asked for with the shadows followed and not drawn with yet, and
        # the one drawn with, none where its built-in one draws.
        self._asked: "dict[Any, _AskedFor]" = {}
        self._drawn: "dict[Any, Any]" = {}
        # The surfaces whose kernel with the shadows followed is drawn with, or was refused.
        self._landed: "set[Any]" = set()
        # Whether this frame wrote a surface's shader, or leaves writing one to the next, and
        # whether a surface it drew is still to be asked for.
        self._wrote_one = False
        self._one_left_to_ask_for = False

    def follow(self, shadow_read: "str | None") -> None:
        """Begin a frame drawn with the shadows `shadow_read` reads, or the built-in ones with
        none. Until every surface's kernel is built with a new text, each draws with the one
        before."""
        if shadow_read != self._shadow_read:
            self._shadow_read = shadow_read
            self._asked, self._landed = {}, set()
            # The color pass changes its kernel in this frame, which is work enough for one.
            self._wrote_one, self._one_left_to_ask_for = True, False
            if shadow_read is None:
                self._drawn = {}
            return
        if self._asked and not self._one_left_to_ask_for and all(each.answered() for each in self._asked.values()):
            self._draw_with_those_asked_for()
        self._wrote_one = self._one_left_to_ask_for = False

    def kernel(
        self,
        gpu: Any,
        surface: Any,
        built_in: Any,
        fragment_reading: "Callable[[str], str]",
        kernel_arguments: "dict[str, Any]",
    ) -> Any:
        """The kernel `surface` draws with, `built_in` while its own is not drawn with yet.
        `fragment_reading` writes its fragment stage around the shadows' Slang, and
        `kernel_arguments` is what else its kernel is built with, its label among them."""
        if self._shadow_read is None:
            return built_in
        if surface not in self._landed and surface not in self._asked:
            if self._wrote_one:
                self._one_left_to_ask_for = True
            else:
                self._wrote_one = True
                self._asked[surface] = self._ask_for(gpu, self._shadow_read, fragment_reading, kernel_arguments)
        return self._drawn.get(surface, built_in)

    @staticmethod
    def _ask_for(
        gpu: Any, shadow_read: str, fragment_reading: "Callable[[str], str]", kernel_arguments: "dict[str, Any]"
    ) -> _AskedFor:
        label = kernel_arguments["label"]
        try:
            fragment = fragment_reading(shadow_read)
        except Exception as failure:
            return _AskedFor(label, why_not=failure)
        return _AskedFor(label, gpu.request_graphics_kernel(fragment_source=fragment, **kernel_arguments))

    def _draw_with_those_asked_for(self) -> None:
        for surface, asked in self._asked.items():
            if asked.request is not None and asked.request.state == "ready":
                self._drawn[surface] = asked.request.kernel()
                continue
            self._drawn.pop(surface, None)
            self._warn_once(
                f"Scene Render draws the built-in shadows on {asked.label}: the project's own do not "
                f"compile into its shader: {asked.why_not if asked.request is None else asked.request.refusal}"
            )
        self._landed.update(self._asked)
        self._asked = {}
