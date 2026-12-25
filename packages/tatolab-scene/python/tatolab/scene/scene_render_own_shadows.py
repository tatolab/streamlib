# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A project's own shadows, read by every surface in place of Scene Render's built-in ones.

What each light sees is drawn as ever, into the shadow atlas. The project's function answers how
much of a light reaches a point from what that light saw, asked for every light at every pixel
while the scene is shaded, so it is compiled into the color pass's kernel and into the kernel of
every surface drawn through MaterialX. The color pass's is built first; once it draws, each
MaterialX kernel is built with the same text, and draws as it did until then. The shadows camera
cards cast are read by the built-in reading whatever the project's function answers, so a
presenter keeps theirs.
"""

from __future__ import annotations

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
                                 softness, perspective, widest);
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
    float widest;
    bool perspective;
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
                            point.texel_span, point.slope, point.span, point.softness, point.perspective, point.widest);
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
    shadowed.widest = widest;
    shadowed.perspective = perspective;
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


class OwnShadowsOfMaterials:
    """The kernels of the surfaces drawn through MaterialX with the project's own shadows, each
    built once the color pass draws with them and its built-in one is ready."""

    def __init__(self, warn_once: "Callable[[str], None]") -> None:
        self._warn_once = warn_once
        self._shadow_read: "str | None" = None
        # By surface: the kernel asked for with the shadows followed, none where its shader could
        # not be written with them, and the last one ready.
        self._asked: "dict[Any, Any]" = {}
        self._drawn: "dict[Any, Any]" = {}

    def follow(self, shadow_read: "str | None") -> None:
        """Draw with the shadows `shadow_read` reads, or the built-in ones with none. Until a
        surface's kernel is built with a new text it draws with the one before."""
        if shadow_read == self._shadow_read:
            return
        self._shadow_read = shadow_read
        self._asked = {}
        if shadow_read is None:
            self._drawn = {}

    def kernel(
        self,
        gpu: Any,
        surface: Any,
        built_in: Any,
        fragment_reading: "Callable[[str], str]",
        kernel_arguments: "dict[str, Any]",
    ) -> Any:
        """The kernel `surface` draws with, `built_in` while its own is not ready.
        `fragment_reading` writes its fragment stage around the shadows' Slang, and
        `kernel_arguments` is what else its kernel is built with, its label among them."""
        if self._shadow_read is None:
            return built_in
        if surface not in self._asked:
            self._asked[surface] = None
            try:
                fragment = fragment_reading(self._shadow_read)
            except Exception as failure:
                self._draw_the_built_in(surface, kernel_arguments, failure)
            else:
                self._asked[surface] = gpu.request_graphics_kernel(fragment_source=fragment, **kernel_arguments)
        asked = self._asked[surface]
        if asked is not None and asked.state == "ready":
            self._drawn[surface] = asked.kernel()
        elif asked is not None and asked.state == "refused":
            self._draw_the_built_in(surface, kernel_arguments, asked.refusal)
        return self._drawn.get(surface, built_in)

    def _draw_the_built_in(self, surface: Any, kernel_arguments: "dict[str, Any]", why: object) -> None:
        self._drawn.pop(surface, None)
        self._warn_once(
            f"Scene Render draws the built-in shadows on {kernel_arguments['label']}: "
            f"the project's own do not compile into its shader: {why}"
        )
