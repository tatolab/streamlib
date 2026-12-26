# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The order a drawing's see-through meshes are drawn in for one view: farthest first, so each
is laid over what stands behind it; and the index buffers drawing corners in an order, as runs of
`(first corner, corner count)`, of which only what another order changes is written again."""

from typing import Any, Iterable

import numpy

#: The bytes of one index: a uint32.
INDEX_BYTES = 4


def see_through_farthest_first(see_through: "list[Any]", view: Any) -> "list[tuple[int, int]]":
    """Each see-through mesh of `see_through`, as `DrawingTextures.see_through` names them, as
    its first corner and corner count, farthest from the eye of `view`, as
    `DrawingTextures.view` hands it back, along the view's axis first."""
    _clip_columns, eye, forward, _near, _far, _orthographic = view
    eye, forward = numpy.asarray(eye, dtype=float), numpy.asarray(forward, dtype=float)

    def ahead(mesh: Any) -> float:
        return float(numpy.dot(numpy.asarray(mesh[2], dtype=float) - eye, forward))

    # Sorted stably, so meshes as far as each other keep the order the stage lays them out in.
    return [(first, count) for first, count, _ in sorted(see_through, key=ahead, reverse=True)]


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


def indices_of(runs: "list[tuple[int, int]]") -> bytes:
    """The index buffer drawing each of `runs` in order."""
    return numpy.concatenate([numpy.arange(start, start + count, dtype="<u4") for start, count in runs]).tobytes()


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
