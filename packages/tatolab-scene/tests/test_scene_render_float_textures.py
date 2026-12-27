# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Scene Render node uploads each image its materials read into a texture of its own, at its own
resolution: a float texture into a 16-bit float one, which keeps its values above 1, and an
eight-bit texture into an eight-bit one. An image is uploaded once while drawings go on reading
it, and let go when none does."""

from __future__ import annotations

import struct
import zlib
from pathlib import Path

import numpy
from scene_render_stand_ins import a_scene_render, image_copy_draws, the_bound_images, the_room
from tatolab.scene import SceneState, _native
from tatolab.scene.scene_render_images import drawn_without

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


def test_a_float_texture_is_drawn_from_a_float_image_keeping_values_above_one(
    tmp_path: Path,
):
    scene = a_floor_reading(tmp_path, "bright.hdr", a_radiance_hdr_texel_of_four_two_and_one())
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(str(scene)))
    each_frame(ctx)

    assert not ctx.not_ready, ctx.not_ready
    images = the_bound_images(ctx)
    assert len(images) == 1, "a draw binds the drawing's images alone"
    bright = images[0]
    assert (bright.format, bright.width, bright.height) == ("rgba16_float", 2, 2)
    assert bright.pixels.dtype == numpy.float16
    assert bright.pixels[0, 0].tolist() == [4.0, 2.0, 1.0, 1.0]
    (copied,) = image_copy_draws(ctx)
    assert copied["bindings"]["staged_image"].writes == 1


def test_a_drawing_of_no_image_binds_one_white_texel(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)

    (white,) = the_bound_images(ctx)
    assert (white.width, white.height, white.pixels[0, 0].tolist()) == (1, 1, [255, 255, 255, 255])


def test_an_eight_bit_texture_is_drawn_from_an_eight_bit_image(tmp_path: Path):
    plain = a_floor_reading(tmp_path, "plain.png", a_png_texel_of((255, 51, 0, 255)))
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(str(plain)))
    each_frame(ctx)

    image = the_bound_images(ctx)[0]
    assert (image.format, image.pixels.dtype) == ("rgba8_unorm", numpy.uint8)
    assert image.pixels[0, 0].tolist() == [255, 51, 0, 255]


def test_an_image_still_read_is_kept_and_one_no_longer_read_is_let_go(tmp_path: Path):
    plain = a_floor_reading(tmp_path, "plain.png", a_png_texel_of((255, 51, 0, 255)))
    bright = a_floor_reading(tmp_path, "bright.hdr", a_radiance_hdr_texel_of_four_two_and_one())
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(str(plain)))
    each_frame(ctx)
    eight_bit = the_bound_images(ctx)[0]
    assert eight_bit.format == "rgba8_unorm"
    assert eight_bit.pixels[0, 0].tolist() == [255, 51, 0, 255]

    states.waiting.append(SceneState(str(plain)))
    each_frame(ctx)
    assert the_bound_images(ctx)[0] is eight_bit, (
        "the image the drawing still reads is kept"
    )
    assert len(image_copy_draws(ctx)) == 1, "and is not uploaded again"

    states.waiting.append(SceneState(str(bright)))
    each_frame(ctx)

    assert not ctx.not_ready, ctx.not_ready
    float_image = the_bound_images(ctx)[0]
    assert float_image is not eight_bit
    assert eight_bit.closed, "the image no drawing reads is let go"
    assert float_image.format == "rgba16_float"
    assert float_image.pixels[0, 0].tolist() == [4.0, 2.0, 1.0, 1.0]


class ManyImages:
    """A drawing's textures as `drawn_without` reads them: one unreadable texture, two images
    past the first `MOST_IMAGES`, and instances past `MOST_TRIANGLES`."""

    unreadable_textures = [("broken.png", "not a PNG")]
    image_paths = [f"image {index}.png" for index in range(_native.DrawingTextures.MOST_IMAGES + 2)]
    left_out_of_instances = (1200, 9_500_000)


def test_what_a_scene_is_drawn_without_is_named_with_why():
    most = _native.DrawingTextures.MOST_IMAGES
    assert drawn_without(ManyImages()) == [
        "the texture it cannot read (not a PNG): broken.png",
        f"the texture past the first {most} its materials and lights read: image {most}.png",
        f"the texture past the first {most} its materials and lights read: image {most + 1}.png",
        "1,200 of the meshes its scene places as instances, which have 9,500,000 triangles: "
        "it draws up to 4,000,000 in all",
    ]


def test_a_one_texel_image_is_held_as_two_by_two_so_it_keeps_a_chain(tmp_path: Path):
    plain = a_floor_reading(tmp_path, "plain.png", a_png_texel_of((255, 51, 0, 255)))
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(str(plain)))
    each_frame(ctx)

    (image,) = the_bound_images(ctx)
    assert (image.width, image.height, image.mip_level_count) == (2, 2, 2)
    assert image.pixels.reshape(-1, 4).tolist() == [[255, 51, 0, 255]] * 4


def test_the_same_path_in_another_stage_is_uploaded_again(tmp_path: Path):
    first = a_floor_reading(tmp_path, "plain.png", a_png_texel_of((255, 51, 0, 255)))
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(str(first)))
    each_frame(ctx)
    before = the_bound_images(ctx)[0]

    (tmp_path / "plain.png").write_bytes(a_png_texel_of((0, 0, 255, 255)))
    second = tmp_path / "another stage.usda"
    second.write_text(first.read_text())
    states.waiting.append(SceneState(str(second)))
    each_frame(ctx)

    after = the_bound_images(ctx)[0]
    assert after is not before and before.closed
    assert after.pixels[0, 0].tolist() == [0, 0, 255, 255]


def test_a_refused_upload_keeps_the_images_the_last_drawing_reads(tmp_path: Path):
    plain = a_floor_reading(tmp_path, "plain.png", a_png_texel_of((255, 51, 0, 255)))
    bright = a_floor_reading(tmp_path, "bright.hdr", a_radiance_hdr_texel_of_four_two_and_one())
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(str(plain)))
    each_frame(ctx)
    held = the_bound_images(ctx)[0]

    ctx.gpu_limited_access.refusing = "rgba16_float"
    states.waiting.append(SceneState(str(bright)))
    each_frame(ctx)

    assert ctx.not_ready and "cannot open its scene" in ctx.not_ready[-1]
    assert not held.closed, "the last drawing's image is held while the new one is refused"
    assert the_bound_images(ctx)[0] is held
