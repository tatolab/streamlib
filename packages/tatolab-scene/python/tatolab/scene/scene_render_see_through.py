# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The order a drawing's see-through meshes are drawn in for one view: farthest first, so each
is laid over what stands behind it."""

from typing import Any

import numpy


def corners_back_to_front(corner_count: int, see_through: "list[Any]", view: Any) -> bytes:
    """The index buffer that draws `corner_count` corners for `view`, as
    `DrawingTextures.view` hands it back: every corner before the first see-through mesh in the
    order it is laid out, then each see-through mesh of `see_through`, as
    `DrawingTextures.see_through` names them, farthest from the eye along the view's axis
    first."""
    indices = numpy.arange(corner_count, dtype="<u4")
    if not see_through:
        return indices.tobytes()
    _clip_columns, eye, forward, _near, _far, _orthographic = view
    eye, forward = numpy.asarray(eye, dtype=float), numpy.asarray(forward, dtype=float)

    def ahead(mesh: Any) -> float:
        return float(numpy.dot(numpy.asarray(mesh[2], dtype=float) - eye, forward))

    first = see_through[0][0]
    # Sorted stably, so meshes as far as each other keep the order the stage lays them out in.
    ordered = sorted(see_through, key=ahead, reverse=True)
    indices[first:] = numpy.concatenate(
        [numpy.arange(start, start + count, dtype="<u4") for start, count, _ in ordered]
    )
    return indices.tobytes()
