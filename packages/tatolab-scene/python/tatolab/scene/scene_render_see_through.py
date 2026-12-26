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
    eye, forward = numpy.asarray(eye, dtype=float), numpy.asarray(forward, dtype=float)

    def ahead(mesh: Any) -> float:
        return float(numpy.dot(numpy.asarray(mesh[2], dtype=float) - eye, forward))

    # Sorted stably, so meshes as far as each other keep the order the stage lays them out in.
    return [(first, count) for first, count, _ in sorted(see_through, key=ahead, reverse=True)]


@dataclass
class LaidOverTurn:
    """One turn of what is laid over a drawing's opaque surfaces, farthest first: the see-through
    meshes and camera cards the color pass draws, as the `(first index, index count)` holding
    them in the index buffer `corners_in_order` is drawn by, or `None` for none, then the first
    corner of each Preview Surface's mesh the MaterialX passes lay over them."""

    color: "tuple[int, int] | None"
    preview_surfaces: "list[int]" = field(default_factory=list)


def laid_over_in_turn(
    see_through_order: "list[tuple[int, int]]", is_a_preview_surface: "Callable[[int], bool]"
) -> "list[LaidOverTurn]":
    """The turns that lay every mesh of `see_through_order` over what stands behind it, in that
    order, `is_a_preview_surface` telling by its first corner a mesh the MaterialX passes draw
    from one the color pass does: always at least one."""
    turns = [LaidOverTurn(None)]
    at = min((start for start, _ in see_through_order), default=0)
    for start, count in see_through_order:
        if is_a_preview_surface(start):
            turns[-1].preview_surfaces.append(start)
        elif turns[-1].preview_surfaces:
            turns.append(LaidOverTurn((at, count)))
        else:
            first = at if turns[-1].color is None else turns[-1].color[0]
            turns[-1].color = (first, at + count - first)
        at += count
    return turns


def in_at_most(turns: "list[LaidOverTurn]", most: int) -> "list[LaidOverTurn]":
    """`turns` in `most` turns at most: the farthest as they are, and the nearest of them one
    turn, whose color pass draws all of theirs ahead of their Preview Surfaces. What it draws
    spans the Preview Surfaces' own corners between them, which the color pass drops."""
    if len(turns) <= most:
        return turns
    nearest = turns[most - 1 :]
    drawn = [turn.color for turn in nearest if turn.color is not None]
    first, (last, count) = drawn[0][0], drawn[-1]
    return [
        *turns[: most - 1],
        LaidOverTurn((first, last + count - first), [start for turn in nearest for start in turn.preview_surfaces]),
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
