# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Scene Render node uploads a stage whose material reads a float texture into a 16-bit float
atlas, which keeps the texture's values above 1, and a stage of eight-bit textures into an
eight-bit one."""

from __future__ import annotations

import struct
import zlib
from pathlib import Path

import numpy
from scene_render_stand_ins import a_scene_render, the_room, the_written_atlas
from tatolab.scene import SceneState, _native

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
            asset inputs:file = @TEXTURE@
            float3 outputs:rgb
        }
    }
}
"""


def a_radiance_hdr_texel_of_four_two_and_one() -> bytes:
    """A 1x1 Radiance HDR image whose one texel is (4, 2, 1): mantissas 128, 64 and 32 under
    the shared exponent 2^(131 - 136)."""
    return b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 1 +X 1\n" + bytes([128, 64, 32, 131])


def a_png_texel_of(rgba: "tuple[int, int, int, int]") -> bytes:
    """A 1x1 eight-bit RGBA PNG whose one texel is `rgba`."""

    def chunk(kind: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    header = struct.pack(">IIBBBBB", 1, 1, 8, 6, 0, 0, 0)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", header)
        + chunk(b"IDAT", zlib.compress(b"\x00" + bytes(rgba)))
        + chunk(b"IEND", b"")
    )


def a_floor_reading(tmp_path: Path, texture_name: str, texture: bytes) -> Path:
    (tmp_path / texture_name).write_bytes(texture)
    scene = tmp_path / f"floor reading {texture_name}.usda"
    scene.write_text(A_FLOOR_READING_A_BRIGHT_TEXTURE_USDA.replace("TEXTURE", texture_name))
    return scene


#: Where a lone texture's first texel lands in the atlas: inside its gutter.
FIRST_TEXEL = (_native.DrawingTextures.ATLAS_GUTTER, _native.DrawingTextures.ATLAS_GUTTER)


def the_bound_atlas(ctx) -> object:
    colour_kernel = ctx.gpu_full_access.kernels[0]
    return colour_kernel.draws[-1]["bindings"]["atlas"]


def test_a_stage_reading_a_float_texture_is_drawn_from_a_float_atlas_keeping_values_above_one(
    tmp_path: Path,
):
    scene = a_floor_reading(tmp_path, "bright.hdr", a_radiance_hdr_texel_of_four_two_and_one())
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(str(scene)))
    each_frame(ctx)

    assert not ctx.not_ready, ctx.not_ready
    atlas = the_bound_atlas(ctx)
    assert atlas.format == "rgba16_float"
    assert atlas.pixels.dtype == numpy.float16
    assert the_written_atlas(ctx).writes == 1
    assert atlas.pixels[FIRST_TEXEL].tolist() == [4.0, 2.0, 1.0, 1.0]


def test_a_stage_of_eight_bit_textures_is_drawn_from_an_eight_bit_atlas(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)

    atlas = the_bound_atlas(ctx)
    assert atlas.format == "rgba8_unorm"
    assert atlas.pixels.dtype == numpy.uint8


def test_an_atlas_that_turns_float_at_the_same_size_is_acquired_anew_in_its_new_format(
    tmp_path: Path,
):
    plain = a_floor_reading(tmp_path, "plain.png", a_png_texel_of((255, 51, 0, 255)))
    bright = a_floor_reading(tmp_path, "bright.hdr", a_radiance_hdr_texel_of_four_two_and_one())
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(str(plain)))
    each_frame(ctx)
    eight_bit = the_bound_atlas(ctx)
    assert eight_bit.format == "rgba8_unorm"
    assert eight_bit.pixels[FIRST_TEXEL].tolist() == [255, 51, 0, 255]

    states.waiting.append(SceneState(str(bright)))
    each_frame(ctx)

    assert not ctx.not_ready, ctx.not_ready
    float_atlas = the_bound_atlas(ctx)
    assert float_atlas is not eight_bit
    assert eight_bit.closed
    assert (float_atlas.format, float_atlas.width, float_atlas.height) == (
        "rgba16_float",
        eight_bit.width,
        eight_bit.height,
    )
    assert float_atlas.pixels[FIRST_TEXEL].tolist() == [4.0, 2.0, 1.0, 1.0]
