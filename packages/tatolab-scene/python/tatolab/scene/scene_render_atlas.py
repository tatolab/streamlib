# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The atlas a Scene Render reads its materials' textures from, with its mip chain.

The drawing's atlas is written into a texture the CPU reaches, drawn into level 0 of a texture
with a mip chain, and the engine fills the levels below it, so a texture seen from far away or
at a grazing angle is read from the level its pixels cover and does not shimmer. The atlas's
gutters keep each texture from blending into its neighbour down to the last level.
"""

from __future__ import annotations

from typing import Any

import numpy

from . import _native

#: The numpy type of each channel of the atlas, by the texture format the drawing names for it:
#: eight bits while every texture is, 16-bit floats once any is.
ATLAS_CHANNEL_TYPES = {"rgba8_unorm": numpy.uint8, "rgba16_float": numpy.float16}
#: The atlas as the drawing's texels are written into it.
STAGED_USAGE = ["texture_binding"]
#: The atlas with its chain: drawn into, then sampled.
CHAINED_USAGE = ["render_attachment", "texture_binding"]
#: The binding the copy into level 0 reads the written atlas through.
STAGED_BINDING = "staged_atlas"

#: A vertex stage covering the whole target with one triangle of three corners, for a draw that
#: shades every pixel once.
FULL_SCREEN_TRIANGLE_SLANG = """
float4 main(uint corner : SV_VulkanVertexID) : SV_Position {
    float2 at = float2(float((corner << 1u) & 2u), float(corner & 2u));
    return float4(at * 2.0 - 1.0, 0.0, 1.0);
}
"""

_COPY_SLANG = f"""
[[vk::binding(0, 0)]] Sampler2D {STAGED_BINDING};
float4 main(float4 position : SV_Position) : SV_Target0 {{
    return {STAGED_BINDING}.Load(int3(int2(position.xy), 0));
}}
"""


def atlas_mip_levels(width: int, height: int) -> int:
    """How many mip levels an atlas of `width` x `height` is read through: as many as its
    gutters keep apart, and no more than halve it down to one texel."""
    return min(_native.DrawingTextures.ATLAS_MIP_LEVELS, max(width, height).bit_length())


def write_texels_into(handle: Any, data: bytes, width: int, rows: int, dtype: Any) -> None:
    """Write `data`, `rows` rows of `width` four-component texels of `dtype`, into `handle`."""
    handle.lock(read_only=False)
    try:
        handle.as_numpy()[:rows, :width] = numpy.frombuffer(data, dtype=dtype).reshape(
            rows, width, 4
        )
    finally:
        handle.unlock()


class AtlasKernels:
    """The kernels that copy a written atlas into level 0 of its chain, one for each format,
    made once with the node."""

    def __init__(self, gpu: Any) -> None:
        self.copy_into = {
            texture_format: gpu.create_graphics_kernel(
                color_attachment_formats=[texture_format],
                vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
                fragment_source=_COPY_SLANG,
                label=f"scene-render-atlas-copy-{texture_format}",
            )
            for texture_format in ATLAS_CHANNEL_TYPES
        }


class ChainedAtlas:
    """The atlas with its mip chain, kept while the next drawing's is the same size and format,
    and drawn again only when the drawing's atlas changed."""

    def __init__(self, kernels: AtlasKernels) -> None:
        self._kernels = kernels
        self._held: Any = None
        self._written: "int | None" = None

    def forget_what_was_written(self) -> None:
        self._written = None

    def atlas(self, gpu: Any, textures: Any) -> Any:
        """The chained atlas holding `textures`' atlas, written first where it holds another.
        The texture the drawing's texels are written into is let go once they are drawn into
        the chain."""
        width, height, texture_format = textures.atlas_width, textures.atlas_height, textures.atlas_format
        levels = atlas_mip_levels(width, height)
        held = self._held
        if held is not None and self._written == textures.atlas_generation:
            return held
        if held is None or (held.width, held.height, held.format) != (width, height, texture_format):
            chained = gpu.acquire_texture(
                width, height, texture_format, CHAINED_USAGE, mip_level_count=levels
            )
            if held is not None:
                # Forgotten before it is closed, so a refusal below leaves no closed texture
                # behind to be handed out again.
                self._held = None
                held.close()
            self._held = held = chained
        self._written = None
        staged = gpu.acquire_texture(width, height, texture_format, STAGED_USAGE)
        try:
            write_texels_into(staged, textures.atlas, width, height, ATLAS_CHANNEL_TYPES[texture_format])
            self._kernels.copy_into[texture_format].draw(
                bindings={STAGED_BINDING: staged},
                color_targets=[held],
                extent=(width, height),
                vertex_count=3,
                color_target_mip_levels=[0],
            )
            if levels > 1:
                gpu.fill_mip_chain(held)
        finally:
            staged.close()
        self._written = textures.atlas_generation
        return held
