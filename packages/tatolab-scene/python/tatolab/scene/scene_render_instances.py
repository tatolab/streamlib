# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The copies of each instanced object a Scene Render draws, such as an Instances node's: where
each copy is, its size and its colour, in a texture the vertex stage reads, and the draw that
draws every copy of an object at once in each pass that draws the scene.

An instanced object's meshes are laid out with the scene's, together, and every draw of the
scene leaves them out. Each pass that draws the scene draws them again for each object, its
corners alone, once for each of its copies, starting at `FIRST_COPY_INSTANCE`, so a copy that
moves, or a count that changes, rewrites the texture and nothing else.
"""

from __future__ import annotations

import struct
from typing import Any, Sequence

import numpy

from tatolab.stream import log

from . import _native
from .scene_render_frame_passes import FramePass
from .scene_render_images import write_texels_into
from .scene_render_shaders import FIRST_COPY_INSTANCE, INSTANCES_BINDING
from .scene_state import NUMBERS_PER_COPY, AddedObject, Copies

#: The texture the copies are written into: four floats a texel.
INSTANCES_TEXTURE_FORMAT = "rgba32_float"
SAMPLED_USAGE = ["texture_binding"]

#: The texels each copy takes: where it is, its size along each axis, and its colour, each in a
#: texel's first three numbers.
TEXELS_PER_COPY = 3
assert TEXELS_PER_COPY * 3 == NUMBERS_PER_COPY

#: The most draws of one graphics kernel one batch holds, as the engine counts them.
DRAWS_OF_ONE_KERNEL_IN_A_BATCH = 8
#: The most instanced objects a Scene Render draws: each pass that draws the scene draws it once,
#: then each object's copies, through the same kernel.
MOST_INSTANCED_OBJECTS = DRAWS_OF_ONE_KERNEL_IN_A_BATCH - 1

#: The draw arguments a draw of copies leaves out: it draws its object's corners in their own
#: order, not through the scene's index buffer.
_INDEXED = ("index_buffer", "index_type", "index_count")


def copies_texels(counts_and_numbers: "Sequence[tuple[int, bytes]]") -> bytes:
    """The texels of the instances texture for the objects whose copies are `counts_and_numbers`,
    each its count and its copies' `NUMBERS_PER_COPY` floats apiece, in the order the drawing
    names the objects: a texel for each object, where its copies' texels start and how many
    there are, then each copy's three texels."""
    first = len(counts_and_numbers)
    headers: "list[float]" = []
    rows: "list[numpy.ndarray]" = []
    for count, numbers in counts_and_numbers:
        headers += [float(first), float(count), 0.0, 0.0]
        values = numpy.frombuffer(numbers, dtype="<f4").reshape(count, TEXELS_PER_COPY, 3)
        texels = numpy.zeros((count, TEXELS_PER_COPY, 4), dtype="<f4")
        texels[:, :, :3] = values
        rows.append(texels.reshape(-1))
        first += count * TEXELS_PER_COPY
    return struct.pack(f"<{len(headers)}f", *headers) + b"".join(row.tobytes() for row in rows)


class InstancedCopies:
    """The copies a Scene Render draws each instanced object of its drawing with: the newest the
    scene placed, in a texture written only when they change, and the draws of them each pass
    adds to its draw of the scene."""

    def __init__(self) -> None:
        self._texture: Any = None
        self._written: "bytes | None" = None
        # Each drawn object's corners and how many copies it has, in the drawing's order.
        self._drawn: "list[tuple[int, int, int]]" = []
        self._warned: "set[str]" = set()

    def take_up(self, gpu: Any, textures: Any, added: "Sequence[AddedObject]", copies: "Sequence[Copies]") -> bool:
        """Place the copies of each instanced object `textures` lays out, as `copies` names them
        by the object of `added` they are of; an object no copies name has none. Whether the
        texture was written, which a pass drawn only after a change, such as the shadows, draws
        again for. Raises `RuntimeError` when the GPU refuses the texture, keeping the copies
        placed before."""
        names = [object_.name for object_ in added if object_.instanced and object_.part is None]
        laid_out = list(textures.instanced)
        by_name = {each.name: each for each in copies}
        placed: "list[tuple[int, bytes]]" = []
        drawn: "list[tuple[int, int, int]]" = []
        for index, (_, first_corner, corner_count) in enumerate(laid_out):
            each = by_name.get(names[index]) if index < len(names) else None
            count = each.count if each is not None else 0
            placed.append((count, each.numbers if each is not None else b""))
            if count and corner_count:
                drawn.append((first_corner, corner_count, count))
        if len(drawn) > MOST_INSTANCED_OBJECTS:
            warning = (
                f"Scene Render draws the copies of the first {MOST_INSTANCED_OBJECTS} instanced objects "
                f"of its scene, not all {len(drawn)}"
            )
            if warning not in self._warned:
                self._warned.add(warning)
                log.warning(warning)
            drawn = drawn[:MOST_INSTANCED_OBJECTS]
        texels = copies_texels(placed)
        width = _native.DrawingTextures.DATA_TEXTURE_WIDTH
        rows = max(1, -(-len(texels) // (16 * width)))
        written = False
        held = self._texture
        if held is None or held.height != rows:
            held = gpu.acquire_texture(width, rows, INSTANCES_TEXTURE_FORMAT, SAMPLED_USAGE)
            if self._texture is not None:
                self._texture.close()
            self._texture, self._written = held, None
        if texels != self._written:
            write_texels_into(held, texels.ljust(rows * width * 16, b"\0"), width, rows, numpy.float32)
            written = True
            self._written = texels
        self._drawn = drawn
        return written

    def binding(self) -> "dict[str, Any]":
        """The vertex stage's binding of the copies, as every draw of the scene binds it."""
        return {INSTANCES_BINDING: self._texture}

    def with_the_copies(self, drawn: FramePass, tiles: int = 1) -> "list[FramePass]":
        """`drawn`, a pass drawing the scene, then a draw through its kernel of each instanced
        object's copies, `tiles` times each for a pass whose instances draw into a shadow
        atlas's tiles; `drawn` alone while no object has a copy."""
        arguments = {name: value for name, value in drawn.arguments.items() if name not in _INDEXED}
        return [
            drawn,
            *(
                FramePass(
                    "instances",
                    drawn.kernel,
                    {
                        **arguments,
                        "first_vertex": first_corner,
                        "vertex_count": corner_count,
                        "instance_count": count * tiles,
                        "first_instance": FIRST_COPY_INSTANCE,
                    },
                )
                for first_corner, corner_count, count in self._drawn
            ),
        ]

    @property
    def counts(self) -> "list[int]":
        """How many copies each drawn object has, in the drawing's order."""
        return [count for _, _, count in self._drawn]
