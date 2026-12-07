# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The order a drawing's see-through meshes are drawn in for one view: farthest first, so each
is laid over what stands behind it."""

from typing import Any

import numpy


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


def corners_in_order(corner_count: int, see_through_order: "list[tuple[int, int]]") -> bytes:
    """The index buffer that draws `corner_count` corners: every corner before the first
    see-through mesh in the order it is laid out, then the see-through meshes' corners in
    `see_through_order`, as `see_through_farthest_first` hands it back."""
    indices = numpy.arange(corner_count, dtype="<u4")
    if see_through_order:
        first = min(start for start, _ in see_through_order)
        indices[first:first + sum(count for _, count in see_through_order)] = numpy.concatenate(
            [numpy.arange(start, start + count, dtype="<u4") for start, count in see_through_order]
        )
    return indices.tobytes()
