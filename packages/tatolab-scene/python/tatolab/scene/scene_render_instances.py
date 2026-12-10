# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The copies of each instanced object a Scene Render draws, such as an Instances node's: where
each copy is, its size and its colour, in a storage buffer the vertex stage reads, and the draw that
draws every copy of an object at once in each pass that draws the scene.

An instanced object's meshes are laid out with the scene's, together, and every draw of the
scene leaves them out. Each pass that draws the scene draws them again for each object, its
corners alone, once for each of its copies, starting at `FIRST_COPY_INSTANCE`, so a copy that
moves, or a count that changes, rewrites the buffer and nothing else: written through its host
mapping, with no staging copy.
"""

from __future__ import annotations

import struct
from typing import Any, Sequence

import numpy

from tatolab.stream import log

from .scene_render_frame_passes import FramePass
from .scene_render_shaders import FIRST_COPY_INSTANCE, INSTANCES_BINDING
from .scene_state import NUMBERS_PER_COPY, AddedObject, ObjectCopies

#: The elements each copy takes: where it is, its size along each axis, and its colour, each in
#: an element's first three numbers.
ELEMENTS_PER_COPY = 3
assert ELEMENTS_PER_COPY * 3 == NUMBERS_PER_COPY

#: The most draws of one graphics kernel one batch holds, as the engine counts them.
DRAWS_OF_ONE_KERNEL_IN_A_BATCH = 8
#: The most instanced objects a Scene Render draws: each pass that draws the scene draws it once,
#: then each object's copies, through the same kernel.
MOST_INSTANCED_OBJECTS = DRAWS_OF_ONE_KERNEL_IN_A_BATCH - 1

#: The draw arguments a draw of copies leaves out: it draws its object's corners in their own
#: order, not through the scene's index buffer.
_INDEXED = ("index_buffer", "index_type", "index_count")


def copies_texels(counts_and_numbers: "Sequence[tuple[int, bytes]]") -> bytes:
    """The four-float elements of the instances buffer, as bytes, for the objects whose copies are
    `counts_and_numbers`, each its count and its copies' `NUMBERS_PER_COPY` floats apiece, in the
    order the drawing names the objects: an element for each object, where its copies' elements
    start and how many there are, then each copy's three elements."""
    first = len(counts_and_numbers)
    headers: "list[float]" = []
    rows: "list[numpy.ndarray]" = []
    for count, numbers in counts_and_numbers:
        headers += [float(first), float(count), 0.0, 0.0]
        values = numpy.frombuffer(numbers, dtype="<f4").reshape(count, ELEMENTS_PER_COPY, 3)
        texels = numpy.zeros((count, ELEMENTS_PER_COPY, 4), dtype="<f4")
        texels[:, :, :3] = values
        rows.append(texels.reshape(-1))
        first += count * ELEMENTS_PER_COPY
    return struct.pack(f"<{len(headers)}f", *headers) + b"".join(row.tobytes() for row in rows)


class CopiesDrawn:
    """The copies a Scene Render draws each instanced object of its drawing with: the newest the
    scene placed, in a buffer written only when they change, and the draws of them each pass
    adds to its draw of the scene."""

    def __init__(self) -> None:
        self._buffer: Any = None
        self._capacity = 0
        self._written: "bytes | None" = None
        # Each drawn object's corners and how many copies it has, in the drawing's order.
        self._drawn: "list[tuple[int, int, int]]" = []
        # Whether it warned of a scene with more instanced objects than it draws, once for good.
        self._warned_past_the_most = False

    def take_up(self, gpu: Any, textures: Any, added: "Sequence[AddedObject]", copies: "Sequence[ObjectCopies]") -> bool:
        """Place the copies of each instanced object `textures` lays out, as `copies` names them
        by the object of `added` they are of; an object no copies name has none. Whether the
        buffer was written, which a pass drawn only after a change, such as the shadows, draws
        again for. Raises `RuntimeError` when the GPU refuses the buffer, keeping the copies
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
            if not self._warned_past_the_most:
                self._warned_past_the_most = True
                log.warning(
                    f"Scene Render draws the copies of the first {MOST_INSTANCED_OBJECTS} instanced objects "
                    f"of its scene, not all {len(drawn)}"
                )
            drawn = drawn[:MOST_INSTANCED_OBJECTS]
        texels = copies_texels(placed)
        elements = max(1, len(texels) // 16)
        held = self._buffer
        if held is None or self._capacity < elements:
            # Grown to twice what is needed, so a count that climbs frame by frame is not
            # acquired anew each frame.
            capacity = max(64, 2 * elements)
            held = gpu.acquire_storage_buffer([capacity, 4], "float32")
            if self._buffer is not None:
                self._buffer.close()
            self._buffer, self._capacity, self._written = held, capacity, None
        written = False
        if texels != self._written:
            # The batch that read the copies before has run: a frame's draws are waited on.
            held.lock(read_only=False)
            try:
                held.as_numpy().reshape(-1)[: len(texels) // 4] = numpy.frombuffer(texels, dtype="<f4")
            finally:
                held.unlock()
            written = True
            self._written = texels
        self._drawn = drawn
        return written

    def binding(self) -> "dict[str, Any]":
        """The vertex stage's binding of the copies, as every draw of the scene binds it."""
        return {INSTANCES_BINDING: self._buffer}

    def with_the_copies(self, drawn: FramePass, tiles: int = 1) -> "list[FramePass]":
        """`drawn`, a pass drawing the scene, then a draw through its kernel of each instanced
        object's copies, `tiles` times each for a pass whose instances draw into a shadow
        atlas's tiles; `drawn` alone while no object has a copy."""
        arguments = {name: value for name, value in drawn.arguments.items() if name not in _INDEXED}
        # Each target is kept as the draw of the scene left it: a target a draw does not keep is
        # cleared before it.
        kept = [*arguments.get("color_targets", []), *([arguments["depth_target"]] if arguments.get("depth_target") is not None else [])]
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
                        "keep": kept,
                    },
                )
                for first_corner, corner_count, count in self._drawn
            ),
        ]

    @property
    def counts(self) -> "list[int]":
        """How many copies each drawn object has, in the drawing's order."""
        return [count for _, _, count in self._drawn]
