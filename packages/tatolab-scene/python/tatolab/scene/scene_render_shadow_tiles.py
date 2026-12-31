# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The shadow atlas drawn a few tiles a frame, while rays find the shadow of every rect and disk
light on what the picture shows.

What still reads such a light's tile then, the haze, the rain and the see-through surfaces, shows a
shadow a few frames late to nobody, so those tiles take turns, `TILES_IN_A_TURN` a frame. The tile
of any other light, and of a sun of the dome, is read by every surface, and is drawn in the frame
after something in its view changed. Each tile keeps the view it was drawn through until it is drawn
again, so what reads it always reads it as it was drawn.

Each tile is a draw of its own, of the meshes its light sees alone. What none of them moved in is
left as it is. What stands still in a tile is kept in an atlas of its own, `still`: a tile drawn again
begins as that one is, and only what moves is drawn over it, the nearest caster kept."""

from __future__ import annotations

from typing import Any, Mapping

import numpy

from .scene_render_frame_passes import FramePass
from .scene_render_frame_program import PerFrame
from .scene_render_copies_shadows import NEAREST_CASTER_BLEND, TILE_FRAGMENT_SLANG, TILE_VERTEX_SLANG, VERTICES_PER_TILE
from .scene_render_in_view import MeshesShown
from .scene_render_shadows import (
    SHADOW_ATLAS_BINDING,
    SHADOW_ATLAS_FORMAT,
    SHADOW_ATLAS_SAMPLER,
    SHADOW_TILE_SIZE,
    TEXELS_PER_SHADOW_TILE,
)

#: How many of the tiles that take turns are drawn in a frame.
TILES_IN_A_TURN = 2
#: How much wider than a tile's view the meshes are that its ranges draw once written, as a share of
#: how far ahead of the light they are, so that one that moves does not have them written every frame.
_WIDER_ONCE_WRITTEN = 1.0 / 8.0
#: The share of the indices last written that may turn out not to be seen before they are left out.
_LEFT_OUT_FROM = 1.0 / 8.0
#: How many texels of a tile that takes turns a mesh reaches across for it to be drawn there. Rays find
#: the shadow a smaller one casts on every surface, and in haze or rain it is too small to be told.
TEXELS_ACROSS_FROM = 4
#: How many frames a mesh or a tile's view stays as it is before it is taken to stand still.
STILL_AFTER = 30
#: The bytes a range takes: its first index and how many, each a `uint32`.
_RANGE_BYTES = 8

#: Empties the tile an instance is, for it to be drawn anew: 0 is as far as can be.
EMPTIED_TILE_FRAGMENT_SLANG = "float main(float4 at : SV_Position) : SV_Target0 { return 0.0; }"


def flag_of(tile: int) -> str:
    """The enable flag that runs the passes drawing `tile`."""
    return f"shadow tile {tile}"


def still_flag_of(tile: int) -> str:
    """The enable flag that runs the passes drawing what stands still in `tile`."""
    return f"still shadow tile {tile}"


def _planes_of(tiles: "numpy.ndarray") -> "numpy.ndarray":
    """The planes bounding what each view of `tiles`, its texels, sees, a point on the inner side of
    one where the plane times it is not negative: its four sides, then what lies ahead of the light."""
    across, up, far, ahead = tiles[:, 0], tiles[:, 1], tiles[:, 3], tiles[:, 4]
    return numpy.stack([far + across, far - across, far + up, far - up, ahead], axis=1).astype(numpy.float64)


def _are_alike(held: Any, now: Any) -> bool:
    """Whether a pass drawn with `now` is declared as with `held`: the same objects and plain values, in
    whichever dicts and lists hold them."""
    if held is now:
        return True
    if type(held) is not type(now):
        return False
    if isinstance(now, dict):
        return held.keys() == now.keys() and all(_are_alike(held[name], each) for name, each in now.items())
    if isinstance(now, (list, tuple)):
        return len(held) == len(now) and all(map(_are_alike, held, now))
    return isinstance(now, (int, float, str)) and held == now


class TilesInTurns:
    """Which tiles of the shadow atlas a frame draws, and the ranges of the index buffer it draws
    each from."""

    def __init__(self, gpu: Any, casting: "Mapping[str, Any]") -> None:
        """`casting` is what the kernel drawing the scene into the atlas is made with, beside its label."""
        self._empties = gpu.create_graphics_kernel(
            color_attachment_formats=[SHADOW_ATLAS_FORMAT],
            vertex_source=TILE_VERTEX_SLANG,
            fragment_source=EMPTIED_TILE_FRAGMENT_SLANG,
            label="scene-render-shadow-tile-emptied",
        )
        self._lays_in = gpu.create_graphics_kernel(
            color_attachment_formats=[SHADOW_ATLAS_FORMAT],
            vertex_source=TILE_VERTEX_SLANG,
            fragment_source=TILE_FRAGMENT_SLANG,
            samplers={SHADOW_ATLAS_BINDING: SHADOW_ATLAS_SAMPLER},
            label="scene-render-still-shadows-laid-in",
        )
        self._casts_over = gpu.create_graphics_kernel(
            **{name: value for name, value in casting.items() if name != "depth_test"},
            color_blend=NEAREST_CASTER_BLEND,
            label="scene-render-moving-shadows",
        )
        #: The atlas of what stands still, held while the tiles take turns.
        self.still: Any = None
        #: The buffer holding the ranges of what stands still in each tile after one another, then those
        #: of what moves in each, `None` until any are written.
        self.buffer: Any = None
        # The texels of each tile's view, as they are laid out now and as the atlas was drawn through
        # them, and which tiles hold what is laid out, are out of date, and take turns.
        self._laid_out = self._drawn = numpy.zeros((0, TEXELS_PER_SHADOW_TILE, 4), numpy.float32)
        self._is_drawn = self._stale = self._takes_turns = self._holds_a_view = numpy.zeros(0, bool)
        self._held_by: "tuple[Any, ...]" = ()
        # The tile whose turn comes first, and the last this frame draws in its turn.
        self._next = 0
        self._last_in_turn: "int | None" = None
        #: The tiles this frame draws.
        self.chosen: "list[int]" = []
        # The meshes the tiles were last looked at with: where they stood, and which each tile saw, and
        # would have were its view a little wider.
        self._stood: "tuple[numpy.ndarray, numpy.ndarray, numpy.ndarray] | None" = None
        self._saw = self._saw_beside = numpy.zeros((0, 0), bool)
        # The planes bounding the views they were looked at through.
        self._looked_through = numpy.zeros((0, 5, 4))
        # The ranges: where they start, how many indices each draws, and which each tile's draw.
        self._ranges_of: "tuple[Any, tuple[int, int], int] | None" = None
        self._firsts = self._counts = numpy.zeros(0, numpy.int64)
        self._meshes = numpy.zeros(0, numpy.int64)
        self._held = numpy.zeros((0, 0), bool)
        # Which of them the buffer holds, of what stands still and of what moves in each tile.
        self._written = numpy.zeros((2, 0, 0), bool)
        # For how many frames each mesh and each tile's view has stayed as it is.
        self._mesh_rests = self._view_rests = numpy.zeros(0, numpy.int64)
        self._views_before = self._laid_out
        # What the still atlas holds of each tile: which ranges, whether something among them moved
        # since, and through which view; and the tiles of it this frame draws.
        self._kept = numpy.zeros((0, 0), bool)
        self._kept_moved = numpy.zeros(0, bool)
        self._kept_through = self._laid_out
        self.stilled: "list[int]" = []
        # The passes last made, what they were made from, and the constants they take, whose bytes alone
        # change from frame to frame.
        self._made: "tuple[Any, list[FramePass]] | None" = None
        self._constants = PerFrame(b"")

    @property
    def tiles(self) -> int:
        return len(self._laid_out)

    def forget_what_is_drawn(self) -> None:
        """The atlas no longer holds what these tiles drew: each is drawn again."""
        self._held_by, self._stood = (), None
        self._is_drawn[:] = False
        self._kept_moved[:] = True

    def lay_out(self, texels: "numpy.ndarray", held_by: "tuple[Any, ...]", takes_turns: "numpy.ndarray") -> None:
        """Take up the views of a new drawing, a tile's `texels` each, `takes_turns` saying which may
        be drawn late, and `held_by` what is told of each as long as one light keeps the tile."""
        before_it = [*self._held_by, *[None] * len(held_by)]
        stays = numpy.array([held == before for held, before in zip(held_by, before_it)], bool)
        tiles = len(texels)
        before = min(tiles, self.tiles)
        drawn, is_drawn, stale = texels.copy(), numpy.zeros(tiles, bool), numpy.ones(tiles, bool)
        drawn[:before], is_drawn[:before] = self._drawn[:before], self._is_drawn[:before]
        stale[:before] = self._stale[:before]
        if not numpy.array_equal(takes_turns, self._takes_turns):
            # Whether a tile draws small meshes changed, so all are looked at again.
            self._stood = None
        self._held_by, self._takes_turns = held_by, takes_turns
        self._laid_out, self._drawn = texels, drawn
        # A tile left empty is never drawn.
        self._holds_a_view = holds_a_view = numpy.array([held is not None for held in held_by], bool)
        self._is_drawn = is_drawn & stays | ~holds_a_view
        self._stale = (stale | (texels != drawn).any(axis=(1, 2))) & holds_a_view

    def choose(self, gpu: Any, meshes: MeshesShown, whole: "tuple[int, int]", corners: int) -> None:
        """Choose the tiles this frame draws, by what moved among `meshes` since the frame before, and
        have the ranges draw at least what each sees of them from an index buffer of `corners` corners,
        those of the see-through meshes, `whole`, drawn always."""
        if not self.tiles:
            self.chosen = []
            return
        stood, stands = self._stood, (meshes.middles, meshes.halves, meshes.shown)
        moved = None
        if stood is not None and all(was.shape == now.shape for was, now in zip(stood, stands)):
            moved = (stood[0] != stands[0]).any(axis=1) | (stood[1] != stands[1]).any(axis=1) | (stood[2] != stands[2])
        saw = self._saw
        sees, beside = self._sees(meshes, moved)
        if moved is None:
            self._stale |= self._holds_a_view
        elif moved.any():
            before = saw if saw.shape == sees.shape else numpy.ones_like(sees)
            self._stale |= (sees | before)[:, :-1][:, moved].any(axis=1) & self._holds_a_view
        self._stood = stands
        self._rest(moved, len(meshes.middles))
        at_once = ~self._is_drawn | (self._stale & ~self._takes_turns)
        waiting = numpy.flatnonzero(self._stale & self._takes_turns & self._is_drawn)
        in_turn = sorted(waiting.tolist(), key=lambda tile: (tile - self._next) % self.tiles)[:TILES_IN_A_TURN]
        self.chosen = sorted([*numpy.flatnonzero(at_once).tolist(), *in_turn])
        self._last_in_turn = in_turn[-1] if in_turn else None
        self.stilled = []
        self._write_the_ranges(gpu, meshes, whole, corners, sees, beside)

    def views(self) -> "numpy.ndarray":
        """The texels each tile's view is read through once this frame is drawn."""
        views = self._drawn.copy()
        views[self.chosen] = self._laid_out[self.chosen]
        return views

    def drawn(self) -> None:
        """The frame that drew the `chosen` tiles ran."""
        self._drawn[self.chosen] = self._laid_out[self.chosen]
        self._is_drawn[self.chosen], self._stale[self.chosen] = True, False
        self._kept[self.stilled] = self._written[0, self.stilled]
        self._kept_through[self.stilled], self._kept_moved[self.stilled] = self._laid_out[self.stilled], False
        if self.chosen and self._last_in_turn is not None:
            self._next = self._last_in_turn + 1
        self.chosen, self.stilled = [], []

    @property
    def enabled(self) -> "dict[str, bool]":
        """Whether each tile's flag is on this frame."""
        still = {still_flag_of(tile): tile in self.stilled for tile in range(self.tiles)}
        return {**{flag_of(tile): tile in self.chosen for tile in range(self.tiles)}, **still}

    def passes(self, kernel: Any, arguments: "Mapping[str, Any]") -> "list[FramePass]":
        """The passes drawing each tile, those `chosen` run: two drawing what stands still into the still
        atlas through `kernel` with `arguments`, where that changed, then one laying it in, and one
        drawing what moves over it. The same are handed back while they are drawn with the same, so a
        frame's program takes them as it did."""
        constants = arguments.get("push_constants")
        if isinstance(constants, PerFrame):
            self._constants.data = constants.data
            arguments = {**arguments, "push_constants": self._constants}
        made_from = kernel, arguments, self.still, self.buffer, self.tiles, len(self._counts), len(self._constants.data)
        if self._made is None or not _are_alike(self._made[0], made_from):
            self._made = made_from, self._made_anew(kernel, arguments)
        return self._made[1]

    def _made_anew(self, kernel: Any, arguments: "Mapping[str, Any]") -> "list[FramePass]":
        atlas, still, size = arguments["color_targets"], [self.still], arguments["extent"]
        over = {name: value for name, value in arguments.items() if name != "depth_target"}
        a_quad = {"extent": size, "vertex_count": VERTICES_PER_TILE}
        passes: "list[FramePass]" = []
        for tile in range(self.tiles):
            of_the_tile = {"instance_count": 1, "first_instance": tile}
            of_the_still = {**of_the_tile, "color_targets": still, "keep": still}
            of_the_atlas = {**of_the_tile, "color_targets": atlas, "keep": atlas}
            drawn = [
                (still_flag_of(tile), self._empties, {**a_quad, "bindings": {}, **of_the_still}),
                (still_flag_of(tile), kernel, {**arguments, **self._drawn_from(0, tile), **of_the_still}),
                (flag_of(tile), self._lays_in, {**a_quad, "bindings": {SHADOW_ATLAS_BINDING: self.still}, **of_the_atlas}),
                (flag_of(tile), self._casts_over, {**over, **self._drawn_from(1, tile), **of_the_atlas}),
            ]
            passes += [FramePass("shadows", drawn_by, drawn_with, flag) for flag, drawn_by, drawn_with in drawn]
        return passes

    def _drawn_from(self, moves: int, tile: int) -> "dict[str, Any]":
        """What a draw of what stands still in `tile`, or `moves` in it, takes to draw that alone."""
        count = len(self._counts)
        return {"index_ranges": self.buffer, "first_range": (moves * self.tiles + tile) * count, "range_count": count}

    def draws_and_indices(self, first_range: int, range_count: int) -> "tuple[int, int]":
        """How many draws the engine makes of a tile's ranges, and of how many indices, as
        `RangesInView` tells them."""
        held = self._written.reshape(-1, len(self._counts))[first_range // range_count]
        firsts, counts = self._firsts[held], self._counts[held]
        return 1 + int(numpy.count_nonzero(firsts[1:] != (firsts + counts)[:-1])), int(counts.sum())

    def _rest(self, moved: "numpy.ndarray | None", meshes: int) -> None:
        """Count this frame for each of the `meshes` meshes and each tile's view that stays as it was,
        `moved` telling which meshes did not, `None` where what stood before is not known."""
        if self._views_before.shape == self._laid_out.shape:
            turned = (self._views_before != self._laid_out).any(axis=(1, 2))
            self._view_rests = numpy.where(turned, 0, self._view_rests + 1)
        else:
            self._view_rests = numpy.full(self.tiles, STILL_AFTER)
        self._views_before = self._laid_out
        if len(self._mesh_rests) != meshes:
            self._mesh_rests = numpy.full(meshes, STILL_AFTER)
        elif moved is not None:
            self._mesh_rests = numpy.where(moved, 0, self._mesh_rests + 1)
        if self._kept.shape != (self.tiles, len(self._meshes)):
            return
        if moved is None:
            self._kept_moved[:] = True
        elif moved.any():
            self._kept_moved |= (self._kept & numpy.append(moved, False)[self._meshes]).any(axis=1)

    def _sees(self, meshes: MeshesShown, moved: "numpy.ndarray | None") -> "tuple[numpy.ndarray, numpy.ndarray]":
        """Whether each tile sees each mesh, and whether it would were its view a little wider; after
        the meshes, whether it draws the see-through ones, which it always does. Those `moved` since the
        last look, and the tiles whose view did, are looked at again, and with `None` all are."""
        planes = _planes_of(self._laid_out)
        if moved is None or self._looked_through.shape != planes.shape:
            self._saw, self._saw_beside = self._seen_by(meshes, slice(None), planes)
        else:
            turned = (self._looked_through != planes).any(axis=(1, 2))
            # Written into copies: what was seen before is still read.
            self._saw, self._saw_beside = self._saw.copy(), self._saw_beside.copy()
            if moved.any():
                which = numpy.append(moved, False)
                for held, now in zip((self._saw, self._saw_beside), self._seen_by(meshes, moved, planes)):
                    held[:, which] = now[:, :-1]
            if turned.any():
                self._saw[turned], self._saw_beside[turned] = self._seen_by(meshes, slice(None), planes[turned], turned)
        self._looked_through = planes
        return self._saw, self._saw_beside

    def _seen_by(
        self, meshes: MeshesShown, which: Any, planes: "numpy.ndarray", tiles: Any = slice(None)
    ) -> "tuple[numpy.ndarray, numpy.ndarray]":
        """What `_sees` says of the meshes `which` picks and the `tiles` whose views `planes` bound."""
        reaches = meshes.reach(planes.reshape(-1, 4), which).reshape(-1, *planes.shape[:2])
        ahead = numpy.maximum(reaches[:, :, 4:], 0.0)
        # A view whose sides run along each other widens by a share of itself instead.
        perspective = (self._laid_out[tiles, 5, 1] > 0.5)[:, None]
        wider = _WIDER_ONCE_WRITTEN * numpy.where(perspective, ahead, 1.0)
        sides = numpy.array([1.0, 1.0, 1.0, 1.0, 0.0])
        small = self._too_small(meshes, which, tiles)
        return (
            meshes.drawn_where((reaches < 0.0).any(axis=2) | small, which).T,
            meshes.drawn_where((reaches + wider * sides < 0.0).any(axis=2) | small, which).T,
        )

    def _too_small(self, meshes: MeshesShown, which: Any, tiles: Any) -> "numpy.ndarray":
        """Whether each mesh `which` picks reaches across less than `TEXELS_ACROSS_FROM` texels of each of
        the `tiles`, where that tile takes turns."""
        views, middles, halves = self._laid_out[tiles].astype(float), meshes.middles[which], meshes.halves[which]
        # A tile is two wide where what is seen is one far ahead.
        reaches_across = numpy.maximum(*(halves @ numpy.abs(views[:, side, :3]).T for side in (0, 1)))
        far_ahead = middles @ views[:, 3, :3].T + views[:, 3, 3]
        return self._takes_turns[tiles] & (reaches_across * SHADOW_TILE_SIZE < TEXELS_ACROSS_FROM * far_ahead)

    def _write_the_ranges(
        self, gpu: Any, meshes: MeshesShown, whole: "tuple[int, int]", corners: int, sees: Any, beside: Any
    ) -> None:
        laid_out_from = (meshes.first_corners, whole, corners)
        held = self._ranges_of
        if held is None or held[0] is not laid_out_from[0] or held[1:] != laid_out_from[1:] or len(self._held) != self.tiles:
            firsts = meshes.first_corners
            counts = numpy.append(firsts[1:], corners) - firsts
            opaque = numpy.flatnonzero((firsts < whole[0]) | (firsts >= sum(whole)))
            # The opaque meshes, each up to the next, or the see-through ones, and then those.
            ends = numpy.where(firsts < whole[0], numpy.minimum(firsts + counts, whole[0]), firsts + counts)
            order = numpy.searchsorted(firsts[opaque], whole[0])
            self._firsts = numpy.insert(firsts[opaque], order, whole[0])
            self._counts = numpy.insert((ends - firsts)[opaque], order, whole[1])
            self._meshes = numpy.insert(opaque, order, len(firsts))
            shape = self.tiles, len(self._counts)
            self._ranges_of, self._held, self._written = laid_out_from, numpy.zeros(shape, bool), numpy.zeros((2, *shape), bool)
            self._kept, self._kept_moved = numpy.zeros(shape, bool), numpy.ones(self.tiles, bool)
            self._kept_through = self._laid_out.copy()
            self.buffer = None
        seen, wider = sees[:, self._meshes], beside[:, self._meshes]
        # The see-through meshes are drawn in another order for each view.
        moves = numpy.append(self._mesh_rests < STILL_AFTER, True)[self._meshes]
        split = self._written.copy()
        for tile in range(self.tiles) if self.buffer is None else self.chosen:
            if (seen[tile] & ~self._held[tile]).any() or (
                self._counts @ wider[tile] < self._counts @ self._held[tile] * (1.0 - _LEFT_OUT_FROM)
            ):
                self._held[tile] = wider[tile]
            over = moves | (self._view_rests[tile] < STILL_AFTER)
            split[:, tile] = self._held[tile] & ~over, self._held[tile] & over
        if self.buffer is None:
            self.buffer = gpu.create_geometry_buffer(b"".join(self._ranges(drawn) for drawn in split.reshape(-1, len(moves))), ["index"])
            self._written = split
        for part, tile in zip(*numpy.nonzero((split != self._written).any(axis=2))):
            # Not known until the write lands, so one that fails is written again.
            self._written[part, tile] = False
            self.buffer.write(self._ranges(split[part, tile]), offset=(part * self.tiles + tile) * len(moves) * _RANGE_BYTES)
            self._written[part, tile] = split[part, tile]
        # An empty tile looks the same through every view.
        changed = self._kept_moved | (self._kept_through != self._laid_out).any(axis=(1, 2)) & self._kept.any(axis=1)
        self.stilled = [tile for tile in self.chosen if changed[tile] or (split[0, tile] != self._kept[tile]).any()]

    def _ranges(self, drawn: "numpy.ndarray") -> bytes:
        ranges = numpy.empty((len(drawn), 2), dtype="<u4")
        ranges[:, 0], ranges[:, 1] = self._firsts, self._counts * drawn
        return ranges.tobytes()
