# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A texture a Scene Render fills from the CPU without waiting on the frames the GPU still runs:
each fill is written into a host-visible pixel buffer and copied into the texture by the GPU,
behind every frame already submitted that reads it."""

from __future__ import annotations

from typing import Any

import numpy

#: The usage a texture filled this way is acquired with: sampled by the draws, copied into.
COPIED_INTO_AND_SAMPLED_USAGE = ["texture_binding", "copy_dst"]

#: How many pixel buffers a texture is filled through in turn. The write lock orders each
#: write after the GPU's copy out of the pixel buffer; the ring keeps that lock from waiting,
#: since by the time a pixel buffer comes round again the batch that last copied out of it has
#: usually been reported complete.
PIXEL_BUFFERS_FILLED_IN_TURN = 3


class TexelsCopiedInOnTheGpu:
    """The pixel buffers one texture is filled through, each of the texture's width, height and
    format, made again when the texture changes shape."""

    def __init__(self) -> None:
        #: The pixel buffers, in the order they are written in turn.
        self.pixel_buffers: "list[Any]" = []
        self._shape: "tuple[int, int, str] | None" = None
        self._next = 0

    def fill(self, gpu: Any, texture: Any, texels: bytes, dtype: Any) -> None:
        """Have the GPU copy `texels`, every texel of `texture` as four components of `dtype`
        row after row, into `texture` once every frame submitted before it is done reading it.
        The copy is submitted without waiting on the GPU; the write lock on the pixel buffer may
        still wait for the GPU's copy out of it of the fill that last went through it."""
        place = self.write(gpu, texture, texels, dtype)
        with gpu.pass_list() as copy:
            copy.copy(self.pixel_buffers[place], texture)

    def write(self, gpu: Any, texture: Any, texels: bytes, dtype: Any) -> int:
        """Write `texels`, as `fill` takes them, into the next of the pixel buffers, for a frame
        to copy into `texture` itself ahead of its passes. Answers its place among them."""
        place = self._next_place(gpu, texture)
        pixel_buffer = self.pixel_buffers[place]
        pixel_buffer.lock(read_only=False)
        try:
            pixel_buffer.as_numpy()[:, :] = numpy.frombuffer(texels, dtype=dtype).reshape(
                texture.height, texture.width, 4
            )
        finally:
            pixel_buffer.unlock()
        return place

    def _next_place(self, gpu: Any, texture: Any) -> int:
        shape = (texture.width, texture.height, texture.format)
        if shape != self._shape:
            # Made before the ones held are let go, so a refusal leaves them as they were.
            made: "list[Any]" = []
            try:
                for _ in range(PIXEL_BUFFERS_FILLED_IN_TURN):
                    made.append(gpu.acquire_pixel_buffer(*shape))
            except RuntimeError:
                for pixel_buffer in made:
                    pixel_buffer.close()
                raise
            self.close()
            self.pixel_buffers, self._shape = made, shape
        place = self._next % len(self.pixel_buffers)
        self._next += 1
        return place

    def close(self) -> None:
        """Let go of the pixel buffers; the engine frees each once no copy reads it."""
        for pixel_buffer in self.pixel_buffers:
            pixel_buffer.close()
        self.pixel_buffers, self._shape, self._next = [], None, 0
