# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The meshes of a drawing a view may see, and the ranges of an index buffer that draw them alone.

A mesh whose box lies wholly outside what the view sees is left out of the view's draws. One whose
shader may place it outside its box, as a skin or a live card does, is always drawn. What casts a
shadow, or is copied, is not told by the view, so those draws take no ranges."""

from __future__ import annotations

from typing import Any

import numpy

#: How `DrawingTextures.meshes_shown` says where a draw of the scene shows a mesh.
_SHOWN_IN_ITS_BOX, _SHOWN_NOWHERE = 0, 2

#: How much wider than the picture a mesh is looked for, as a share of it: the anti-aliasing shifts
#: the picture by less than a pixel.
_WIDER_THAN_THE_PICTURE = 1.0 / 32.0

#: The bytes a range takes: its first index and how many, each a `uint32`.
_RANGE_BYTES = 8


class MeshesShown:
    """Where each mesh of a drawing stands, read once from it."""

    def __init__(self) -> None:
        self._of: Any = None
        #: The first corner of each mesh, in the order they are laid out.
        self.first_corners = numpy.zeros(0, dtype=numpy.int64)
        self._shown = numpy.zeros(0, dtype=numpy.uint8)
        self._middles = self._halves = numpy.zeros((0, 3))
        # The clip columns last looked through, and what they see.
        self._seen: "tuple[Any, numpy.ndarray] | None" = None

    def take_up(self, textures: Any) -> None:
        """Hold the meshes of `textures`, a `DrawingTextures`."""
        if self._of is textures:
            return
        first_corners, shown, boxes = textures.meshes_shown
        corners = numpy.frombuffer(first_corners, dtype="<u4").astype(numpy.int64)
        if not numpy.array_equal(corners, self.first_corners):
            self.first_corners = corners
        self._shown = numpy.frombuffer(shown, dtype=numpy.uint8)
        placed = numpy.frombuffer(boxes, dtype="<f8").reshape(-1, 6)
        self._middles, self._halves = placed[:, :3], placed[:, 3:]
        self._of, self._seen = textures, None

    def seen_through(self, view: Any) -> "numpy.ndarray":
        """Whether `view`, as `DrawingTextures.view` hands it back, may see each mesh, and after
        them whether it draws the corners of none, which it always does."""
        clip_columns = view[0]
        if self._seen is None or self._seen[0] != clip_columns:
            self._seen = (clip_columns, self._through(numpy.asarray(clip_columns, dtype=float).reshape(4, 4)))
        return self._seen[1]

    def _through(self, clip_columns: "numpy.ndarray") -> "numpy.ndarray":
        across, down, along, far = clip_columns
        wide = far * (1.0 + _WIDER_THAN_THE_PICTURE)
        # Each plane bounding what is seen, a point on its inner side where the plane times it is
        # not negative: the picture's edges, then nearest and farthest.
        planes = numpy.array([wide + across, wide - across, wide + down, wide - down, along, far - along])
        reaches = self._middles @ planes[:, :3].T + planes[:, 3] + self._halves @ numpy.abs(planes[:, :3]).T
        # A box that is no number is taken as seen.
        outside = (reaches < 0.0).any(axis=1)
        seen = numpy.ones(len(self._shown) + 1, dtype=bool)
        seen[:-1] = (self._shown != _SHOWN_NOWHERE) & ~((self._shown == _SHOWN_IN_ITS_BOX) & outside)
        return seen


class RangesInView:
    """The ranges of one index buffer that draw what a view may see of its meshes: one range for each
    mesh, or part of one, that follows the last in the buffer, holding no index while the view does
    not see it. So which ranges a draw reads stays while the camera moves, and what they hold alone
    is written."""

    def __init__(self) -> None:
        self._buffer: Any = None
        self._written = b""
        # The corners the index buffer holds, and the meshes' first corners, the ranges are laid out
        # from, then each range's mesh, first index and count.
        self._laid_out_from: "tuple[Any, list[tuple[int, int]]] | None" = None
        self._meshes = self._first_indices = self._counts = numpy.zeros(0, dtype=numpy.int64)

    def take_up(self, gpu: Any, meshes: MeshesShown, runs: "list[tuple[int, int]]", view: Any) -> None:
        """Have the ranges draw what `view` may see of `meshes`, from an index buffer drawing each
        `(first corner, corner count)` of `runs` in order."""
        held = self._laid_out_from
        if held is None or held[0] is not meshes.first_corners or (held[1] is not runs and held[1] != runs):
            self._lay_out(meshes.first_corners, runs)
            self._laid_out_from = (meshes.first_corners, runs)
        ranges = numpy.empty((len(self._meshes), 2), dtype="<u4")
        ranges[:, 0] = self._first_indices
        ranges[:, 1] = self._counts * meshes.seen_through(view)[self._meshes]
        written = ranges.tobytes()
        if not written or written == self._written:
            return
        # Not known until the write lands, so one that fails is written again.
        self._written = b""
        if self._buffer is None or self._buffer.byte_size < len(written):
            self._buffer = gpu.create_geometry_buffer(written.ljust(2 * len(written), b"\0"), ["index"])
        else:
            self._buffer.write(written)
        self._written = written

    def which_ranges(self, first_index: int, index_count: int) -> "dict[str, int]":
        """Which of the ranges draw the `index_count` indices from `first_index`, which begin and end
        with a mesh, as `draw` and a frame's draw counts take them."""
        first, end = numpy.searchsorted(self._first_indices, [first_index, first_index + index_count]).tolist()
        return {"first_range": first, "range_count": end - first}

    def drawn_from(self, first_index: int, index_count: int) -> "dict[str, Any]":
        """What a draw of the `index_count` indices from `first_index` takes to draw only those in
        view."""
        return {"index_ranges": self._buffer, **self.which_ranges(first_index, index_count)}

    def _lay_out(self, first_corners: "numpy.ndarray", runs: "list[tuple[int, int]]") -> None:
        starts, counts = numpy.array(runs, dtype=numpy.int64).reshape(-1, 2).T
        first_indices = numpy.cumsum(counts) - counts
        # The meshes each run draws of, from the one its first corner is in.
        first_mesh = numpy.maximum(numpy.searchsorted(first_corners, starts, side="right") - 1, 0)
        end_mesh = numpy.maximum(numpy.searchsorted(first_corners, starts + counts), first_mesh + 1)
        drawn = end_mesh - first_mesh
        run = numpy.repeat(numpy.arange(len(drawn)), drawn)
        self._meshes = numpy.arange(drawn.sum()) - numpy.repeat(numpy.cumsum(drawn) - drawn, drawn) + first_mesh[run]
        # A drawing of no mesh draws corners of none.
        bounds = numpy.append(first_corners, numpy.iinfo(numpy.int64).max)
        begins = numpy.maximum(bounds[self._meshes], starts[run]) if len(first_corners) else starts[run]
        ends = numpy.minimum(bounds[numpy.minimum(self._meshes + 1, len(first_corners))], (starts + counts)[run])
        self._first_indices = first_indices[run] + begins - starts[run]
        self._counts = ends - begins
