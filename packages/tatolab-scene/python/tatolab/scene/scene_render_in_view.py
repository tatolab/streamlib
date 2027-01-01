# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The meshes of a drawing a view may see, and the ranges of an index buffer that draw them alone.

A mesh whose box lies wholly outside what the view sees is left out of the view's draws. A mesh a
skin or blend shapes move has its box anew for each pose. One whose shader may place it outside its
box, as a live card's does, is always drawn. What casts a
shadow, or is copied, is not told by the view, so those draws take no ranges.

Writing the ranges costs a moving camera more than the few meshes just beside the picture cost to
draw, so those are drawn too, and the ranges are written again only once a mesh not among them
comes into view, or much less is left to draw. Where surfaces hide each other, the ranges hold the
nearest first, so the GPU drops most of what lies behind before shading it. See-through meshes are all drawn, as those are
ordered anew for nearly every view, and a range of each would then be written with them."""

from __future__ import annotations

from typing import Any

import numpy

from .scene_render_see_through import VertexOfEachCorner

#: How `DrawingTextures.meshes_shown` says where a draw of the scene shows a mesh.
_SHOWN_IN_ITS_BOX, _SHOWN_NOWHERE = 0, 2

#: How much wider than the picture a mesh is looked for, as a share of it: the anti-aliasing shifts
#: the picture by less than a pixel.
_WIDER_THAN_THE_PICTURE = 1.0 / 32.0

#: How much wider than the picture the meshes are that are drawn once the ranges are written: several
#: frames of a camera that turns.
_WIDER_ONCE_WRITTEN = 1.0 / 4.0

#: The share of the indices last written that may turn out not to be looked at before they are left out.
_LEFT_OUT_FROM = 1.0 / 8.0

#: How many steps meshes are ordered by for each doubling of their distance: those of one step stay in
#: the order they are laid out, whose neighbors the GPU is handed as one draw.
_STEPS_A_DOUBLING = 3

#: The bytes a range takes: its first index and how many, each a `uint32`.
_RANGE_BYTES = 8


class MeshesShown:
    """Where each mesh of a drawing stands, read once from it."""

    def __init__(self) -> None:
        self._of: Any = None
        #: The first corner of each mesh, in the order they are laid out.
        self.first_corners = numpy.zeros(0, dtype=numpy.int64)
        #: Where a draw of the scene shows each, and the middle and half the widths of the box it does in.
        self.shown = numpy.zeros(0, dtype=numpy.uint8)
        self.middles = self.halves = numpy.zeros((0, 3))
        #: The vertex each of their corners is drawn as.
        self.vertex_of = VertexOfEachCorner()
        #: The number of the pose a skin or blend shapes hold each in, another for another pose.
        self.poses = numpy.zeros(0, dtype=numpy.uint64)
        # The clip columns last looked through, and what they see and what a little beside it.
        self._seen: "tuple[Any, tuple[numpy.ndarray, numpy.ndarray]] | None" = None

    def take_up(self, textures: Any) -> None:
        """Hold the meshes of `textures`, a `DrawingTextures`."""
        if self._of is textures:
            return
        self.vertex_of.take_up(textures)
        first_corners, shown, boxes, poses = textures.meshes_shown
        corners = numpy.frombuffer(first_corners, dtype="<u4").astype(numpy.int64)
        if not numpy.array_equal(corners, self.first_corners):
            self.first_corners = corners
        self.shown = numpy.frombuffer(shown, dtype=numpy.uint8)
        placed = numpy.frombuffer(boxes, dtype="<f8").reshape(-1, 6)
        self.middles, self.halves = placed[:, :3], placed[:, 3:]
        self.poses = numpy.frombuffer(poses, dtype="<u8")
        self._of, self._seen = textures, None

    def seen_through(self, view: Any) -> "tuple[numpy.ndarray, numpy.ndarray]":
        """Whether `view`, as `DrawingTextures.view` hands it back, may see each mesh, and whether it
        may once it has moved a little; after each, whether it draws the corners of none, which it
        always does."""
        clip_columns = view[0]
        if self._seen is None or self._seen[0] != clip_columns:
            self._seen = (clip_columns, self._through(numpy.asarray(clip_columns, dtype=float).reshape(4, 4)))
        return self._seen[1]

    def _through(self, clip_columns: "numpy.ndarray") -> "tuple[numpy.ndarray, numpy.ndarray]":
        across, down, along, far = clip_columns
        # Each plane bounding what is seen, a point on its inner side where the plane times it is
        # not negative: the picture's edges, then nearest and farthest.
        planes = numpy.array([far + across, far - across, far + down, far - down, along, far - along])
        reaches = self.reach(planes)
        # An edge moves out by a share of how far in front of the eye the box reaches.
        in_front = numpy.maximum(self.reach(far[None]), 0.0)
        edges = numpy.array([1.0, 1.0, 1.0, 1.0, 0.0, 0.0])
        seen, beside = (
            self.drawn_where((reaches + wider * in_front * edges < 0.0).any(axis=1))
            for wider in (_WIDER_THAN_THE_PICTURE, _WIDER_ONCE_WRITTEN)
        )
        return seen, beside

    def nearest_first(self, eye: Any) -> "numpy.ndarray":
        """How many steps from `eye` the farthest corner of the box of each mesh is at most, which
        orders what hides the most behind it first: the near end of a long wall says little of the rest
        of it. After every mesh shown in its box are those shown elsewhere, and the corners of none."""
        steps = numpy.full(len(self.middles) + 1, numpy.inf)
        farthest = numpy.linalg.norm(self.middles - numpy.asarray(eye, dtype=float), axis=1) + numpy.linalg.norm(self.halves, axis=1)
        in_its_box = (self.shown == _SHOWN_IN_ITS_BOX) & numpy.isfinite(farthest)
        steps[:-1][in_its_box] = numpy.floor(numpy.log2(numpy.maximum(farthest[in_its_box], 1e-6)) * _STEPS_A_DOUBLING)
        return steps

    def reach(self, planes: "numpy.ndarray", which: Any = slice(None)) -> "numpy.ndarray":
        """How far to the inner side of each of `planes` the box of each mesh reaches, or of those
        `which` picks."""
        return self.middles[which] @ planes[:, :3].T + planes[:, 3] + self.halves[which] @ numpy.abs(planes[:, :3]).T

    def drawn_where(self, outside: "numpy.ndarray", which: Any = slice(None)) -> "numpy.ndarray":
        """Whether each mesh, or each `which` picks, is drawn where its box lies wholly `outside` what
        is seen, a row for each, and after them whether the corners of none are, which always are."""
        # A box that is no number is taken as seen.
        shown = self.shown[which].reshape(-1, *[1] * (outside.ndim - 1))
        drawn = numpy.ones((len(shown) + 1, *outside.shape[1:]), dtype=bool)
        drawn[:-1] = (shown != _SHOWN_NOWHERE) & ~((shown == _SHOWN_IN_ITS_BOX) & outside)
        return drawn


class RangesInView:
    """The ranges of one index buffer that draw what a view may see of its meshes: one range for each
    mesh, or part of one, that follows the last in the buffer, holding no index while the view does
    not see it. So which ranges a draw reads stays while the camera moves, and what they hold alone
    is written."""

    def __init__(self, nearest_first: bool = False) -> None:
        # Whether the ranges up to the run a view orders itself hold the nearest meshes first, which a
        # draw of the whole index buffer alone may then name.
        self._nearest_first = nearest_first
        #: The buffer holding the ranges, `None` until any are written.
        self.buffer: Any = None
        # Which meshes the ranges the buffer holds draw, how many indices, and the order it holds the
        # ranges in, or `None` for a buffer that holds none of these ranges.
        self._written: "tuple[numpy.ndarray, int, Any] | None" = None
        # The corners the index buffer holds, and the meshes' first corners, the ranges are laid out
        # from, then each range's mesh, first index and count.
        self._laid_out_from: "tuple[Any, list[tuple[int, int]], tuple[int, int] | None] | None" = None
        self._meshes = self._first_indices = self._counts = numpy.zeros(0, dtype=numpy.int64)
        # What `which_ranges` answered of them.
        self._which: "dict[tuple[int, int], dict[str, int]]" = {}

    def take_up(
        self,
        gpu: Any,
        meshes: MeshesShown,
        runs: "list[tuple[int, int]]",
        view: Any,
        whole: "tuple[int, int] | None" = None,
    ) -> None:
        """Have the ranges draw at least what `view` may see of `meshes`, from an index buffer drawing each
        `(first corner, corner count)` of `runs` in order, and always all of the run `whole`, whose
        corners the buffer may hold in another order."""
        held, laid_out_from = self._laid_out_from, (meshes.first_corners, runs, whole)
        if held is None or held[0] is not meshes.first_corners or held[1:] != laid_out_from[1:]:
            self._lay_out(*laid_out_from)
            self._laid_out_from = laid_out_from
            self._written = None
        if not len(self._meshes):
            return
        seen, beside = (each[self._meshes] for each in meshes.seen_through(view))
        drawn = int(self._counts @ beside)
        if self._written is not None:
            held_ranges, held_indices, _ = self._written
            if not (seen & ~held_ranges).any() and drawn >= held_indices * (1.0 - _LEFT_OUT_FROM):
                return
        order: Any = slice(None)
        if self._nearest_first:
            steps = meshes.nearest_first(view[1])[self._meshes]
            ordered_by_the_view = numpy.searchsorted(self._first_indices, self._index_of_the_run(whole, runs))
            steps[ordered_by_the_view:] = numpy.inf
            order = numpy.argsort(steps, kind="stable")
        ranges = numpy.empty((len(self._meshes), 2), dtype="<u4")
        ranges[:, 0] = self._first_indices
        ranges[:, 1] = self._counts * beside
        written = ranges[order].tobytes()
        # Not known until the write lands, so one that fails is written again.
        self._written = None
        if self.buffer is None or self.buffer.byte_size < len(written):
            self.buffer = gpu.create_geometry_buffer(written.ljust(2 * len(written), b"\0"), ["index"])
        else:
            self.buffer.write(written)
        self._written = (beside, drawn, order)

    @staticmethod
    def _index_of_the_run(whole: "tuple[int, int] | None", runs: "list[tuple[int, int]]") -> int:
        """Where in the index buffer drawing `runs` the one of them `whole` starts, or where it ends
        without one."""
        before = runs[: runs.index(whole)] if whole is not None and whole in runs else runs
        return sum(count for _, count in before)

    def which_ranges(self, first_index: int, index_count: int) -> "dict[str, int]":
        """Which of the ranges draw the `index_count` indices from `first_index`, which begin and end
        with a mesh, as `draw` and a frame's draw counts take them."""
        which = self._which.get((first_index, index_count))
        if which is None:
            first, end = numpy.searchsorted(self._first_indices, [first_index, first_index + index_count]).tolist()
            which = self._which[first_index, index_count] = {"first_range": first, "range_count": end - first}
        return which

    def drawn_from(self, first_index: int, index_count: int) -> "dict[str, Any]":
        """What a draw of the `index_count` indices from `first_index` takes to draw only those in
        view."""
        return {"index_ranges": self.buffer, **self.which_ranges(first_index, index_count)}

    def draws_and_indices(self, first_range: int, range_count: int) -> "tuple[int, int]":
        """How many draws the engine makes of `range_count` of the ranges from `first_range` as last
        written, one for those that follow each other in the index buffer, and of how many indices."""
        if self._written is None:
            return 0, 0
        which = slice(first_range, first_range + range_count)
        drawn, _, order = self._written
        counts = (self._counts * drawn)[order][which]
        firsts, counts = self._first_indices[order][which][counts > 0], counts[counts > 0]
        if not len(counts):
            return 0, 0
        return 1 + int(numpy.count_nonzero(firsts[1:] != (firsts + counts)[:-1])), int(counts.sum())

    def _lay_out(
        self, first_corners: "numpy.ndarray", runs: "list[tuple[int, int]]", whole: "tuple[int, int] | None"
    ) -> None:
        starts, counts = numpy.array(runs, dtype=numpy.int64).reshape(-1, 2).T
        first_indices = numpy.cumsum(counts) - counts
        # The meshes each run draws of, from the one its first corner is in.
        first_mesh = numpy.maximum(numpy.searchsorted(first_corners, starts, side="right") - 1, 0)
        end_mesh = numpy.maximum(numpy.searchsorted(first_corners, starts + counts), first_mesh + 1)
        if whole in runs:
            # As the corners of no mesh are, which are always drawn.
            first_mesh[runs.index(whole)] = len(first_corners)
            end_mesh[runs.index(whole)] = len(first_corners) + 1
        drawn = end_mesh - first_mesh
        run = numpy.repeat(numpy.arange(len(drawn)), drawn)
        self._meshes = numpy.arange(drawn.sum()) - numpy.repeat(numpy.cumsum(drawn) - drawn, drawn) + first_mesh[run]
        bounds = numpy.append(first_corners, numpy.iinfo(numpy.int64).max)
        of_no_mesh = self._meshes == len(first_corners)
        begins = numpy.where(of_no_mesh, starts[run], numpy.maximum(bounds[self._meshes], starts[run]))
        ends = numpy.minimum(bounds[numpy.minimum(self._meshes + 1, len(first_corners))], (starts + counts)[run])
        self._first_indices = first_indices[run] + begins - starts[run]
        self._counts, self._which = ends - begins, {}
