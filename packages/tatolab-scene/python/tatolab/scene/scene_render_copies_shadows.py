# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The shadows the copies of a Scene Render's instanced objects cast, drawn over the scene's own
so copies that move leave the scene's shadows as they are.

The shadow atlas holds the scene's shadows alone, drawn again only when the scene changes. While
the scene holds an instanced object, the surfaces read a second atlas instead: the scene's tiles
laid in, then every copy drawn into every tile, the nearest caster kept by blending with `max`,
since an atlas holds the more the nearer its caster is. It is drawn again when either changed.

Each copy's row is read from a texture by the instance's index, so it is written once however many
tiles it is drawn into: instance `index` draws copy `index / tiles` into tile `index % tiles`.
"""

from __future__ import annotations

from typing import Any, Iterable

import numpy

from . import _native
from .scene_render_color_pass_bindings import SHADOW_ATLAS_BINDING_NUMBER
from .scene_render_frame_passes import CARD_LANDING_COPY, FramePass
from .scene_render_frame_program import Counts, FrameCopy
from .scene_render_instances import FLOATS_DRAWN_PER_ROW, INDEXED, CopiesDrawn
from .scene_render_shadow_shaders import SCENE_RENDER_SHADOW_FRAGMENT_SLANG, SCENE_RENDER_SHADOW_VERTEX_SLANG
from .scene_render_shadows import (
    MOST_SHADOW_TILES,
    SHADOW_ATLAS_BINDING,
    SHADOW_ATLAS_FORMAT,
    SHADOW_ATLAS_SAMPLER,
    SHADOW_ATLAS_SIZE,
    SHADOW_ATLAS_TILES,
    SHADOW_VIEWS_BINDING,
    Shadows,
)
from .scene_render_texels_copied_in_on_the_gpu import COPIED_INTO_AND_SAMPLED_USAGE, TexelsCopiedInOnTheGpu

#: The binding the copies' rows are read through: the number of the shadow atlas, which the pass
#: drawing into it does not read.
COPIES_ROWS_BINDING = "copies_rows"
#: The copies' rows' texture: how many tiles there are in the first texel, then each copy's row.
COPIES_ROWS_FORMAT = "rgba32_float"
TEXELS_PER_COPY = FLOATS_DRAWN_PER_ROW // 4

_MAIN_SIGNATURE = "VertexToFragment main(Corner corner, uint vertex_index : SV_VulkanVertexID) {"
_INSTANCE_FIELDS = """    [[vk::location(7)]] float4 copy_at_and_tile : COPY_AT;
    [[vk::location(8)]] float4 copy_size_and_number : COPY_SIZE;
    [[vk::location(9)]] float4 copy_color : COPY_COLOR;
"""
assert SCENE_RENDER_SHADOW_VERTEX_SLANG.count(_MAIN_SIGNATURE) == 1
assert SCENE_RENDER_SHADOW_VERTEX_SLANG.count(_INSTANCE_FIELDS) == 1

#: The vertex stage: the shadow pass's, with the row of the copy an instance draws, and the tile
#: it draws it into, told by the instance's index.
COPIES_SHADOWS_VERTEX_SLANG = (
    SCENE_RENDER_SHADOW_VERTEX_SLANG.replace(_INSTANCE_FIELDS, "")
    .replace("corner.copy_", "copy_row_")
    .replace(
        _MAIN_SIGNATURE,
        f"""[[vk::binding({SHADOW_ATLAS_BINDING_NUMBER}, 0)]] Sampler2D {COPIES_ROWS_BINDING};

VertexToFragment main(Corner corner, uint vertex_index : SV_VulkanVertexID,
                      uint instance_index : SV_VulkanInstanceID) {{
    uint tile_count = max(uint(texel_of({COPIES_ROWS_BINDING}, 0u).x + 0.5), 1u);
    uint copy_row = 1u + instance_index / tile_count * {TEXELS_PER_COPY}u;
    float4 copy_row_at_and_tile = float4(texel_of({COPIES_ROWS_BINDING}, copy_row).xyz,
                                         float(instance_index % tile_count));
    float4 copy_row_size_and_number = texel_of({COPIES_ROWS_BINDING}, copy_row + 1u);
    float4 copy_row_color = texel_of({COPIES_ROWS_BINDING}, copy_row + 2u);""",
    )
)

#: Lays each tile the scene's shadows fill, one an instance, into the same place of the atlas
#: drawn into.
TILE_VERTEX_SLANG = f"""
float4 main(uint vertex_index : SV_VulkanVertexID, uint tile : SV_VulkanInstanceID) : SV_Position {{
    float2 corner = float2(float((0x32u >> vertex_index) & 1u), float((0x2Cu >> vertex_index) & 1u));
    float2 placed = float2(float(tile % {SHADOW_ATLAS_TILES}u), float(tile / {SHADOW_ATLAS_TILES}u));
    return float4((placed + corner) * (2.0 / {SHADOW_ATLAS_TILES}.0) - 1.0, 0.0, 1.0);
}}
"""
VERTICES_PER_TILE = 6
TILE_FRAGMENT_SLANG = f"""
[[vk::binding(0, 0)]] Sampler2D {SHADOW_ATLAS_BINDING};
float main(float4 at : SV_Position) : SV_Target0 {{
    return {SHADOW_ATLAS_BINDING}.Load(int3(int2(at.xy), 0)).r;
}}
"""


def texels_of_the_rows(rows: "numpy.ndarray", tiles: int) -> bytes:
    """The rows' texture's texels for the copies whose rows are `rows`, drawn into `tiles` tiles,
    filling the fewest whole rows of it a power of two of them holds."""
    width = _native.DrawingTextures.DATA_TEXTURE_WIDTH
    needed = 1 + len(rows) * TEXELS_PER_COPY
    height = 1
    while height * width < needed:
        height *= 2
    texels = numpy.zeros((height * width, 4), dtype="<f4")
    texels[0, 0] = tiles
    texels[1:needed] = rows.reshape(-1, 4)
    return texels.tobytes()


class CopiesShadows:
    """The kernels drawing the copies' shadows over the scene's, and the texture their rows are
    read from."""

    def __init__(self, gpu: Any, kernel_arguments: "dict[str, Any]") -> None:
        self.lay_in = gpu.create_graphics_kernel(
            color_attachment_formats=[SHADOW_ATLAS_FORMAT],
            vertex_source=TILE_VERTEX_SLANG,
            fragment_source=TILE_FRAGMENT_SLANG,
            samplers={SHADOW_ATLAS_BINDING: SHADOW_ATLAS_SAMPLER},
            label="scene-render-scene-shadows-laid-in",
        )
        corners, _ = kernel_arguments["vertex_input"]
        self.cast = gpu.create_graphics_kernel(
            color_attachment_formats=[SHADOW_ATLAS_FORMAT],
            fragment_source=SCENE_RENDER_SHADOW_FRAGMENT_SLANG,
            # The nearest caster holds the most, so no depth attachment is drawn against.
            color_blend={
                "src_color_factor": "one", "dst_color_factor": "one", "color_op": "max",
                "src_alpha_factor": "one", "dst_alpha_factor": "one", "alpha_op": "max",
            },
            label="scene-render-copies-shadows",
            **{
                **{name: value for name, value in kernel_arguments.items() if name != "depth_test"},
                "vertex_source": COPIES_SHADOWS_VERTEX_SLANG,
                "vertex_input": [corners],
            },
        )
        self._rows: Any = None
        self._rows_filled_through = TexelsCopiedInOnTheGpu()
        self._written: "bytes | None" = None
        #: The pixel buffer holding the rows no frame has copied into their texture yet.
        self._to_copy_in: "int | None" = None

    def take_up(self, gpu: Any, copies: CopiesDrawn, shadows: Shadows) -> None:
        """Write the rows of `copies` as they are now, which the next frame copies in ahead of its
        passes, where the atlas `shadows` lays them over is drawn next. Raises `RuntimeError` when the GPU refuses the texture, keeping the one held."""
        if shadows.with_copies is None or not copies.each_object:
            return
        texels = texels_of_the_rows(copies.rows_as_drawn, shadows.tiles)
        if texels == self._written:
            return
        width = _native.DrawingTextures.DATA_TEXTURE_WIDTH
        height = len(texels) // (16 * width)
        # Written again next frame, whatever keeps this one from being written.
        self._written = self._to_copy_in = None
        if self._rows is None or self._rows.height != height:
            made = gpu.acquire_texture(
                width, height, COPIES_ROWS_FORMAT, COPIED_INTO_AND_SAMPLED_USAGE, stays_in_the_node=True
            )
            if self._rows is not None:
                self._rows.close()
            self._rows = made
        self._to_copy_in = self._rows_filled_through.write(gpu, self._rows, texels, numpy.float32)
        self._written = texels

    def landing(self) -> "tuple[list[FrameCopy], dict[str, bool]]":
        """The copies landing the rows in their texture, one from each pixel buffer they are
        written into in turn, and the flag of each: on for the one written last, until a frame
        ran with it."""
        if self._rows is None:
            return [], {}
        flags = [f"copies' rows land from {place}" for place in range(len(self._rows_filled_through.pixel_buffers))]
        return [
            FrameCopy(pixel_buffer, self._rows, CARD_LANDING_COPY, flag)
            for pixel_buffer, flag in zip(self._rows_filled_through.pixel_buffers, flags)
        ], {flag: place == self._to_copy_in for place, flag in enumerate(flags)}

    def drawn(self) -> None:
        """A frame ran, the rows' copy with it."""
        self._to_copy_in = None

    def passes(
        self, copies: CopiesDrawn, shadows: Shadows, draw_arguments: "dict[str, Any]", constants: Any
    ) -> "Iterable[FramePass]":
        """The passes laying the scene's shadows into the atlas the surfaces read and drawing
        every copy's over them, run while the flag `Shadows.COPIES_FLAG` is on; none while the
        scene holds no instanced object."""
        if shadows.with_copies is None or shadows.of_the_scene is None or not shadows.tiles:
            return
        # Timed with the scene's shadows: a node reports at most 24 named timings.
        yield FramePass(
            "shadows",
            self.lay_in,
            {
                "bindings": {SHADOW_ATLAS_BINDING: shadows.of_the_scene},
                "color_targets": [shadows.with_copies],
                "extent": (SHADOW_ATLAS_SIZE, SHADOW_ATLAS_SIZE),
                "vertex_count": VERTICES_PER_TILE,
                "instance_count": shadows.tiles,
            },
            Shadows.COPIES_FLAG,
        )
        if self._rows is None:
            return
        # Only what its shaders read: the kernel refuses the rest.
        read = set(self.cast.binding_names)
        bindings = {
            name: surface
            for name, surface in {
                **draw_arguments["bindings"], SHADOW_VIEWS_BINDING: shadows.views, COPIES_ROWS_BINDING: self._rows
            }.items()
            if name in read
        }
        corners, *_ = draw_arguments["vertex_buffers"]
        arguments = {name: value for name, value in draw_arguments.items() if name not in INDEXED}
        for each in copies.each_object:
            first_copy = each.copies.first_instance - MOST_SHADOW_TILES
            yield FramePass(
                "shadows",
                self.cast,
                {
                    **arguments,
                    "bindings": bindings,
                    "vertex_buffers": [corners],
                    "color_targets": [shadows.with_copies],
                    "extent": (SHADOW_ATLAS_SIZE, SHADOW_ATLAS_SIZE),
                    "push_constants": constants,
                    "first_vertex": each.first_corner,
                    "vertex_count": each.corner_count,
                    "draw_counts": Counts(
                        {
                            "instance_count": each.copies.copies * shadows.tiles,
                            "first_instance": first_copy * shadows.tiles,
                        }
                    ),
                    "keep": [shadows.with_copies],
                },
                Shadows.COPIES_FLAG,
            )
