# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The solid parts of see-through surfaces whose opacity a texture gives, such as leaves cut out of
flat cards, hiding what is behind them.

See-through meshes are laid over each other whole, farthest first, but one mesh's own triangles are
drawn in the order it holds them: a tree in one mesh shows its far leaves over its near ones. So the
solid parts' depth is drawn ahead of them, over the opaque surfaces and leaving their light as it
is, and of the leaves only the nearest solid ones, and the soft edges before them, are laid over it.
"""

from __future__ import annotations

from typing import Any

from .scene_render_frame_passes import DEPTH_ATTACHMENT, HDR_COLOR, HDR_COLOR_FORMAT, FramePass
from .scene_render_pass_names import SOLID_PARTS_OF_CUT_OUTS_PASS
from .scene_render_images import CLAMPED_IMAGES_BINDING, IMAGE_SAMPLERS, IMAGES_BINDING
from .scene_render_instances import DRAWS_OF_ONE_KERNEL_IN_A_BATCH
from .scene_render_shaders import SCENE_RENDER_SHARED_SLANG
from .scene_render_targets import COLOR_BLEND

#: The opacity from which a part is solid: under it, what is behind still shows, so it stays drawn.
SOLID_FROM = 0.9

_SOLID_PARTS_SLANG = f"""{SCENE_RENDER_SHARED_SLANG}
// Nothing of it shows: the blend keeps the light drawn, and its depth hides what is behind it.
float4 main(VertexToFragment fragment) : SV_Target0 {{
    st_slopes = slopes_of(ddx(fragment.texture_coordinates), ddy(fragment.texture_coordinates));
    discard_what_is_not_drawn(fragment);
    if (fragment.card != 0 || fragment.material < 0) discard;
    // One opacity over a whole surface is glass's, or a film's, which hides nothing.
    bool read_from_a_texture = texel_of(records, input_texel(material_record(fragment.material), 1)).w > 0.5;
    if (!read_from_a_texture || blended_opacity(fragment) < {SOLID_FROM!r}) discard;
    return float4(0.0, 0.0, 0.0, 0.0);
}}
"""


def may_be_cut_out(row: "dict[str, Any]") -> bool:
    """Whether a texture may give the opacity of the surface `row`: a Preview Surface's says so, and a
    document's is known by its record alone."""
    return "document" in row or row.get("opacity") is None


class CutOuts:
    """The kernel drawing the solid parts' depth, built with the node."""

    def __init__(self, gpu: Any, kernel_arguments: "dict[str, Any]") -> None:
        self.kernel = gpu.create_graphics_kernel(
            fragment_source=_SOLID_PARTS_SLANG,
            label="scene-render-cut-outs",
            color_attachment_formats=[HDR_COLOR_FORMAT],
            color_blend=COLOR_BLEND,
            **{**kernel_arguments, "samplers": IMAGE_SAMPLERS, "depth_write": True},
        )

    def passes(self, drawn: "list[tuple[int | None, dict[str, Any]]]", targets: Any) -> "list[FramePass]":
        """The passes drawing the solid parts' depth into `targets`, of the see-through surfaces drawn
        with each arguments of `drawn`, beside the instanced object they draw the copies of: those of
        one object, or of the scene itself, that follow each other in one draw."""
        joined: "list[tuple[int | None, dict[str, Any]]]" = []
        for copies_of, arguments in drawn:
            if not joined or joined[-1][0] != copies_of:
                joined.append((copies_of, dict(arguments)))
                continue
            whole = joined[-1][1]
            whole["index_count"] = arguments["first_index"] + arguments["index_count"] - whole["first_index"]
            whole["bindings"] = {
                **whole["bindings"],
                **{
                    name: {**whole["bindings"][name], **arguments["bindings"][name]}
                    for name in (IMAGES_BINDING, CLAMPED_IMAGES_BINDING)
                },
            }
        kept = [targets[HDR_COLOR], targets[DEPTH_ATTACHMENT]]
        return [
            FramePass(
                SOLID_PARTS_OF_CUT_OUTS_PASS,
                self.kernel,
                {
                    **arguments,
                    "bindings": {
                        name: bound for name, bound in arguments["bindings"].items() if name in self.kernel.binding_names
                    },
                    "color_targets": kept[:1],
                    "keep": kept,
                },
            )
            # One past those a kernel draws in a batch goes without, its parts laid over each other
            # as the mesh holds them.
            for _, arguments in joined[:DRAWS_OF_ONE_KERNEL_IN_A_BATCH]
        ]
