# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The far side of the glass a Scene Render draws, for the near side to show through itself: where it
lets no light through, as a stripe of a striped ball, and the light it sends there.

Glass that bends light is drawn whole over what is behind it, and its far side is behind it too, but
is met where the bent light leaves, not straight behind, or straight behind only where the glass is a shell
too thin to bend it. So the far sides are drawn ahead of the glass
into a picture of their own, half as wide and as tall, with how near each is, and the near side looks
the place its light leaves at up there. They are drawn matte, as their own surface's shader would take
another as long to build, and metal as one color of what it mirrors: seen through glass both ways, it
is dark, and bent besides."""

from __future__ import annotations

from typing import Any

from .materialx_shaders import SceneRenderBindings
from .preview_surface_materialx import is_textured
from .scene_render_frame_passes import HDR_COLOR_FORMAT, FramePass, ProgramTargets
from .scene_render_pass_names import FAR_SIDES_OF_THE_GLASS_PASS
from .scene_render_frame_program import ExtentOf
from .scene_render_glass import (
    FAR_SIDES_BINDING,
    FAR_SIDES_NEARNESS_BINDING,
    GLASS_THICKNESS_SLANG,
)
from .scene_render_matte import matte_light_slang
from .scene_render_dome_suns import SUNS_SPECULAR_BINDING
from .scene_render_targets import DEPTH_DRAWN_USAGE, DEPTH_TEXTURE_FORMAT

#: The names the frame program holds the far sides' light and nearness under, and how much smaller
#: than the picture they are, in halvings.
FAR_SIDES_LIGHT = "far sides of the glass"
FAR_SIDES_NEARNESS = "nearness of the far sides"
_HALVED = 1
#: The share of the light from all around that reaches the inside of glass some of which lets none
#: through, taken as half of it: the rest is held back by the glass before it. A lamp's reaches it only
#: bent into a spot, which is left out.
_REACHES_THE_INSIDE = 0.5


def may_hold_light_back(row: "dict[str, Any]") -> bool:
    """Whether glass of the surface `row`, as `DrawingTextures.preview_surface_materials` names it, may
    somewhere let less than all light through, so that its far side shows: clear glass has none."""
    metallic = row["inputs"].get("metallic", [0.0])
    return row["opacity"] is None or row["opacity"] > 0.0 or is_textured(metallic) or any(metallic)


def is_a_tinted_shell(row: "dict[str, Any]") -> bool:
    """Whether glass of the surface `row` is a shell too thin to bend light, tinting it at both of its
    sides: a glTF file's glass that states no volume, or whose thickness texture may hold none somewhere,
    unless it is white."""
    color = row["inputs"]["base_color"] if row["model"] == "gltf_pbr" else [1.0]
    thickness = row["inputs"].get("thickness")
    return (is_textured(thickness) or thickness == [0.0]) and (is_textured(color) or min(color) < 1.0)


def shows_its_far_side(draw: Any) -> bool:
    """Whether a see-through `draw` of the scene's surfaces is of glass that may show its far side."""
    return draw.kind.draws_glass and any(may_hold_light_back(row) or is_a_tinted_shell(row) for row in draw.rows.values())


def _far_sides_slang(bindings: SceneRenderBindings) -> str:
    return f"""{matte_light_slang(bindings, bindings.shadow_read)}
{GLASS_THICKNESS_SLANG}
struct FarSide {{
    // The light it sends, by the share of it that lets none through, and that share.
    float4 light : SV_Target0;
    float nearness : SV_Target1;
}};
FarSide main(VertexToFragment fragment) {{
    take_the_texture_coordinates(fragment, drawn_share());
    // The faces turned away of a surface laid out twice, of glass that is no flat sheet.
    if (fragment.faces < 0.5 || fragment.faces > 1.5 || fragment.material < 0) discard;
    if (glass_thickness(fragment) <= 0.0 || fades_all_of_its_light(fragment)) discard;
    discard_what_is_not_drawn(fragment);
    float metal = saturate(material_input(input_texel(material_record(fragment.material), 2), fragment.texture_coordinates).x);
    float solid = 1.0 - (1.0 - blended_opacity(fragment)) * (1.0 - metal);
    // What the picture was found to be lit by is read by the picture's own pixels.
    fragment.clip_position.xy *= {1 << _HALVED}.0;
    float3 base, glow;
    float3 light = matte_light(fragment, metal, false, base, glow) * {_REACHES_THE_INSIDE!r};
    FarSide seen;
    // The light on it came in through the glass, whose color is taken as its own.
    seen.light = float4(min(base * base * light + glow, {bindings.brightest!r}) * solid, solid);
    float ahead = max(fragment.camera_depth, 1e-6);
    seen.nearness = saturate((1.0 / ahead - 1.0 / view.far) / (1.0 / view.near - 1.0 / view.far));
    return seen;
}}
"""


class FarSidesOfTheGlass:
    """The kernel drawing the far sides, asked for with the first glass a Scene Render draws, and what
    it draws into, held by the frame program while a frame draws them."""

    def __init__(self, kernel_arguments: "dict[str, Any]", bindings: SceneRenderBindings) -> None:
        # Nothing of the picture stands before them that does not stand before the glass itself.
        never = {"depth_test", "depth_write", "depth_attachment_format"}
        unread = (bindings.specular, SUNS_SPECULAR_BINDING)
        self._arguments = {
            **{name: value for name, value in kernel_arguments.items() if name not in never},
            "samplers": {name: each for name, each in kernel_arguments["samplers"].items() if name not in unread},
            "color_attachment_formats": [HDR_COLOR_FORMAT, DEPTH_TEXTURE_FORMAT],
            "fragment_source": _far_sides_slang(bindings),
            "label": "scene-render-far-sides",
        }
        self._request: Any = None
        self._nothing: "dict[str, Any] | None" = None
        self.targets = ProgramTargets(
            {
                FAR_SIDES_LIGHT: (HDR_COLOR_FORMAT, DEPTH_DRAWN_USAGE),
                FAR_SIDES_NEARNESS: (DEPTH_TEXTURE_FORMAT, DEPTH_DRAWN_USAGE),
            },
            shift=_HALVED,
        )

    def ready(self, gpu: Any) -> bool:
        """Whether the kernel is built, asking for it the first time. Raises `RuntimeError` where the
        engine refused it."""
        if self._request is None:
            self._request = gpu.request_graphics_kernel(**self._arguments)
        if self._request.state == "refused":
            raise RuntimeError(self._request.refusal)
        return self._request.state == "ready"

    def bindings(self, gpu: Any, drawn: bool) -> "dict[str, Any]":
        """What glass reads the far sides through: those a frame has `drawn`, or none."""
        if drawn:
            return {
                FAR_SIDES_BINDING: self.targets[FAR_SIDES_LIGHT],
                FAR_SIDES_NEARNESS_BINDING: self.targets[FAR_SIDES_NEARNESS],
            }
        if self._nothing is None:
            self._nothing = {
                name: gpu.acquire_texture(1, 1, texture_format, DEPTH_DRAWN_USAGE, stays_in_the_node=True)
                for name, texture_format in (
                    (FAR_SIDES_BINDING, HDR_COLOR_FORMAT),
                    (FAR_SIDES_NEARNESS_BINDING, DEPTH_TEXTURE_FORMAT),
                )
            }
        return self._nothing

    def drawn(self, arguments: "dict[str, Any]") -> FramePass:
        """The pass drawing the far sides among the corners `arguments`, a see-through surface's draw's,
        draws, the farthest first."""
        kernel = self._request.kernel()
        left_out = {"depth_target", "keep"}
        return FramePass(
            FAR_SIDES_OF_THE_GLASS_PASS,
            kernel,
            {
                **{name: value for name, value in arguments.items() if name not in left_out},
                "bindings": {name: bound for name, bound in arguments["bindings"].items() if name in kernel.binding_names},
                "color_targets": [self.targets[FAR_SIDES_LIGHT], self.targets[FAR_SIDES_NEARNESS]],
                "extent": ExtentOf(_HALVED),
            },
        )
