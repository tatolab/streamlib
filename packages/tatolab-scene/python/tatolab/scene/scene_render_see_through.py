# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The order a drawing's see-through meshes are drawn in for one view: farthest first, so each
is laid over what stands behind it; and the index buffers drawing corners in an order, as runs of
`(first corner, corner count)`, of which only what another order changes is written again."""

from dataclasses import dataclass, field
from typing import Any, Callable, Iterable

import numpy

#: The bytes of one index: a uint32.
INDEX_BYTES = 4


def see_through_farthest_first(see_through: "list[Any]", view: Any) -> "list[tuple[int, int]]":
    """Each see-through mesh of `see_through`, as `DrawingTextures.see_through` names them, as
    its first corner and corner count, farthest from the eye of `view`, as
    `DrawingTextures.view` hands it back, along the view's axis first."""
    _clip_columns, eye, forward, _near, _far, _orthographic = view
    if not see_through:
        return []
    middles = numpy.array([middle for _first, _count, middle in see_through], dtype=float)
    ahead = (middles - numpy.asarray(eye, dtype=float)) @ numpy.asarray(forward, dtype=float)
    # Sorted stably, so meshes as far as each other keep the order the stage lays them out in.
    return [see_through[at][:2] for at in numpy.argsort(-ahead, kind="stable").tolist()]


@dataclass
class LaidOverTurn:
    """One turn of what is laid over a drawing's opaque surfaces, farthest first: the camera
    cards the color pass draws, as the `(first index, index count)` holding
    them in the index buffer `corners_in_order` is drawn by, or `None` for none, then the first
    corner of each see-through surface's mesh laid over them."""

    color: "tuple[int, int] | None"
    surfaces: "list[int]" = field(default_factory=list)


def laid_over_in_turn(
    see_through_order: "list[tuple[int, int]]", is_a_surface: "Callable[[int], bool]"
) -> "list[LaidOverTurn]":
    """The turns that lay every mesh of `see_through_order` over what stands behind it, in that
    order, `is_a_surface` telling by its first corner a surface's mesh from a
    camera card, which the color pass draws: always at least one."""
    turns = [LaidOverTurn(None)]
    at = min((start for start, _ in see_through_order), default=0)
    for start, count in see_through_order:
        if is_a_surface(start):
            turns[-1].surfaces.append(start)
        elif turns[-1].surfaces:
            turns.append(LaidOverTurn((at, count)))
        else:
            first = at if turns[-1].color is None else turns[-1].color[0]
            turns[-1].color = (first, at + count - first)
        at += count
    return turns


def in_at_most(turns: "list[LaidOverTurn]", most: int) -> "list[LaidOverTurn]":
    """`turns` in `most` turns at most: the nearest as they are, and the farthest of them one
    turn, whose color pass draws all of theirs ahead of their surfaces. What it draws
    spans the surfaces' own corners between them, which the color pass drops."""
    if len(turns) <= most:
        return turns
    kept = len(turns) - most + 1
    farthest = turns[:kept]
    drawn = [turn.color for turn in farthest if turn.color is not None]
    first, (last, count) = drawn[0][0], drawn[-1]
    return [
        LaidOverTurn((first, last + count - first), [start for turn in farthest for start in turn.surfaces]),
        *turns[kept:],
    ]


def corners_in_order(corner_count: int, see_through_order: "list[tuple[int, int]]") -> "list[tuple[int, int]]":
    """The runs that draw `corner_count` corners: every corner before the first see-through mesh
    in the order it is laid out, then the see-through meshes' corners in `see_through_order`, as
    `see_through_farthest_first` hands it back, then every corner after them."""
    if not see_through_order:
        return [(0, corner_count)]
    first = min(start for start, _ in see_through_order)
    end = first + sum(count for _, count in see_through_order)
    return joined_runs([(0, first), *see_through_order, (end, corner_count - end)])


def joined_runs(runs: "Iterable[tuple[int, int]]") -> "list[tuple[int, int]]":
    """`runs` with each that goes on from the one before it joined to it, and the empty left out."""
    joined: "list[tuple[int, int]]" = []
    for start, count in runs:
        if joined and sum(joined[-1]) == start:
            joined[-1] = (joined[-1][0], joined[-1][1] + count)
        elif count > 0:
            joined.append((start, count))
    return joined


class VertexOfEachCorner:
    """The vertex each corner of a drawing is drawn as, which corners that hold the same share, so
    the vertex stage places the point of a smooth mesh once for the triangles meeting there."""

    def __init__(self) -> None:
        #: By the corner's index: each its own until a drawing is taken up.
        self.vertices = numpy.zeros(0, dtype="<u4")
        #: How often they changed.
        self.changes = 0
        self._of: "int | None" = None

    def take_up(self, textures: Any) -> bool:
        """Hold those of `textures`, a `DrawingTextures`, and whether they are others than before."""
        if self._of == textures.vertices_generation:
            return False
        shared = numpy.frombuffer(textures.vertex_of_each_corner, dtype="<u4")
        # An empty scene draws three corners of its own.
        vertices = shared if len(shared) else numpy.arange(3, dtype="<u4")
        self._of = textures.vertices_generation
        if numpy.array_equal(vertices, self.vertices):
            return False
        self.vertices = vertices
        self.changes += 1
        return True


def indices_of(runs: "list[tuple[int, int]]", vertices: "numpy.ndarray") -> bytes:
    """The index buffer drawing the corners of each of `runs` in order, each as the vertex
    `vertices` holds for it."""
    starts, counts = numpy.array(runs, dtype=numpy.int64).reshape(-1, 2).T
    drawn_before = numpy.cumsum(counts) - counts
    return vertices[numpy.repeat(starts - drawn_before, counts) + numpy.arange(counts.sum())].tobytes()


def what_changed(
    held: "list[tuple[int, int]]", runs: "list[tuple[int, int]]"
) -> "tuple[int, list[tuple[int, int]]]":
    """Where in an index buffer that draws `held` the indices of `runs` first differ, and the runs
    to write from there for it to draw `runs`, none where it does; each as `joined_runs` hands
    them back."""
    corner_count = sum(count for _, count in runs)
    alike_ahead = 0
    for before, now in zip(held, runs):
        if before[0] == now[0]:
            alike_ahead += min(before[1], now[1])
        if before != now:
            break
    alike_behind = 0
    # What lies behind stays in place only in a buffer of as many corners.
    if corner_count == sum(count for _, count in held):
        for before, now in zip(reversed(held), reversed(runs)):
            if sum(before) == sum(now):
                alike_behind += min(before[1], now[1])
            if before != now:
                break
    changed, at = [], 0
    for start, count in runs:
        first = max(alike_ahead - at, 0)
        end = min(corner_count - alike_behind - at, count)
        if end > first:
            changed.append((start + first, end - first))
        at += count
    return alike_ahead, changed


class IndicesHeld:
    """The index buffer a view's draws read their corners from, `None` until it holds any."""

    def __init__(self) -> None:
        self.buffer: Any = None
        # The vertices it draws, and the runs of corners it holds, none where they are not known.
        self._vertices: Any = None
        self._runs: "list[tuple[int, int]]" = []

    def hold(self, gpu: Any, corners: "list[tuple[int, int]]", vertices: Any) -> Any:
        """The index buffer drawing each `(first corner, corner count)` of `corners`, each as the vertex
        `vertices` holds for it, in order from its start: the one held, only what differs written, since a
        scene has millions of corners, or, where they do not fit, one twice as large as they need, made once."""
        held, runs = self.buffer, joined_runs(corners)
        if self._vertices is not vertices:
            self._vertices, self._runs = vertices, []
        byte_size = sum(count for _, count in runs) * INDEX_BYTES
        if not runs:
            return held
        if held is None or held.byte_size < byte_size:
            held = gpu.create_geometry_buffer(indices_of(runs, vertices).ljust(2 * byte_size, b"\0"), ["index"])
            self.buffer = held
        else:
            at, changed = what_changed(self._runs, runs)
            if changed:
                # Not known until the write lands, so one that fails is written again.
                self._runs = []
                held.write(indices_of(changed, vertices), offset=at * INDEX_BYTES)
        self._runs = runs
        return held
