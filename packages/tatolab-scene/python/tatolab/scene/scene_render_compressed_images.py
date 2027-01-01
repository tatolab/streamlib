# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The eight-bit images a Scene Render reads, kept on the graphics card in BC7 blocks: a quarter of
the memory their texels take, and as quick to sample.

An image is compressed over every core of the machine the first time it is seen, and read from disk
after. A float image, a small one and every image on a card that does not sample BC7 are uploaded as
their texels.
"""

from __future__ import annotations

from pathlib import Path
from typing import Any

import numpy

from . import _native
from .scene_render_texels_copied_in_on_the_gpu import COPIED_INTO_AND_SAMPLED_USAGE

#: The texture format an image's blocks are sampled as.
COMPRESSED_FORMAT = "bc7_unorm"
#: The pixel format whose pixel is as large as a block, which the blocks are copied in as.
ONE_BLOCK_A_PIXEL_FORMAT = "rgba32_float"
#: The folder images compressed before are read from.
KEPT_IN = Path.home() / ".cache" / "tatolab" / "compressed-textures"

#: An image's blocks as `_native.compressed_images` hands them over: how many across, how many rows
#: of them, and their bytes.
Blocks = tuple[int, int, bytes]


class CompressedImages:
    """Compresses the images of drawings for the card the node draws on, where it samples BC7."""

    def __init__(self) -> None:
        # Whether the card samples BC7, known once the first image is uploaded.
        self._samples_bc7: "bool | None" = None

    def blocks_of(self, gpu: Any, textures: Any, indices: "list[int]") -> dict[int, Blocks]:
        """The blocks of each of the images `indices` name of `textures` that is uploaded
        compressed, by its index. Raises `RuntimeError` when the GPU has no memory to ask it in."""
        if not indices or not self._the_card_samples_bc7(gpu):
            return {}
        compressed = _native.compressed_images(textures, indices, KEPT_IN)
        return {index: blocks for index, blocks in zip(indices, compressed) if blocks is not None}

    def _the_card_samples_bc7(self, gpu: Any) -> bool:
        if self._samples_bc7 is None:
            try:
                gpu.acquire_texture(4, 4, COMPRESSED_FORMAT, COPIED_INTO_AND_SAMPLED_USAGE, mip_level_count=3).close()
                self._samples_bc7 = True
            except RuntimeError as refusal:
                # Any other, such as of a card whose memory is full, says nothing of the format.
                if COMPRESSED_FORMAT not in str(refusal):
                    raise
                self._samples_bc7 = False
        return self._samples_bc7


def uploaded_compressed(gpu: Any, width: int, height: int, mip_level_count: int, blocks: Blocks) -> Any:
    """The texture of `width` x `height` holding `blocks`, those of each of its `mip_level_count`
    levels after the level before's. Raises `RuntimeError` when the GPU refuses it."""
    blocks_across, rows_of_blocks, data = blocks
    image = gpu.acquire_texture(
        width, height, COMPRESSED_FORMAT, COPIED_INTO_AND_SAMPLED_USAGE, mip_level_count=mip_level_count
    )
    try:
        staged = gpu.acquire_pixel_buffer(blocks_across, rows_of_blocks, ONE_BLOCK_A_PIXEL_FORMAT)
        try:
            staged.lock(read_only=False)
            try:
                # As whole numbers, which no copy of theirs rounds: a block read as floats may hold
                # NaNs of any kind.
                written = staged.as_numpy().view(numpy.uint32)
                written[:] = numpy.frombuffer(data, dtype=numpy.uint32).reshape(written.shape)
            finally:
                staged.unlock()
            with gpu.pass_list() as copies:
                copies.copy(staged, image)
        finally:
            staged.close()
    except BaseException:
        image.close()
        raise
    return image
