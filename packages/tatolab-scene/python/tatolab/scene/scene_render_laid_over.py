# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The places in a frame where a drawing's see-through surfaces are laid over what is behind them.

What lies before what changes with every step of a camera, and the frame program is declared again
for another order of its passes. So the passes stay as they are, a round of one place for each group
of surfaces a draw takes, as many rounds as the order needs, and each frame says which meshes each
place draws, or that it draws none. Glass shows what is behind it from a copy of the light, taken in
places of its own between the rounds.

The index buffer holds the meshes as they are laid out, and each is drawn by a range of it, so another
order writes those ranges, a few bytes a mesh, and none of the indices, of which a scene has millions."""

from __future__ import annotations

from collections.abc import Callable, Iterator
from dataclasses import dataclass, field
from typing import Any, NamedTuple

import numpy

from .scene_render_frame_program import Counts
from .scene_render_glass import MOST_COPIES_BEHIND_THE_GLASS, copies_before
from .scene_render_in_view import draws_and_indices_of

#: The most places surfaces are laid over in: past it, those of a group in each part of the order
#: are drawn together.
MOST_PLACES = 64


class MeshLaidOver(NamedTuple):
    """One see-through mesh: the turn it is laid over in, the group of surfaces it is drawn with,
    whether it shows what is behind it as glass, and its first corner and corner count."""

    turn: int
    group: int
    glass: bool
    corners: "tuple[int, int]"


@dataclass(eq=False)
class Place:
    """Where in a turn the meshes of `group` are drawn, or, for no group, the light behind the glass
    copied: run while the flag `flag` is on, where it names one."""

    turn: int
    group: "int | None"
    flag: "str | None"
    corners: "list[tuple[int, int]]" = field(default_factory=list)
    # Which of the `RangesLaidOver` draw them.
    counts: Counts = field(default_factory=lambda: Counts({"first_range": 0, "range_count": 0}))
    used: bool = False


def in_parts(meshes: "list[MeshLaidOver]", turns: int, layers: int) -> "list[list[list[MeshLaidOver]]]":
    """`meshes`, farthest first, by their turn of `turns`, each parted where the light behind the
    glass is copied: ahead of up to `layers` layers of as many glass meshes, and ahead of the first
    glass of each turn, which shows what the color pass drew in it too."""
    parts: "list[list[list[MeshLaidOver]]]" = [[[]] for _ in range(turns)]
    for mesh, starts_a_layer in zip(meshes, copies_before([mesh.glass for mesh in meshes], layers)):
        of_the_turn = parts[mesh.turn]
        if mesh.glass and (starts_a_layer or len(of_the_turn) == 1):
            of_the_turn.append([])
        of_the_turn[-1].append(mesh)
    return parts


def copies_of(parts: "list[list[list[MeshLaidOver]]]") -> int:
    """How often the light behind the glass is copied for `parts`."""
    return sum(len(of_a_turn) - 1 for of_a_turn in parts)


class PlacesLaidOver:
    """The places one view's see-through surfaces are drawn in, the same ones for as long as the
    order they are drawn in fits them."""

    def __init__(self) -> None:
        self._groups = 0
        self._parts: "list[int]" = []
        self._rounds = 1
        self._laid_out: "tuple[int, tuple[int, ...], int] | None" = None
        #: Every place, in the order drawn.
        self.places: "list[Place]" = []

    def take(
        self, parts: "list[list[list[MeshLaidOver]]]", groups: int, most_rounds: "Callable[[int], int]"
    ) -> "tuple[int, int]":
        """Place the meshes of `parts`, each of one of `groups` groups, in as many rounds of each
        part as their order needs and `most_rounds` allows for so many parts: past that, each part's
        order is kept from one stretch of it to the next, and within one a group's meshes are drawn
        together. Answers the parts there are places for, and the rounds the order needs."""
        needed_parts = [len(of_a_turn) for of_a_turn in parts]
        held = self._parts if (self._groups, len(self._parts)) == (groups, len(parts)) else needed_parts
        counts = [max(pair) for pair in zip(held, needed_parts)]
        if sum(counts) - len(counts) > MOST_COPIES_BEHIND_THE_GLASS or sum(counts) * groups > MOST_PLACES:
            counts = needed_parts
        rounds_held = self._rounds if self._groups == groups else 1
        needed = max((_rounds_of(part, groups) for of_a_turn in parts for part in of_a_turn), default=1)
        rounds = min(max(rounds_held, _doubled_up_to(needed)), max(most_rounds(sum(counts)), 1))
        self._groups, self._parts, self._rounds = groups, counts, rounds
        laid_out = (groups, tuple(counts), rounds)
        if laid_out != self._laid_out:
            self._laid_out = laid_out
            self.places = _places(counts, groups, rounds)
        self._fill(parts, groups, rounds)
        return sum(counts), needed

    def _fill(self, parts: "list[list[list[MeshLaidOver]]]", groups: int, rounds: int) -> None:
        for place in self.places:
            place.corners, place.used = [], False
        at = 0
        for of_a_turn, count in zip(parts, self._parts):
            for number in range(count):
                part = of_a_turn[number] if number < len(of_a_turn) else []
                if number:
                    self.places[at].used = bool(part)
                    at += 1
                for within, mesh in _placed(part, groups, rounds):
                    place = self.places[at + within]
                    place.corners.append(mesh.corners)
                    place.used = True
                at += groups * rounds


def _places(parts: "list[int]", groups: int, rounds: int) -> "list[Place]":
    places = []
    # A scene of more groups than there are flags for draws each in every frame's own passes.
    flagged = sum(parts) * groups * rounds <= MOST_PLACES
    for turn, count in enumerate(parts):
        for number in range(count):
            for group in ([None] if number else []) + list(range(groups)) * rounds:
                named = "light behind the glass" if group is None else "see-through"
                places.append(Place(turn, group, f"{named} {len(places)}" if flagged else None))
    return places


def _rounds_of(part: "list[MeshLaidOver]", groups: int) -> int:
    """How many rounds of one place for each group draw `part` in its order."""
    last = 0
    for last, _mesh in _in_order(part, groups):
        pass
    return last // groups + 1 if groups else 1


def _in_order(part: "list[MeshLaidOver]", groups: int) -> "Iterator[tuple[int, MeshLaidOver]]":
    """Each mesh of `part` beside the first place, counted over rounds, that is of its group and not
    before the one ahead of it."""
    at = 0
    for mesh in part:
        at += (mesh.group - at) % groups
        yield at, mesh


def _placed(part: "list[MeshLaidOver]", groups: int, rounds: int) -> "Iterator[tuple[int, MeshLaidOver]]":
    """Each mesh of `part` beside its place, counted over `rounds`, those of a place in their order."""
    if _rounds_of(part, groups) <= rounds:
        yield from _in_order(part, groups)
        return
    for number, mesh in enumerate(part):
        yield number * rounds // len(part) * groups + mesh.group, mesh


def _doubled_up_to(needed: int) -> int:
    """The least power of two that is `needed` or more, so an order needing a little more seldom
    declares the program again."""
    return 1 << max(needed - 1, 0).bit_length()


class RangesLaidOver:
    """The ranges of one view's index buffer that draw its see-through meshes, which the buffer holds
    once each, as they are laid out: one for each of them, in the order they are laid out, whose count
    is none where it is not drawn; then those of the far sides, farthest first, as many as there may
    be; then those each place draws. So which ranges a draw reads stays where the order alone changes."""

    def __init__(self) -> None:
        #: The buffer holding the ranges, `None` until any are written.
        self.buffer: Any = None
        self._written: "bytes | None" = None
        self._ranges = numpy.zeros((0, 2), dtype="<u4")
        # Where in the index buffer the meshes start, and how many indices they have.
        self._window = (0, 0)
        self._solid = self._far_sides = (0, 0)

    def take_up(
        self,
        gpu: Any,
        corners: "list[tuple[int, int]]",
        starts_at: int,
        places: "list[Place]",
        far_sides: "list[tuple[int, int]]",
        most_far_sides: int,
    ) -> None:
        """Have the ranges draw what each of `places` holds and the `far_sides`, at most
        `most_far_sides`, each as its `(first corner, corner count)`, from an index buffer that holds
        from `starts_at` each of `corners`, which name every see-through mesh so by its first corner."""
        firsts, counts = numpy.array(corners, dtype=numpy.int64).reshape(-1, 2).T
        first_indices = starts_at + numpy.cumsum(counts) - counts
        self._window = (starts_at, int(counts.sum()))

        drawn = [mesh for place in places for mesh in place.corners]
        ranges = numpy.zeros((len(corners) + most_far_sides + len(drawn), 2), dtype="<u4")
        solid, farther, in_places = numpy.split(ranges, [len(corners), len(corners) + most_far_sides])
        for meshes, into in ((far_sides, farther), (drawn, in_places)):
            first_corners, corner_counts = numpy.array(meshes, dtype=numpy.int64).reshape(-1, 2).T
            at = numpy.searchsorted(firsts, first_corners)
            into[: len(meshes), 0], into[: len(meshes), 1] = first_indices[at], corner_counts
        solid[at] = in_places
        self._solid, self._far_sides = (0, len(corners)), (len(corners), most_far_sides)

        first_range = len(corners) + most_far_sides
        for place in places:
            range_count = len(place.corners)
            place.counts.counts = {"first_range": first_range if range_count else 0, "range_count": range_count}
            first_range += range_count
        self._write(gpu, ranges)

    def _write(self, gpu: Any, ranges: "numpy.ndarray") -> None:
        written = ranges.tobytes()
        if written == self._written or not written:
            return
        # Not known until the write lands, so one that fails is written again.
        self._written = None
        if self.buffer is None or self.buffer.byte_size < len(written):
            self.buffer = gpu.create_geometry_buffer(written.ljust(2 * len(written), b"\0"), ["index"])
        else:
            self.buffer.write(written)
        self._ranges, self._written = ranges, written

    def drawn_in_a_place(self) -> "dict[str, Any]":
        """What a place's draw takes beside the index buffer, its `Place.counts` saying which ranges."""
        return {"index_ranges": self.buffer, "first_index": self._window[0], "index_count": self._window[1]}

    def every_mesh_drawn(self) -> "dict[str, Any]":
        """What a draw takes beside the index buffer to draw all that the places do, as it is laid out."""
        return self._reading(self._solid)

    def far_sides(self) -> "dict[str, Any]":
        """What a draw takes beside the index buffer to draw the far sides, the farthest first."""
        return self._reading(self._far_sides)

    def _reading(self, ranges: "tuple[int, int]") -> "dict[str, Any]":
        return {**self.drawn_in_a_place(), "first_range": ranges[0], "range_count": ranges[1]}

    def draws_and_indices(self, first_range: int, range_count: int) -> "tuple[int, int]":
        """How many draws the engine makes of `range_count` of the ranges from `first_range`, and of
        how many indices."""
        return draws_and_indices_of(self._ranges[first_range : first_range + range_count])
