# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The images a Scene Render reads its materials' and lights' textures from, each its own
texture at its own resolution, with its mip chain.

Each image has a full mip chain, so a texture seen from far away or at a grazing angle is read from
the level its pixels cover and does not shimmer. An eight-bit image is kept compressed, every level
of it copied in, where the card samples compressed images. Any other is written into a texture the
CPU reaches and drawn into level 0, and the engine fills the levels below it. An image is uploaded
once, the first time a drawing reads its path, and kept while drawings go on reading it. The shaders
read the images as an array of `MOST_IMAGES` textures, each element the image the records name by
that index, bound twice: through a sampler that repeats and one that clamps. A draw binds only the
drawing's images, or one white texel for a drawing of none, and the engine fills the elements past
them with the first, which no record names.
"""

from __future__ import annotations

from typing import Any

import numpy

from . import _native
from .scene_render_compressed_images import Blocks, CompressedImages, uploaded_compressed

#: The numpy type of each channel of an image, by the texture format the drawing names for it.
IMAGE_CHANNEL_TYPES = {"rgba8_unorm": numpy.uint8, "rgba16_float": numpy.float16}
#: An image as the drawing's texels are written into it.
STAGED_USAGE = ["texture_binding"]
#: An image with its chain: drawn into, then sampled.
CHAINED_USAGE = ["render_attachment", "texture_binding"]
#: The binding the copy into level 0 reads the written image through.
STAGED_BINDING = "staged_image"
#: The bindings the shaders read the images through, each an array of `MOST_IMAGES` textures:
#: the first through a sampler that repeats them, the second through one that clamps.
IMAGES_BINDING = "images"
CLAMPED_IMAGES_BINDING = "clamped_images"
#: How far a texture seen at a grazing angle is filtered along its slope: the most a GPU the
#: runtime draws on takes.
IMAGES_ANISOTROPY = 16
#: The images' samplers: repeating, so an image that repeats filters across its seam, and
#: clamping, trilinear and anisotropic both.
IMAGE_SAMPLERS = {
    IMAGES_BINDING: {"filter": "linear", "mipmap": "linear", "anisotropy": IMAGES_ANISOTROPY, "address": "repeat"},
    CLAMPED_IMAGES_BINDING: {
        "filter": "linear",
        "mipmap": "linear",
        "anisotropy": IMAGES_ANISOTROPY,
        "address": "clamp_to_edge",
    },
}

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


def drawn_without(textures: Any) -> "list[str]":
    """What `textures` is drawn without, each with why: each texture that could not be read, each
    past the first `MOST_IMAGES` its materials and lights read, and the meshes its scene places as
    instances past `MOST_TRIANGLES`."""
    most = _native.DrawingTextures.MOST_IMAGES
    unreadable = [f"the texture it cannot read ({reason}): {texture}" for texture, reason in textures.unreadable_textures]
    past = [
        f"the texture past the first {most} its materials and lights read: {texture}"
        for texture in textures.image_paths[most:]
    ]
    meshes, triangles = textures.left_out_of_instances
    left_out = [
        f"{meshes:,} of the meshes its scene places as instances, which have {triangles:,} triangles: "
        f"it draws up to {_native.DrawingTextures.MOST_TRIANGLES:,} in all"
    ]
    return unreadable + past + (left_out if meshes else [])


def full_mip_chain(width: int, height: int) -> int:
    """How many mip levels an image of `width` x `height` has, halving it down to one texel."""
    return max(width, height).bit_length()


def write_texels_into(
    handle: Any, data: bytes, width: int, rows: int, dtype: Any
) -> None:
    """Write `data`, `rows` rows of `width` four-component texels of `dtype`, into `handle`."""
    handle.lock(read_only=False)
    try:
        handle.as_numpy()[:rows, :width] = numpy.frombuffer(data, dtype=dtype).reshape(
            rows, width, 4
        )
    finally:
        handle.unlock()


class ImageKernels:
    """The kernels that copy a written image into level 0 of its chain, one for each format,
    made once with the node."""

    def __init__(self, gpu: Any) -> None:
        self.copy_into = {
            texture_format: gpu.create_graphics_kernel(
                color_attachment_formats=[texture_format],
                vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
                fragment_source=_COPY_SLANG,
                label=f"scene-render-image-copy-{texture_format}",
            )
            for texture_format in IMAGE_CHANNEL_TYPES
        }


class UploadedImages:
    """Every image the drawings read, by its stage and path, each with its mip chain, and the
    one white texel a drawing of no image binds."""

    def __init__(self, kernels: ImageKernels) -> None:
        self._kernels = kernels
        self._compressed = CompressedImages()
        self._by_path: "dict[tuple[int, str], Any]" = {}
        self._white: Any = None

    def array(self, gpu: Any, textures: Any) -> "list[Any]":
        """The textures a draw binds for `textures`: its images in the order its records name
        them, up to `MOST_IMAGES`, each uploaded where it is new, or one white texel for a drawing
        of none. An image no longer read is let go once every image it reads is uploaded. Raises
        `RuntimeError` when the GPU refuses a texture, holding the images it held before and none
        of those it uploaded for `textures`."""
        # Keyed by the stage too: another stage decodes its files afresh, so the same path may
        # hold other texels there.
        keys = [(textures.stage_number, path) for path in textures.image_paths[: _native.DrawingTextures.MOST_IMAGES]]
        # By its key, so a path the records name twice is uploaded once.
        new = {key: index for index, key in enumerate(keys) if key not in self._by_path}
        uploaded_now: "dict[tuple[int, str], Any]" = {}
        try:
            compressed = self._compressed.blocks_of(gpu, textures, list(new.values()))
            for key, index in new.items():
                uploaded_now[key] = self._upload(gpu, textures, index, compressed.pop(index, None))
        except BaseException:
            # The images held stay held, so the drawing drawn last keeps drawing.
            for held in uploaded_now.values():
                held.close()
            raise
        self._by_path.update(uploaded_now)
        for key in set(self._by_path) - set(keys):
            self._by_path.pop(key).close()
        images = [self._by_path[key] for key in keys]
        return images or [self._the_white_texel(gpu)]

    def _upload(self, gpu: Any, textures: Any, index: int, blocks: "Blocks | None") -> Any:
        """Image `index` of `textures` as a texture with its full chain: of its `blocks`, or where
        it has none, of its texels drawn into level 0, the engine filling the levels below."""
        width, height, texture_format = textures.image(index)
        if blocks is not None:
            return uploaded_compressed(gpu, width, height, full_mip_chain(width, height), blocks)
        texels = textures.image_texels(index)
        if (width, height) == (1, 1):
            # Held as 2x2, so it has a chain of two levels: a texture with a chain stays in the
            # engine, and a node may hold any number of them, not the 16 of one size it may hold
            # of others.
            width, height, texels = 2, 2, texels * 4
        levels = full_mip_chain(width, height)
        chained = gpu.acquire_texture(
            width, height, texture_format, CHAINED_USAGE, mip_level_count=levels
        )
        try:
            staged = gpu.acquire_texture(width, height, texture_format, STAGED_USAGE, stays_in_the_node=True)
            try:
                write_texels_into(staged, texels, width, height, IMAGE_CHANNEL_TYPES[texture_format])
                self._kernels.copy_into[texture_format].draw(
                    bindings={STAGED_BINDING: staged},
                    color_targets=[chained],
                    extent=(width, height),
                    vertex_count=3,
                    color_target_mip_levels=[0],
                )
                if levels > 1:
                    gpu.fill_mip_chain(chained)
            finally:
                staged.close()
        except BaseException:
            chained.close()
            raise
        return chained

    def _the_white_texel(self, gpu: Any) -> Any:
        if self._white is None:
            white = gpu.acquire_texture(1, 1, "rgba8_unorm", STAGED_USAGE, stays_in_the_node=True)
            try:
                write_texels_into(white, bytes([255, 255, 255, 255]), 1, 1, numpy.uint8)
            except BaseException:
                white.close()
                raise
            self._white = white
        return self._white
