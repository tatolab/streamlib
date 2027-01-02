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

from . import _native
from .scene_render_frame_passes import FramePass
from .scene_render_copies_shadows import NEAREST_CASTER_BLEND, TILE_FRAGMENT_SLANG, TILE_VERTEX_SLANG, VERTICES_PER_TILE
from .scene_render_in_view import MeshesShown, Pieces
from .scene_render_passes_handed_on import PassesHandedOn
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
#: How many texels of a tile that takes turns a simpler mesh may lie off the mesh it is drawn for, and of
#: one the surfaces read: less than the one a surface is read nearer the light by, so none shadows itself.
TEXELS_OFF, TEXELS_OFF_WHERE_SURFACES_READ = 1.0, 0.5
#: How many times as far off one may come to lie, as the light nears it, before a finer one is drawn.
_FARTHER_OFF_ONCE_DRAWN = 1.5
#: How many frames a mesh or a tile's view stays as it is before it is taken to stand still.
STILL_AFTER = 30
#: The texels of a tile's view that say what it sees: all but how near and far it draws.
_TEXELS_BOUNDING_A_VIEW = [0, 1, 3, 4]
#: The bytes a range takes: its first index and how many, each a `uint32`.
_RANGE_BYTES = 8
#: The run of corners a range draws that draws none: the last.
_NOTHING = -1

#: Empties the tile an instance is, for it to be drawn anew: 0 is as far as can be.
EMPTIED_TILE_FRAGMENT_SLANG = "float main(float4 at : SV_Position) : SV_Target0 { return 0.0; }"


def flag_of(tile: int) -> str:
    """The enable flag that runs the passes drawing `tile`."""
    return f"shadow tile {tile}"


def still_flag_of(tile: int) -> str:
    """The enable flag that runs the passes drawing what stands still in `tile`."""
    return f"still shadow tile {tile}"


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
        # The meshes the tiles were last looked at with: where and how they stood, and which each tile saw, and
        # would have were its view a little wider.
        self._stood: "tuple[numpy.ndarray, ...] | None" = None
        self._saw = self._saw_beside = numpy.zeros((0, 0), bool)
        # How many steps simpler each tile draws each of them, with sixteen times as many as it may have been
        # drawn by before, and the simpler ones that was told of.
        self._steps = numpy.zeros((0, 0), numpy.uint8)
        self._steps_among: "Pieces | None" = None
        # The first of each mesh's simpler ones and how many, and how far off it each of them lies.
        self._simpler_of, self._off = numpy.zeros((0, 2), "<u4"), b""
        # What bounds the views they were looked at through.
        self._looked_through = numpy.zeros((0, len(_TEXELS_BOUNDING_A_VIEW), 4), numpy.float32)
        # Each range's mesh, and the runs of corners a range may draw: every mesh whole, in the order of the
        # ranges, then the simpler ones, each after the finer of its mesh, and last one of none, which is
        # `_NOTHING`. Then which run each tile's ranges draw.
        self._ranges_of: "tuple[Any, tuple[int, int], int] | None" = None
        self._pieces: "Pieces | None" = None
        self._meshes = numpy.zeros(0, numpy.int64)
        self._firsts = self._counts = numpy.zeros(1, numpy.int64)
        self._held = numpy.zeros((0, 0), numpy.int32)
        # The run before that of the first simpler mesh of each range's.
        self._simpler_after = self._as_they_are = numpy.zeros(0, numpy.int32)
        # Which runs the buffer draws, of what stands still and of what moves in each tile.
        self._written = numpy.zeros((2, 0, 0), numpy.int32)
        # What `draws_and_indices` answered of each tile's.
        self._told: "dict[int, tuple[int, int]]" = {}
        # For how many frames each mesh and each tile's view has stayed as it is.
        self._mesh_rests = self._view_rests = numpy.zeros(0, numpy.int64)
        self._views_before = self._laid_out
        # What the still atlas holds of each tile: which runs, whether something among them moved
        # since, and through which view; and the tiles of it this frame draws.
        self._kept = numpy.zeros((0, 0), numpy.int32)
        self._kept_moved = numpy.zeros(0, bool)
        self._kept_through = self._laid_out
        self.stilled: "list[int]" = []
        self._passes = PassesHandedOn()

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
        stood, stands = self._stood, (meshes.middles, meshes.halves, meshes.shown, meshes.poses)
        moved = None
        if stood is not None and all(was.shape == now.shape for was, now in zip(stood, stands)):
            # One posed anew may fill the box it did.
            moved = (stood[0] != stands[0]).any(axis=1) | (stood[1] != stands[1]).any(axis=1)
            moved |= (stood[2] != stands[2]) | (stood[3] != stands[3])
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
        drawing what moves over it."""
        ranges = self.buffer, self.tiles, len(self._meshes)
        return self._passes.of((kernel, dict(arguments), self.still, ranges), self._made_anew)

    def _made_anew(self, drawn_with: Any) -> "list[FramePass]":
        kernel, arguments, _, _ = drawn_with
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
        """What a draw of what stands still in `tile`, or `moves` in it, takes to draw that alone: the
        simpler meshes' indices lie after those of every mesh as it is."""
        count, indices = len(self._meshes), int((self._firsts + self._counts).max())
        which = {"first_range": (moves * self.tiles + tile) * count, "range_count": count}
        return {"index_ranges": self.buffer, "index_count": indices, **which}

    def draws_and_indices(self, first_range: int, range_count: int) -> "tuple[int, int]":
        """How many draws the engine makes of a tile's ranges, and of how many indices, as
        `RangesInView` tells them."""
        which = first_range // range_count
        told = self._told.get(which)
        if told is None:
            told = self._told[which] = self._draws_and_indices_of(self._written.reshape(-1, len(self._meshes))[which])
        return told

    def _draws_and_indices_of(self, drawn: "numpy.ndarray") -> "tuple[int, int]":
        drawn = drawn[drawn != _NOTHING]
        firsts, counts = self._firsts[drawn], self._counts[drawn]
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
            self._kept_moved |= ((self._kept != _NOTHING) & numpy.append(moved, False)[self._meshes]).any(axis=1)

    def _sees(self, meshes: MeshesShown, moved: "numpy.ndarray | None") -> "tuple[numpy.ndarray, numpy.ndarray]":
        """Whether each tile sees each mesh, and whether it would were its view a little wider; after
        the meshes, whether it draws the see-through ones, which it always does. Those `moved` since the
        last look, and the tiles whose view did, are looked at again, and with `None` all are."""
        views = self._laid_out[:, _TEXELS_BOUNDING_A_VIEW]
        told_of_others = self._steps_among is not meshes.pieces
        if told_of_others:
            stands_for = meshes.pieces.stands_for
            how_many = numpy.bincount(stands_for, minlength=len(meshes.shown))
            self._simpler_of = numpy.stack([numpy.cumsum(how_many) - how_many, how_many], axis=1).astype("<u4")
            self._off, self._steps_among = meshes.pieces.simpler[:, 3].astype("<f8").tobytes(), meshes.pieces
        if moved is None or self._looked_through.shape != views.shape or told_of_others:
            self._saw, self._saw_beside, self._steps = self._seen_by(meshes, slice(None))
        else:
            turned = (self._looked_through != views).any(axis=(1, 2))
            # Written into copies: what was seen before is still read.
            self._saw, self._saw_beside, self._steps = self._saw.copy(), self._saw_beside.copy(), self._steps.copy()
            if moved.any():
                which = numpy.append(moved, False)
                for held, now in zip((self._saw, self._saw_beside, self._steps), self._seen_by(meshes, moved)):
                    held[:, which] = now[:, :-1]
            if turned.any():
                self._saw[turned], self._saw_beside[turned], self._steps[turned] = self._seen_by(meshes, slice(None), turned)
        self._looked_through = views
        return self._saw, self._saw_beside

    def _seen_by(self, meshes: MeshesShown, which: Any, tiles: Any = slice(None)) -> "tuple[numpy.ndarray, ...]":
        """What `_sees` says of the meshes `which` picks and the `tiles`, and how many steps simpler each is drawn."""
        # A tile is two wide where what is seen is one far ahead.
        least_across = self._takes_turns[tiles] * (TEXELS_ACROSS_FROM / SHADOW_TILE_SIZE)
        boxes, shown = numpy.hstack((meshes.middles[which], meshes.halves[which])), meshes.shown[which]
        views, looked_at = self._laid_out[tiles].tobytes(), (boxes.tobytes(), shown.tobytes())
        seen = _native.meshes_tiles_see(views, least_across.tolist(), *looked_at, _WIDER_ONCE_WRITTEN)
        most_off = numpy.where(self._takes_turns[tiles], TEXELS_OFF, TEXELS_OFF_WHERE_SURFACES_READ) * (2.0 / SHADOW_TILE_SIZE)
        simpler = self._simpler_of[which].tobytes(), self._off
        steps = numpy.zeros((len(least_across), len(shown) + 1), numpy.uint8)
        steps[:, :-1] = numpy.frombuffer(
            _native.steps_simpler_in_tiles(views, most_off.tolist(), *looked_at, *simpler, _FARTHER_OFF_ONCE_DRAWN), numpy.uint8
        ).reshape(len(least_across), len(shown))
        told = numpy.full((len(least_across), len(shown) + 1), 3, numpy.uint8)
        told[:, :-1] = numpy.frombuffer(seen, numpy.uint8).reshape(len(least_across), len(shown))
        return (told & 1).astype(bool), (told & 2).astype(bool), steps

    def _write_the_ranges(
        self, gpu: Any, meshes: MeshesShown, whole: "tuple[int, int]", corners: int, sees: Any, beside: Any
    ) -> None:
        self._lay_out_the_ranges(meshes, whole, corners)
        # The see-through meshes are drawn in another order for each view.
        moves = numpy.append(self._mesh_rests < STILL_AFTER, True)[self._meshes]
        chosen = list(range(self.tiles)) if self.buffer is None else self.chosen
        split = numpy.full((len(chosen), 2, len(moves)), _NOTHING, numpy.int32)
        for (still, moving), tile in zip(split, chosen):
            held = self._held_by_the_ranges_of(tile, sees[tile, self._meshes], beside[tile, self._meshes])
            over = moves | (self._view_rests[tile] < STILL_AFTER)
            numpy.copyto(still, held, where=~over)
            numpy.copyto(moving, held, where=over)
        if self.buffer is None:
            self._written, self._told = split.swapaxes(0, 1).copy(), {}
            self.buffer = gpu.create_geometry_buffer(b"".join(map(self._ranges, self._written.reshape(-1, len(moves)))), ["index"])
        for parts, tile in zip(split, chosen):
            for part, drawn in enumerate(parts):
                if numpy.array_equal(drawn, self._written[part, tile]):
                    continue
                # Not known until the write lands, so one that fails is written again.
                self._written[part, tile] = _NOTHING
                self._told.pop(part * self.tiles + tile, None)
                self.buffer.write(self._ranges(drawn), offset=(part * self.tiles + tile) * len(moves) * _RANGE_BYTES)
                self._written[part, tile] = drawn
        self.stilled = [tile for (still, _), tile in zip(split, chosen) if tile in self.chosen and self._must_be_stilled(tile, still)]

    def _must_be_stilled(self, tile: int, still: "numpy.ndarray") -> bool:
        """Whether the still atlas holds something else of `tile` than the runs `still` as they stand."""
        kept = self._kept[tile]
        if self._kept_moved[tile] or not numpy.array_equal(still, kept):
            return True
        # An empty tile looks the same through every view.
        return bool((self._kept_through[tile] != self._laid_out[tile]).any() and (kept != _NOTHING).any())

    def _held_by_the_ranges_of(self, tile: int, seen: "numpy.ndarray", wider: "numpy.ndarray") -> "numpy.ndarray":
        """The run each range of `tile` draws: those it did, unless one `seen` is missing or too simple among
        them, or many draw what is not even seen by the `wider` view."""
        steps, held = self._steps[tile, self._meshes], self._held[tile]
        simplest = numpy.where(steps > 0xF, self._simpler_after + (steps >> 4), self._as_they_are)
        drawn = numpy.where(steps & 0xF, self._simpler_after + (steps & 0xF), self._as_they_are)
        drawn[~wider] = _NOTHING
        missing = (held == _NOTHING) | (held > simplest)
        if (missing & seen).any() or self._counts[drawn].sum() < self._counts[held].sum() * (1.0 - _LEFT_OUT_FROM):
            self._held[tile] = held = drawn
        return held

    def _lay_out_the_ranges(self, meshes: MeshesShown, whole: "tuple[int, int]", corners: int) -> None:
        """Have a range for each opaque mesh and one for the see-through ones, unless they are held."""
        held, laid_out_from = self._ranges_of, (meshes.first_corners, whole, corners)
        if (
            held is not None
            and held[0] is laid_out_from[0]
            and held[1:] == laid_out_from[1:]
            and len(self._held) == self.tiles
            and self._pieces is not None
            and (self._pieces is meshes.pieces or numpy.array_equal(self._pieces.simpler, meshes.pieces.simpler))
        ):
            return
        firsts, pieces = meshes.first_corners, meshes.pieces
        counts = numpy.append(firsts[1:], corners) - firsts
        opaque = numpy.flatnonzero((firsts < whole[0]) | (firsts >= sum(whole)))
        # The opaque meshes, each up to the next, or the see-through ones, and then those.
        ends = numpy.where(firsts < whole[0], numpy.minimum(firsts + counts, whole[0]), firsts + counts)
        order = numpy.searchsorted(firsts[opaque], whole[0])
        self._meshes = numpy.insert(opaque, order, len(firsts))
        self._as_they_are = numpy.arange(len(self._meshes), dtype=numpy.int32)
        self._simpler_after = (len(self._meshes) - 1 + numpy.searchsorted(pieces.stands_for, self._meshes)).astype(numpy.int32)
        simpler = pieces.simpler[:, 1:3].astype(numpy.int64)
        self._firsts = numpy.concatenate([numpy.insert(firsts[opaque], order, whole[0]), simpler[:, 0], [0]])
        self._counts = numpy.concatenate([numpy.insert((ends - firsts)[opaque], order, whole[1]), simpler[:, 1], [0]])
        shape = self.tiles, len(self._meshes)
        self._ranges_of, self._pieces, self.buffer, self._told = laid_out_from, pieces, None, {}
        self._held, self._written = (numpy.full(each, _NOTHING, numpy.int32) for each in (shape, (2, *shape)))
        self._kept, self._kept_moved = numpy.full(shape, _NOTHING, numpy.int32), numpy.ones(self.tiles, bool)
        self._kept_through = self._laid_out.copy()

    def _ranges(self, drawn: "numpy.ndarray") -> bytes:
        return numpy.stack([self._firsts[drawn], self._counts[drawn]], axis=1).astype("<u4").tobytes()
