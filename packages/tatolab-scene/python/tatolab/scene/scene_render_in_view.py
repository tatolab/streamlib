# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The meshes of a drawing a view may see, and the ranges of an index buffer that draw them alone.

A mesh whose box lies wholly outside what the view sees is left out of the view's draws. A mesh a
skin or blend shapes move has its box anew for each pose. One whose shader may place it outside its
box, as a live card's does, is always drawn. What casts a
shadow, or is copied, is not told by the view, so those draws take no ranges.

A mesh of many triangles is laid out again in fewer, and each view draws the simplest that lies no
farther off the mesh than a pixel is wide where it stands. Every draw of one view's picture takes the
same one, so what the color pass draws lies at the depth the depth pass left.

Writing the ranges costs a moving camera more than the few meshes just beside the picture cost to
draw, so those are drawn too, and the ranges are written again only once a mesh not among them
comes into view, or much less is left to draw. Where surfaces hide each other, the ranges hold the
nearest first, so the GPU drops most of what lies behind before shading it. See-through meshes are all drawn, each by a
range of its own, whose order is that they are laid over each other in: another order writes those ranges, a few bytes a
mesh, and none of the indices, of which a scene has millions."""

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

#: How far off its mesh a simpler one may lie where it is drawn, in pixels.
_PIXELS_OFF = 1.0

#: And as a share of how far in front of the eye it stands: at its worst point less than the 7e-4 the
#: rays looking for its shadow start off the surface drawn, as they meet the mesh itself.
_SHARE_OF_THE_DISTANCE_OFF = 4e-4

#: The bytes a range takes: its first index and how many, each a `uint32`.
_RANGE_BYTES = 8


def draws_and_indices_of(ranges: "numpy.ndarray") -> "tuple[int, int]":
    """How many draws the engine makes of `ranges`, each a first index and how many, one for those that
    follow each other in the index buffer, and of how many indices."""
    firsts, counts = ranges[ranges[:, 1] > 0].astype(numpy.int64).T
    return int(numpy.count_nonzero(firsts[1:] != (firsts + counts)[:-1])) + bool(len(counts)), int(counts.sum())


class Pieces:
    """The meshes of a drawing, then the simpler ones that stand for some of them, each a run of
    corners that follows the one before."""

    def __init__(self, first_corners: "numpy.ndarray", simpler: "numpy.ndarray") -> None:
        meshes, self.simpler = len(first_corners), simpler
        #: Which mesh each simpler one stands for.
        self.stands_for = numpy.searchsorted(first_corners, simpler[:, 0])
        #: The first corner of each piece.
        self.first_corners = numpy.append(first_corners, simpler[:, 1].astype(numpy.int64))
        #: The mesh each shows, and after them that of the corners of none.
        self.mesh = numpy.concatenate([numpy.arange(meshes), self.stands_for, [meshes]])
        #: How many finer ones there are of the same mesh, the mesh itself among them.
        self.step = numpy.zeros(len(self.mesh), dtype=numpy.int64)
        if len(simpler):
            firsts = numpy.flatnonzero(numpy.diff(self.stands_for, prepend=-1))
            self.step[meshes:-1] = numpy.arange(len(simpler)) - numpy.repeat(firsts, numpy.diff(numpy.append(firsts, len(simpler)))) + 1

    def with_the_simpler(self, runs: "list[tuple[int, int]]") -> "list[tuple[int, int]]":
        """`runs` of whole meshes, and after them those of the simpler ones of each mesh among them."""
        if not runs or not len(self.simpler):
            return runs
        starts, counts = numpy.array(sorted(runs), dtype=numpy.int64).T
        before = numpy.searchsorted(starts, self.simpler[:, 0], side="right") - 1
        among = (before >= 0) & (self.simpler[:, 0] < (starts + counts)[before])
        return [*runs, *map(tuple, self.simpler[among, 1:3].astype(numpy.int64).tolist())]


class MeshesShown:
    """Where each mesh of a drawing stands, read once from it."""

    def __init__(self) -> None:
        self._of: Any = None
        #: The first corner of each mesh, in the order they are laid out.
        self.first_corners = numpy.zeros(0, dtype=numpy.int64)
        #: Where a draw of the scene shows each, and the middle and half the widths of the box it does in.
        self.shown = numpy.zeros(0, dtype=numpy.uint8)
        self.middles = self.halves = numpy.zeros((0, 3))
        #: The meshes and the simpler ones, the same object while they are laid out alike.
        self.pieces = Pieces(self.first_corners, numpy.zeros((0, 4)))
        #: How many pixels high the picture the views show is.
        self.picture_height = 1080
        #: The vertex each of their corners is drawn as.
        self.vertex_of = VertexOfEachCorner()
        #: The number of the pose a skin or blend shapes hold each in, another for another pose.
        self.poses = numpy.zeros(0, dtype=numpy.uint64)
        # The clip columns last looked through, and what they see and what a little beside it.
        self._seen: "tuple[Any, tuple[numpy.ndarray, numpy.ndarray, numpy.ndarray]] | None" = None

    def take_up(self, textures: Any) -> None:
        """Hold the meshes of `textures`, a `DrawingTextures`."""
        if self._of is textures:
            return
        self.vertex_of.take_up(textures)
        first_corners, shown, boxes, poses, simpler = textures.meshes_shown
        corners = numpy.frombuffer(first_corners, dtype="<u4").astype(numpy.int64)
        if not numpy.array_equal(corners, self.first_corners):
            self.first_corners = corners
        told = numpy.frombuffer(simpler, dtype="<f8").reshape(-1, 4)
        if not (
            numpy.array_equal(told, self.pieces.simpler)
            and numpy.array_equal(self.pieces.first_corners, numpy.append(self.first_corners, told[:, 1]))
        ):
            self.pieces = Pieces(self.first_corners, told)
        self.shown = numpy.frombuffer(shown, dtype=numpy.uint8)
        placed = numpy.frombuffer(boxes, dtype="<f8").reshape(-1, 6)
        self.middles, self.halves = placed[:, :3], placed[:, 3:]
        self.poses = numpy.frombuffer(poses, dtype="<u8")
        self._of, self._seen = textures, None

    def seen_through(self, view: Any) -> "tuple[numpy.ndarray, numpy.ndarray, numpy.ndarray]":
        """Whether `view`, as `DrawingTextures.view` hands it back, may see each mesh, and whether it
        may once it has moved a little; after each, whether it draws the corners of none, which it
        always does. Then how many steps simpler it draws each, and those corners none."""
        seen_by = (view[0], *view[3:], self.picture_height)
        if self._seen is None or self._seen[0] != seen_by:
            clip_columns = numpy.asarray(view[0], dtype=float).reshape(4, 4)
            self._seen = (seen_by, (*self._through(clip_columns, *view[3:]), self._steps_simpler(clip_columns)))
        return self._seen[1]

    def _steps_simpler(self, clip_columns: "numpy.ndarray") -> "numpy.ndarray":
        """How many steps simpler each mesh is drawn, 0 as it is: as many as leave it no farther off
        than `_PIXELS_OFF` and `_SHARE_OF_THE_DISTANCE_OFF` at the nearest corner of its box."""
        steps = numpy.zeros(len(self.middles) + 1, dtype=numpy.int64)
        meshes = self.pieces.stands_for
        if not len(meshes):
            return steps
        _across, down, _along, far = clip_columns
        fine, of_the_fine = numpy.unique(meshes, return_inverse=True)
        in_front = self.middles[fine] @ far[:3] + far[3] - self.halves[fine] @ numpy.abs(far[:3])
        with numpy.errstate(divide="ignore", invalid="ignore"):
            pixels_a_length = numpy.linalg.norm(down[:3]) * self.picture_height / 2.0
            # How many times too far off it would be drawn as a point in the middle of its box.
            too_far = numpy.linalg.norm(self.halves[fine], axis=1) / in_front
            too_far *= max(pixels_a_length / _PIXELS_OFF, 1.0 / _SHARE_OF_THE_DISTANCE_OFF if far[:3].any() else 0.0)
            # A mesh the eye is in, or one shown elsewhere than in its box, is drawn as it is.
            too_far[(in_front <= 0.0) | (self.shown[fine] != _SHOWN_IN_ITS_BOX)] = numpy.inf
            near_enough = self.pieces.simpler[:, 3] * too_far[of_the_fine] <= 1.0
        numpy.maximum.at(steps, meshes[near_enough], self.pieces.step[len(self.middles) : -1][near_enough])
        return steps

    def _through(
        self, clip_columns: "numpy.ndarray", near: float, far: float, orthographic: bool
    ) -> "tuple[numpy.ndarray, numpy.ndarray]":
        across, down, along, ahead = clip_columns
        past_the_near, short_of_the_far = along, ahead - along
        if not orthographic:
            # By how far ahead a point is, as it is drawn: the clip z is that less the near depth, which
            # a 32-bit float loses beside a far side kilometers off.
            past_the_near = ahead - numpy.array([0.0, 0.0, 0.0, near])
            short_of_the_far = numpy.array([0.0, 0.0, 0.0, far]) - ahead
        # Each plane bounding what is seen, a point on its inner side where the plane times it is
        # not negative: the picture's edges, then nearest and farthest.
        planes = numpy.array([ahead + across, ahead - across, ahead + down, ahead - down, past_the_near, short_of_the_far])
        reaches = self.reach(planes)
        # An edge moves out by a share of how far in front of the eye the box reaches.
        in_front = numpy.maximum(self.reach(ahead[None]), 0.0)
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
    mesh, or part of one, and each simpler one that follows the last in the buffer, holding no index
    while the view does not draw it. So which ranges a draw reads stays while the camera moves, and what they hold alone
    is written."""

    def __init__(self, nearest_first: bool = False, as_they_are: bool = False) -> None:
        # Whether each mesh is drawn as it is, however far off, as a draw that tells what is under the
        # pointer draws it.
        self._as_they_are = as_they_are
        # Whether the ranges up to those a view orders itself hold the nearest meshes first, which a
        # draw of the whole index buffer alone may then name.
        self._nearest_first = nearest_first
        #: The buffer holding the ranges, `None` until any are written.
        self.buffer: Any = None
        # Which meshes the ranges the buffer holds draw, how many indices, and the order it holds the
        # ranges in, or `None` for a buffer that holds none of these ranges.
        self._written: "tuple[numpy.ndarray, int, Any] | None" = None
        # Which ranges of the buffer hold an index, and added up over those up to each, their indices, and how
        # many do not follow the one before in the index buffer, from the second on. `None` until
        # `draws_and_indices` asks for what the buffer holds now.
        self._added_up: "tuple[numpy.ndarray, numpy.ndarray, numpy.ndarray] | None" = None
        # The corners the index buffer holds, and the meshes' first corners, the ranges are laid out
        # from, then each range's mesh, how many steps simpler it is, first index and count.
        self._laid_out_from: "tuple[Any, list[tuple[int, int]], tuple[int, int] | None, int] | None" = None
        self._meshes = self._steps = self._first_indices = self._begins = self._counts = numpy.zeros(0, dtype=numpy.int64)
        # What `which_ranges` answered of them.
        self._which: "dict[tuple[int, int], dict[str, int]]" = {}
        # Which of them are the meshes laid over each other, those meshes in the order they are in, and the
        # first range of the buffer that holds one; then where in the index buffer they start.
        self._laid_over, self._in_order, self._laid_over_from = slice(0, 0), list[tuple[int, int]](), 0
        self._laid_over_at = 0

    def take_up(
        self,
        gpu: Any,
        meshes: MeshesShown,
        runs: "list[tuple[int, int]]",
        view: Any,
        laid_over: "list[tuple[int, int]] | None" = None,
    ) -> None:
        """Have the ranges draw at least what `view` may see of `meshes`, from an index buffer drawing each
        `(first corner, corner count)` of `runs` in order, and always all of the meshes `laid_over` names
        so, one after another in that order. Those are one of the `runs` together."""
        whole = (min(first for first, _ in laid_over), sum(count for _, count in laid_over)) if laid_over else None
        held, laid_out_from = self._laid_out_from, (meshes.pieces, runs, whole, len(laid_over or ()))
        if held is None or held[0] is not meshes.pieces or held[1:] != laid_out_from[1:]:
            self._lay_out(*laid_out_from)
            self._laid_out_from = laid_out_from
            self._written = None
            self._added_up = None
        if laid_over and laid_over != self._in_order:
            self._order_anew(laid_over)
        if not len(self._meshes):
            return
        seen, beside, steps_simpler = (each[self._meshes] for each in meshes.seen_through(view))
        as_simple = (0 if self._as_they_are else steps_simpler) == self._steps
        seen, beside = seen & as_simple, beside & as_simple
        drawn = int(self._counts @ beside)
        if self._written is not None:
            held_ranges, held_indices, _ = self._written
            if not (seen & ~held_ranges).any() and drawn >= held_indices * (1.0 - _LEFT_OUT_FROM):
                return
        order: Any = slice(None)
        if self._nearest_first:
            steps = meshes.nearest_first(view[1])[self._meshes]
            from_the_laid_over = slice(self._laid_over.start if laid_over else len(steps), None)
            steps[from_the_laid_over][self._steps[from_the_laid_over] == 0] = numpy.inf
            # A hidden mesh's simpler ones, which draw nothing, stay ahead as they are while it is shown, so
            # the first range of those laid over each other stays too, which each turn's draw is declared with.
            steps[(self._steps > 0) & numpy.isinf(steps)] = numpy.finfo(float).max
            # Sorted stably, which leaves those laid over each other together and in their order.
            order = numpy.argsort(steps, kind="stable")
        ranges = numpy.empty((len(self._meshes), 2), dtype="<u4")
        ranges[:, 0] = self._first_indices
        ranges[:, 1] = self._counts * beside
        written = ranges[order].tobytes()
        # Not known until the write lands, so one that fails is written again.
        self._written = None
        self._added_up = None
        if self.buffer is None or self.buffer.byte_size < len(written):
            self.buffer = gpu.create_geometry_buffer(written.ljust(2 * len(written), b"\0"), ["index"])
        else:
            self.buffer.write(written)
        self._written = (beside, drawn, order)
        if laid_over:
            first = self._laid_over.start
            self._laid_over_from = first if isinstance(order, slice) else int(numpy.flatnonzero(order == first)[0])

    def _order_anew(self, laid_over: "list[tuple[int, int]]") -> None:
        """Have the ranges draw the meshes `laid_over` names one after another in that order, writing
        those ranges alone where the buffer holds the others."""
        firsts, counts = numpy.array(laid_over, dtype=numpy.int64).T
        self._first_indices[self._laid_over] = self._laid_over_at + firsts - firsts.min()
        self._counts[self._laid_over] = counts
        self._in_order = laid_over
        self._added_up = None
        if self._written is None:
            return
        # Not known until the write lands, so one that fails has every range written again.
        written, self._written = self._written, None
        ranges = numpy.stack([self._first_indices[self._laid_over], counts], axis=1).astype("<u4")
        self.buffer.write(ranges.tobytes(), offset=self._laid_over_from * _RANGE_BYTES)
        self._written = written

    def which_ranges(self, first_index: int, index_count: int) -> "dict[str, int]":
        """Which of the ranges draw the `index_count` indices from `first_index`, which begin and end
        with a mesh, and hold all of those laid over each other or none, as `draw` and a frame's draw counts
        take them."""
        which = self._which.get((first_index, index_count))
        if which is None:
            first, end = numpy.searchsorted(self._begins, [first_index, first_index + index_count]).tolist()
            which = self._which[first_index, index_count] = {"first_range": first, "range_count": end - first}
        return which

    def drawn_from(self, first_index: int, index_count: int) -> "dict[str, Any]":
        """What a draw of the `index_count` indices from `first_index` takes to draw only those in
        view."""
        return {"index_ranges": self.buffer, **self.which_ranges(first_index, index_count)}

    def drawn_in_turn(self, indices: "tuple[int, int]") -> "dict[str, Any]":
        """What a draw takes beside the whole index buffer to draw some of the meshes laid over each other alone:
        those holding the `indices`, the first and how many, of an index buffer that held them in
        their order, as `laid_over_in_turn` counts them."""
        first_index, index_count = indices
        begins = numpy.cumsum(self._counts[self._laid_over]) - self._counts[self._laid_over] + min(first for first, _ in self._in_order)
        first, end = numpy.searchsorted(begins, [first_index, first_index + index_count]).tolist()
        return {"index_ranges": self.buffer, "first_range": self._laid_over_from + first, "range_count": end - first}

    def draws_and_indices(self, first_range: int, range_count: int) -> "tuple[int, int]":
        """How many draws the engine makes of `range_count` of the ranges from `first_range` as last
        written, one for those that follow each other in the index buffer, and of how many indices."""
        if self._written is None:
            return 0, 0
        if self._added_up is None:
            drawn, _, order = self._written
            firsts, counts = self._first_indices[order], (self._counts * drawn)[order]
            (holding,) = numpy.nonzero(counts)
            begins, held = firsts[holding], counts[holding]
            ends = begins + held
            apart = numpy.cumsum(begins[1:] != ends[:-1])
            self._added_up = holding, numpy.cumsum(held), apart
        holding, indices, apart = self._added_up
        first, end = numpy.searchsorted(holding, [first_range, first_range + range_count]).tolist()
        if first == end:
            return 0, 0
        # How many of them up to the last follow no other, less those up to the first.
        alone = (int(apart[end - 2]) if end > 1 else 0) - (int(apart[first - 1]) if first else 0)
        return 1 + alone, int(indices[end - 1]) - (int(indices[first - 1]) if first else 0)

    def _lay_out(
        self, pieces: Pieces, runs: "list[tuple[int, int]]", whole: "tuple[int, int] | None", laid_over: int
    ) -> None:
        first_corners = pieces.first_corners
        starts, counts = numpy.array(runs, dtype=numpy.int64).reshape(-1, 2).T
        first_indices = numpy.cumsum(counts) - counts
        # The pieces each run draws of, from the one its first corner is in.
        first_piece = numpy.maximum(numpy.searchsorted(first_corners, starts, side="right") - 1, 0)
        end_piece = numpy.maximum(numpy.searchsorted(first_corners, starts + counts), first_piece + 1)
        if whole in runs:
            # As the corners of no mesh are, which are always drawn.
            first_piece[runs.index(whole)] = len(first_corners)
            end_piece[runs.index(whole)] = len(first_corners) + 1
        drawn = end_piece - first_piece
        run = numpy.repeat(numpy.arange(len(drawn)), drawn)
        drawn_pieces = numpy.arange(drawn.sum()) - numpy.repeat(numpy.cumsum(drawn) - drawn, drawn) + first_piece[run]
        bounds = numpy.append(first_corners, numpy.iinfo(numpy.int64).max)
        of_no_mesh = drawn_pieces == len(first_corners)
        begins = numpy.where(of_no_mesh, starts[run], numpy.maximum(bounds[drawn_pieces], starts[run]))
        ends = numpy.minimum(bounds[numpy.minimum(drawn_pieces + 1, len(first_corners))], (starts + counts)[run])
        self._first_indices = first_indices[run] + begins - starts[run]
        self._counts, self._which = ends - begins, {}
        self._meshes, self._steps = pieces.mesh[drawn_pieces], pieces.step[drawn_pieces]
        self._laid_over, self._in_order = slice(0, 0), []
        if whole in runs:
            # The one range of the run is as many as there are meshes in it, which `_order_anew` tells.
            at = int(numpy.flatnonzero(run == runs.index(whole))[0])
            self._laid_over, self._laid_over_at = slice(at, at + laid_over), int(self._first_indices[at])
            as_many = numpy.ones(len(self._meshes), dtype=numpy.int64)
            as_many[at] = laid_over
            self._first_indices, self._counts, self._meshes, self._steps = (
                numpy.repeat(each, as_many) for each in (self._first_indices, self._counts, self._meshes, self._steps)
            )
        # Where each begins in the index buffer, those laid over each other all where their run does.
        self._begins = self._first_indices.copy()
