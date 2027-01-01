# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The copies of each instanced object a Scene Render draws, such as an Instances node's: where
each copy is, its size and its color, as per-instance rows of a vertex buffer every draw of the
scene binds, and the draw that draws every copy of an object at once in each pass that draws the
scene.

An instanced object's meshes are laid out with the scene's, together, and every draw of the scene
leaves them out. Each pass that draws the scene draws them again for each object, its corners
alone, once for each of its copies, each instance reading its own row. A copy that moves, or a
count that changes, writes the rows again and nothing else.

The rows, `INSTANCE_INPUT` as the vertex stage reads them:

- first `MOST_SHADOW_TILES` rows an instance drawing the scene reads, at the origin, at size 1,
  white, each naming its own index as the shadow atlas's tile it draws into, so the shadow pass's
  instances draw the scene into each tile in turn;
- then each object's copies, one row each.

The shadow pass draws every copy into each tile, reading its row from a texture instead, as
`scene_render_copies_shadows` says, so a copy that moves writes one row however many tiles there are.
"""

from __future__ import annotations

import itertools
from typing import Any, NamedTuple, Sequence

import numpy

from tatolab.sdk import log

from .scene_render_frame_program import Counts
from .scene_render_frame_passes import FramePass
from .scene_render_opened_stage import PrimOfANode
from .scene_render_lights_casting_shadows import MOST_SHADOW_TILES
from .scene_render_see_through import VertexOfEachCorner, indices_of
from .scene_state import NUMBERS_PER_COPY, AddedObject, ObjectCopies

#: The floats of each instance's row: where its copy is and its tile, its size and which copy it
#: is plus one, and its color and a number unused; then where the frame before had the copy and
#: its size there, each with a number unused.
FLOATS_PER_ROW = 20
#: Of those, the ones that say what this frame draws.
FLOATS_DRAWN_PER_ROW = 12

#: How the vertex stage reads each instance's row, at locations 7 to 9.
INSTANCE_INPUT = {
    "stride": 4 * FLOATS_PER_ROW,
    "attributes": [
        {"location": 7, "format": "rgba32_float", "offset": 0},
        {"location": 8, "format": "rgba32_float", "offset": 16},
        {"location": 9, "format": "rgba32_float", "offset": 32},
    ],
    "input_rate": "instance",
}
#: How the depth and normals pass's vertex stage, which measures the motion, reads the rest of the
#: row, at locations 10 and 11.
WHERE_THE_FRAME_BEFORE_HAD_EACH_COPY = [
    {"location": 10, "format": "rgba32_float", "offset": 48},
    {"location": 11, "format": "rgba32_float", "offset": 64},
]


#: The lowest and the highest corner of a box.
Box = tuple[tuple[float, ...], tuple[float, ...]]
#: What `box_of_each_copy` lays out for no copy.
NO_BOXES = numpy.zeros((0, 2, 3))


class CopiesOfAnObject(NamedTuple):
    """How many copies an instanced object has, and where their instances' rows start."""

    copies: int
    first_instance: int


class CopiesOfTheCorners(NamedTuple):
    """An instanced object's corners, the copies of it drawn, and where the copies' index buffer
    draws the corners from."""

    first_corner: int
    corner_count: int
    copies: CopiesOfAnObject
    first_index: int


#: The most draws of one graphics kernel one batch holds, as the engine counts them.
DRAWS_OF_ONE_KERNEL_IN_A_BATCH = 16
#: The most instanced objects a Scene Render draws: the depth pass draws the scene at most twice a
#: frame, each time once and then each object's copies, through one kernel.
MOST_INSTANCED_OBJECTS = DRAWS_OF_ONE_KERNEL_IN_A_BATCH // 2 - 1

#: The draw arguments a draw of copies leaves out: it draws its object's corners through the copies'
#: index buffer, not the scene's.
INDEXED = ("index_buffer", "index_type", "index_count", "first_index", "index_ranges", "first_range", "range_count")


def rows_of(
    tile: "numpy.ndarray",
    at: "numpy.ndarray",
    size: "numpy.ndarray",
    number: "numpy.ndarray",
    color: "numpy.ndarray",
    placed_before: "numpy.ndarray | None" = None,
) -> "numpy.ndarray":
    """Instance rows, as `INSTANCE_INPUT` reads them, of copies `at` places, `size` sizes and
    `color` colors, drawn into shadow atlas tile `tile`, each copy `number` (0 for an instance
    drawing the scene). `placed_before` holds where the frame before had each and its size there,
    six numbers apiece, `None` for where they are now."""
    rows = numpy.zeros((len(tile), FLOATS_PER_ROW), dtype="<f4")
    rows[:, 0:3], rows[:, 3] = at, tile
    rows[:, 4:7], rows[:, 7] = size, number
    rows[:, 8:11] = color
    rows[:, 12:15], rows[:, 16:19] = (at, size) if placed_before is None else (placed_before[:, 0:3], placed_before[:, 3:6])
    return rows


def placed_the_frame_before(values: "numpy.ndarray", left: int, copies_before: "ObjectCopies | None") -> "numpy.ndarray":
    """Where the frame before, which drew an object's copies as `copies_before`, had each copy of
    `values` and its size there, `left` copies having left before the first of them; a copy it did
    not draw is where it is now."""
    placed = values[:, 0:6].copy()
    if copies_before is not None:
        left_since = left - copies_before.left
        before = numpy.frombuffer(copies_before.numbers, dtype="<f4").reshape(-1, NUMBERS_PER_COPY)
        if left_since >= 0:
            before = before[left_since:]
            both = min(len(before), len(placed))
            placed[:both] = before[:both, 0:6]
    return placed


def instance_rows(
    copies_of_each: "Sequence[ObjectCopies]", copies_before: "Sequence[ObjectCopies | None]" = ()
) -> "tuple[bytes, list[int]]":
    """The instances buffer's rows for the objects whose copies are `copies_of_each`, and where
    each object's rows start. `copies_before` holds each object's copies as the frame before drew
    them, `None` for one it did not draw, and nothing where no motion is measured."""
    scene = numpy.arange(MOST_SHADOW_TILES)
    ones = numpy.ones((MOST_SHADOW_TILES, 3))
    parts = [rows_of(scene, numpy.zeros((MOST_SHADOW_TILES, 3)), ones, numpy.zeros(MOST_SHADOW_TILES), ones)]
    first_rows: "list[int]" = []
    row = MOST_SHADOW_TILES
    for index, copies in enumerate(copies_of_each):
        count = copies.count
        values = numpy.frombuffer(copies.numbers, dtype="<f4").reshape(count, NUMBERS_PER_COPY)
        before = copies_before[index] if index < len(copies_before) else None
        parts.append(
            rows_of(
                numpy.zeros(count), values[:, 0:3], values[:, 3:6], numpy.arange(1, count + 1), values[:, 6:9],
                placed_the_frame_before(values, copies_of_each[index].left, before),
            )
        )
        first_rows.append(row)
        row += count
    return numpy.concatenate(parts).tobytes(), first_rows


def box_of_each_copy(copies: ObjectCopies, box: "Box") -> "numpy.ndarray":
    """The lowest and the highest corner of the box each of `copies` fills, a row of two corners each,
    of an object whose meshes fill `box` where it stands."""
    values = numpy.frombuffer(copies.numbers, dtype="<f4").reshape(-1, NUMBERS_PER_COPY).astype(numpy.float64)
    # A size below zero turns the object over.
    corners = [values[:, 0:3] + values[:, 3:6] * numpy.asarray(corner) for corner in box]
    return numpy.stack([numpy.minimum(*corners), numpy.maximum(*corners)], axis=1)


def box_of_the_copies(box_of_each: "numpy.ndarray") -> Box:
    """The box copies fill together, each filling its row of `box_of_each`."""
    lowest, highest = box_of_each[:, 0].min(axis=0), box_of_each[:, 1].max(axis=0)
    return tuple(lowest.tolist()), tuple(highest.tolist())


def box_around(boxes: "Sequence[Box]") -> "Box | None":
    """The box around every one of `boxes`, `None` for none."""
    if not boxes:
        return None
    lowest, highest = numpy.array(boxes).transpose(1, 0, 2)
    return tuple(lowest.min(axis=0).tolist()), tuple(highest.max(axis=0).tolist())


def as_drawn(rows: bytes) -> bytes:
    """What of the instances buffer's `rows` says what a frame draws."""
    return numpy.frombuffer(rows, dtype="<f4").reshape(-1, FLOATS_PER_ROW)[:, :FLOATS_DRAWN_PER_ROW].tobytes()


class CopyPicked(NamedTuple):
    """A copy a pick in the editor view landed on: its object's name, and its number among all the
    object ever had, which stays its own as older copies leave."""

    name: str
    number: int


class CopiesDrawn:
    """The copies a Scene Render draws each instanced object of its drawing with: the newest the
    scene placed, as rows of a vertex buffer written only when they change, and the draws of them
    each pass adds to its draw of the scene."""

    def __init__(self) -> None:
        self._buffer: Any = None
        # The corners of each drawn object one after another, each as the vertex it shares, and what
        # was written there last: the objects' runs of corners and how often the vertices had changed.
        self._index_buffer: Any = None
        self._indices_written: "tuple[list[tuple[int, int]], int] | None" = None
        self._vertex_of = VertexOfEachCorner()
        self._written: "bytes | None" = None
        # What of the rows written says what a frame draws, without where the frame before had it.
        self._written_as_drawn: "bytes | None" = None
        # Each object's copies as this frame draws them, and as the last frame drawn did.
        self._placed_now: "dict[str, ObjectCopies]" = {}
        self._placed_before: "dict[str, ObjectCopies]" = {}
        #: Each drawn object's corners and its copies, in the drawing's order.
        self.each_object: "list[CopiesOfTheCorners]" = []
        #: How many copies each drawn object has and where their rows start, by the object's place
        #: among the drawing's instanced ones, for the passes drawing its surfaces.
        self.of_each_object: "dict[int, CopiesOfAnObject]" = {}
        #: The box every copy drawn stands in, which the scene's own bounds leave out; `None` while
        #: none is drawn.
        self.box: "Box | None" = None
        #: The box each copy drawn fills, as `box_of_each_copy` lays them out; another array only once
        #: a copy moved, came or left.
        self.box_of_each = NO_BOXES
        # The box each object's meshes fill, of the drawing they were read from, and the box of its
        # copies, by the copies it was found for.
        self._object_boxes: "tuple[Any, list[Box | None]]" = (None, [])
        self._boxes: "dict[str, tuple[ObjectCopies, Box, numpy.ndarray, Box]]" = {}
        # Whether it warned of a scene with more instanced objects than it draws, once for good.
        self._warned_past_the_most = False

    def take_up(
        self, gpu: Any, textures: Any, added: "Sequence[AddedObject]", copies: "Sequence[ObjectCopies]"
    ) -> bool:
        """Place the copies of each instanced object `textures` lays out, as `copies` names them
        by the object of `added` they are of; an object no copies name has none. Whether what the
        copies draw changed, which a pass drawn only after a change, such as their shadows, draws
        again for. Raises `RuntimeError` when the GPU refuses the buffer, keeping the copies placed
        before."""
        names = [object_.name for object_ in added if object_.instanced and object_.part is None]
        by_name = {each.name: each for each in copies}
        laid_out: "list[tuple[int, int, ObjectCopies]]" = []
        places: "list[int]" = []
        for index, (_, first_corner, corner_count) in enumerate(textures.instanced):
            each = by_name.get(names[index]) if index < len(names) else None
            if each is not None and each.count and corner_count:
                laid_out.append((first_corner, corner_count, each))
                places.append(index)
        if len(laid_out) > MOST_INSTANCED_OBJECTS:
            if not self._warned_past_the_most:
                self._warned_past_the_most = True
                log.warning(
                    f"Scene Render draws the copies of the first {MOST_INSTANCED_OBJECTS} instanced objects "
                    f"of its scene, not all {len(laid_out)}"
                )
            laid_out = laid_out[:MOST_INSTANCED_OBJECTS]
        runs = [(first_corner, corner_count) for first_corner, corner_count, _ in laid_out]
        # Ahead of the rows, so a refusal leaves the rows written as the copies placed before.
        indices_changed = self._write_the_indices(gpu, textures, runs)
        rows, first_rows = instance_rows(
            [each for *_, each in laid_out],
            [self._placed_before.get(each.name) for *_, each in laid_out],
        )
        self._placed_now = {each.name: each for *_, each in laid_out}
        held = self._buffer
        if held is None or held.byte_size < len(rows):
            # Room for twice what is needed, so a count that climbs frame by frame is not made
            # anew each frame; made before the one held is let go, so a refusal keeps it.
            made = gpu.create_geometry_buffer(rows, ["vertex"], 2 * len(rows))
            self._buffer, self._written = made, rows
            changed = True
        elif rows != self._written:
            held.write(rows)
            self._written = rows
            changed = as_drawn(rows) != self._written_as_drawn
        else:
            changed = False
        if changed:
            self._written_as_drawn = as_drawn(rows)
        first_indices = itertools.accumulate((corner_count for _, corner_count in runs), initial=0)
        self.each_object = [
            CopiesOfTheCorners(first_corner, corner_count, CopiesOfAnObject(each.count, first), first_index)
            for (first_corner, corner_count, each), first, first_index in zip(laid_out, first_rows, first_indices)
        ]
        self.of_each_object = {place: each.copies for place, each in zip(places, self.each_object)}
        self._find_the_box(textures, [(place, each) for place, (*_, each) in zip(places, laid_out)])
        return changed or indices_changed

    def _write_the_indices(self, gpu: Any, textures: Any, runs: "list[tuple[int, int]]") -> bool:
        """Have the index buffer draw the corners `runs` of `textures` one run after another, each as
        the vertex it shares, and whether it was written: only when either changed."""
        if not runs:
            return False
        self._vertex_of.take_up(textures)
        written = (runs, self._vertex_of.changes)
        if written == self._indices_written:
            return False
        indices, held = indices_of(runs, self._vertex_of.vertices), self._index_buffer
        # Not known until the write lands, so one that fails is written again.
        self._indices_written = None
        if held is None or held.byte_size < len(indices):
            self._index_buffer = gpu.create_geometry_buffer(indices, ["index"])
        else:
            held.write(indices)
        self._indices_written = written
        return True

    def drawn_with(self, each: CopiesOfTheCorners) -> "dict[str, Any]":
        """The arguments drawing the corners of `each`, one of `each_object`."""
        return {"index_buffer": self._index_buffer, "first_index": each.first_index, "index_count": each.corner_count}

    def _find_the_box(self, textures: Any, drawn: "list[tuple[int, ObjectCopies]]") -> None:
        """Find the box the copies `drawn` stand in, each beside its object's place among those
        `textures` lays out, again only for those that changed."""
        if drawn and self._object_boxes[0] is not textures:
            self._object_boxes = (textures, textures.instanced_boxes)
        boxes: "dict[str, tuple[ObjectCopies, Box, numpy.ndarray, Box]]" = {}
        for place, copies in drawn:
            of_the_object = self._object_boxes[1][place]
            if of_the_object is None:
                continue
            held = self._boxes.get(copies.name)
            if held is None or held[0] is not copies or held[1] != of_the_object:
                of_each = box_of_each_copy(copies, of_the_object)
                held = (copies, of_the_object, of_each, box_of_the_copies(of_each))
            boxes[copies.name] = held
        held_before, self._boxes = list(self._boxes.values()), boxes
        if [id(held) for held in boxes.values()] != [id(held) for held in held_before]:
            self.box_of_each = numpy.concatenate([NO_BOXES, *(of_each for _, _, of_each, _ in boxes.values())])
        self.box = box_around([box for *_, box in boxes.values()])

    def drawn(self) -> None:
        """The copies placed last were drawn: the next frame's motion is measured from them."""
        self._placed_before = self._placed_now

    @property
    def instances_buffer(self) -> Any:
        """The vertex buffer of the instances' rows, which every draw of the scene binds after its
        corners'."""
        return self._buffer

    @property
    def rows_as_drawn(self) -> "numpy.ndarray":
        """What of each copy's row says what a frame draws, object after object."""
        written = numpy.frombuffer(self._written or b"", dtype="<f4").reshape(-1, FLOATS_PER_ROW)
        return written[MOST_SHADOW_TILES:, :FLOATS_DRAWN_PER_ROW]

    def with_the_copies(self, drawn: FramePass) -> "list[FramePass]":
        """`drawn`, a pass drawing the scene, then a draw through its kernel of each instanced
        object's copies over what it drew; `drawn` alone while no object has a copy."""
        arguments = {name: value for name, value in drawn.arguments.items() if name not in INDEXED}
        # Each target is kept as the draw of the scene left it: a target a draw does not keep is
        # cleared before it.
        depth = arguments.get("depth_target")
        kept = [*arguments.get("color_targets", []), *([depth] if depth is not None else [])]
        return [
            drawn,
            *(
                # Timed with the pass it adds to.
                FramePass(
                    drawn.name,
                    drawn.kernel,
                    {
                        **arguments,
                        **self.drawn_with(each),
                        # How many copies there are, and where their rows start, change from
                        # frame to frame without another draw.
                        "draw_counts": Counts(
                            {"instance_count": each.copies.copies, "first_instance": each.copies.first_instance}
                        ),
                        "keep": kept,
                    },
                    drawn.enabled_by,
                )
                for each in self.each_object
            ),
        ]

    @property
    def counts(self) -> "list[int]":
        """How many copies each drawn object has, in the drawing's order."""
        return [each.copies.copies for each in self.each_object]

    def copy_picked(self, nodes: "Sequence[PrimOfANode]", path: "str | None", copy: "int | None") -> "CopyPicked | None":
        """The copy at place `copy` this frame of the object `nodes` says the prim at `path` is of;
        `None` where it is of none, or where the object has no copy there."""
        if path is None or copy is None:
            return None
        for prim in nodes:
            if prim["is_its"] == "copies" and (path == prim["path"] or path.startswith(f"{prim['path']}/")):
                placed = self._placed_now.get(prim["node"])
                if placed is None or not 0 <= copy < placed.count:
                    return None
                return CopyPicked(placed.name, placed.left + copy)
        return None

    def report_of(self, picked: CopyPicked) -> "dict[str, Any]":
        """What the editor view reports of `picked` as this frame draws it: `copy`, its place among
        its object's copies, from 0, with where it is, its size along each axis and the text over
        it; `copy` alone, `None`, once it has left."""
        placed = self._placed_now.get(picked.name)
        copy = -1 if placed is None else picked.number - placed.left
        if placed is None or not 0 <= copy < placed.count:
            return {"copy": None}
        numbers = numpy.frombuffer(placed.numbers, dtype="<f4", count=6, offset=4 * NUMBERS_PER_COPY * copy).tolist()
        return {
            "copy": copy,
            "copy_position": numbers[:3],
            "copy_size": numbers[3:],
            "copy_label": placed.labels[copy] if copy < len(placed.labels) else "",
        }


def mesh_and_copy_drawn_at(picked: Any, at: Any) -> "tuple[int, int | None]":
    """The index of the mesh the pick pass drew into `picked` at the pixel `at`, -1 where it drew
    none and -1 less the number of the outline it drew instead, and which copy of an instanced
    object it is, from 0; `None` where it is none."""
    column = min(max(int(at.x), 0), picked.width - 1)
    row = min(max(int(at.y), 0), picked.height - 1)
    picked.lock(read_only=True)
    try:
        # The mesh drawn there plus one, then the copy of it plus one.
        drawn, copy = (float(number) for number in picked.as_numpy()[row, column][:2])
    finally:
        picked.unlock()
    return round(drawn) - 1, (round(copy) - 1 if copy >= 1.0 else None)
