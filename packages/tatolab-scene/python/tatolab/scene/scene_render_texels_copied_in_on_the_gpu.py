# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A texture a Scene Render fills from the CPU without waiting on the frames the GPU still runs:
each fill is written into a host-visible pixel buffer and copied into the texture by the GPU,
behind every frame already submitted that reads it."""

from __future__ import annotations

from typing import Any, Callable
from weakref import WeakSet

import numpy

#: The usage a texture filled this way is acquired with: sampled by the draws, copied into.
COPIED_INTO_AND_SAMPLED_USAGE = ["texture_binding", "copy_dst"]

#: How many pixel buffers a texture is filled through in turn. The write lock orders each
#: write after the GPU's copy out of the pixel buffer; the ring keeps that lock from waiting,
#: since by the time a pixel buffer comes round again the batch that last copied out of it has
#: usually been reported complete. A node may hold only so many pixel buffers of one shape, and the
#: textures of a small scene share one, so a texture takes one until it is filled a second time.
PIXEL_BUFFERS_FILLED_IN_TURN = 3


class CopiesSubmittedTogether:
    """The copies into textures one frame reads, handed to the GPU in one submission ahead of it."""

    def __init__(self) -> None:
        self._waiting: "list[tuple[Any, Any, Callable[[], None]]]" = []

    def add(self, source: Any, texture: Any, never_copied: "Callable[[], None]") -> None:
        """Copy `source` into `texture` with the next submission, after those added before it, in
        place of one added before into the same texture; `never_copied` is called should it not
        reach the GPU."""
        self._waiting = [each for each in self._waiting if each[1] is not texture]
        self._waiting.append((source, texture, never_copied))

    def let_go_of(self, texture: Any) -> None:
        """Copy nothing into or out of `texture`, which is about to be closed."""
        gone = [each for each in self._waiting if texture is each[0] or texture is each[1]]
        self._waiting = [each for each in self._waiting if each not in gone]
        for _, _, never_copied in gone:
            never_copied()

    def submit(self, gpu: Any) -> None:
        """Submit every copy added since the last submission, without waiting on the GPU."""
        waiting, self._waiting = self._waiting, []
        if not waiting:
            return
        try:
            with gpu.pass_list() as copies:
                for source, texture, _ in waiting:
                    copies.copy(source, texture)
        except BaseException:
            for _, _, never_copied in waiting:
                never_copied()
            raise


class TexelsCopiedInOnTheGpu:
    """The pixel buffers one texture is filled through, each of the texture's width, height and
    format, made again when the texture changes shape: one, and the rest of the
    `PIXEL_BUFFERS_FILLED_IN_TURN` once it is filled again, as many of them as the engine gives. A
    texture refused its first takes over one that another texture holds past its own first."""

    _every_one: "WeakSet[TexelsCopiedInOnTheGpu]" = WeakSet()

    def __init__(self) -> None:
        self._every_one.add(self)
        self._pixel_buffers: "list[Any]" = []
        self._shape: "tuple[int, int, str] | None" = None
        self._next = 0
        self._asked_for_the_rest = False

    def fill(
        self,
        gpu: Any,
        texture: Any,
        texels: bytes,
        dtype: Any,
        together: "tuple[CopiesSubmittedTogether, Callable[[], None]] | None" = None,
    ) -> None:
        """Have the GPU copy `texels`, every texel of `texture` as four components of `dtype`
        row after row, into `texture` once every frame submitted before it is done reading it.
        The copy is submitted without waiting on the GPU; the write lock on the pixel buffer may
        still wait for the GPU's copy out of it of the fill that last went through it. `together`
        names the copies to submit it with, rather than at once, and what to call should it not
        reach the GPU."""
        pixel_buffer = self._next_pixel_buffer(gpu, texture)
        pixel_buffer.lock(read_only=False)
        try:
            pixel_buffer.as_numpy()[:, :] = numpy.frombuffer(texels, dtype=dtype).reshape(
                texture.height, texture.width, 4
            )
        finally:
            pixel_buffer.unlock()
        if together is not None:
            copies, never_copied = together
            copies.add(pixel_buffer, texture, never_copied)
            return
        with gpu.pass_list() as copy:
            copy.copy(pixel_buffer, texture)

    def _next_pixel_buffer(self, gpu: Any, texture: Any) -> Any:
        shape = (texture.width, texture.height, texture.format)
        if shape != self._shape:
            # Made before the ones held are let go, so a refusal leaves them as they were.
            made = self._first_pixel_buffer(gpu, shape)
            self.close()
            self._pixel_buffers, self._shape = [made], shape
        elif not self._asked_for_the_rest:
            # Asked for once: with fewer, a fill may wait for the GPU's copy of one before.
            self._asked_for_the_rest = True
            try:
                while len(self._pixel_buffers) < PIXEL_BUFFERS_FILLED_IN_TURN:
                    self._pixel_buffers.append(gpu.acquire_pixel_buffer(*shape))
            except RuntimeError:
                pass
        pixel_buffer = self._pixel_buffers[self._next % len(self._pixel_buffers)]
        self._next += 1
        return pixel_buffer

    def _first_pixel_buffer(self, gpu: Any, shape: "tuple[int, int, str]") -> Any:
        try:
            return gpu.acquire_pixel_buffer(*shape)
        except RuntimeError:
            for each in list(self._every_one):
                spare = each._hand_over_one(shape)
                if spare is not None:
                    return spare
            raise

    def _hand_over_one(self, shape: "tuple[int, int, str]") -> "Any | None":
        """The pixel buffer filled longest ago, no longer held here, where these are of `shape` and
        another is held; the last filled may still wait to be submitted."""
        if shape != self._shape or len(self._pixel_buffers) < 2:
            return None
        turn = self._next % len(self._pixel_buffers)
        # What is left is in the order it comes round in.
        handed_over, *self._pixel_buffers = self._pixel_buffers[turn:] + self._pixel_buffers[:turn]
        self._next = 0
        return handed_over

    def close(self) -> None:
        """Let go of the pixel buffers; the engine frees each once no copy reads it."""
        for pixel_buffer in self._pixel_buffers:
            pixel_buffer.close()
        self._pixel_buffers, self._shape, self._next = [], None, 0
        self._asked_for_the_rest = False
