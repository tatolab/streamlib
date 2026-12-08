# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Scene Render node uploads a stage whose material reads a float texture into a 16-bit float
atlas, which keeps the texture's values above 1, and a stage of eight-bit textures into an
eight-bit one."""

from __future__ import annotations

from pathlib import Path

import numpy
from scene_render_stand_ins import a_scene_render, the_room
from tatolab.scene import SceneState

A_FLOOR_READING_A_BRIGHT_TEXTURE_USDA = """#usda 1.0
(
    upAxis = "Y"
)

def Xform "World"
{
    def Mesh "Floor" (
        prepend apiSchemas = ["MaterialBindingAPI"]
    )
    {
        int[] faceVertexCounts = [4]
        int[] faceVertexIndices = [0, 1, 2, 3]
        point3f[] points = [(-1, 0, -1), (1, 0, -1), (1, 0, 1), (-1, 0, 1)]
        texCoord2f[] primvars:st = [(0, 0), (1, 0), (1, 1), (0, 1)] (
            interpolation = "vertex"
        )
        rel material:binding = </World/Bright>
    }

    def Material "Bright"
    {
        token outputs:surface.connect = </World/Bright/Surface.outputs:surface>

        def Shader "Surface"
        {
            uniform token info:id = "UsdPreviewSurface"
            color3f inputs:emissiveColor.connect = </World/Bright/Image.outputs:rgb>
            token outputs:surface
        }

        def Shader "Image"
        {
            uniform token info:id = "UsdUVTexture"
            asset inputs:file = @bright.hdr@
            float3 outputs:rgb
        }
    }
}
"""


def a_radiance_hdr_texel_of_four_two_and_one() -> bytes:
    """A 1x1 Radiance HDR image whose one texel is (4, 2, 1): mantissas 128, 64 and 32 under
    the shared exponent 2^(131 - 136)."""
    return b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 1 +X 1\n" + bytes([128, 64, 32, 131])


def the_bound_atlas(ctx) -> object:
    colour_kernel = ctx.gpu_full_access.kernels[0]
    return colour_kernel.draws[-1]["bindings"]["atlas"]


def test_a_stage_reading_a_float_texture_is_drawn_from_a_float_atlas_keeping_values_above_one(
    tmp_path: Path,
):
    (tmp_path / "bright.hdr").write_bytes(a_radiance_hdr_texel_of_four_two_and_one())
    scene = tmp_path / "bright.usda"
    scene.write_text(A_FLOOR_READING_A_BRIGHT_TEXTURE_USDA)
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(str(scene)))
    each_frame(ctx)

    assert not ctx.not_ready, ctx.not_ready
    atlas = the_bound_atlas(ctx)
    assert atlas.format == "rgba16_float"
    assert atlas.pixels.dtype == numpy.float16
    assert atlas.writes == 1
    assert atlas.pixels[0, 0].tolist() == [4.0, 2.0, 1.0, 1.0]


def test_a_stage_of_eight_bit_textures_is_drawn_from_an_eight_bit_atlas(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)

    atlas = the_bound_atlas(ctx)
    assert atlas.format == "rgba8_unorm"
    assert atlas.pixels.dtype == numpy.uint8
