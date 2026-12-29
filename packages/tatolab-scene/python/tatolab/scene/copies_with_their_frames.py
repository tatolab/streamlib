# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Copies placed from what a node found in a video frame are drawn while a camera card shows that
frame, though the node takes longer over some frames than others.

The copies carry the stamp of the frame, and each is shown with it the same time after that
stamp, the longest any of the last second's took to arrive. So the video plays as evenly as it
was filmed, that much later than it arrives."""

from __future__ import annotations

from collections import deque
from dataclasses import dataclass, field
from typing import AbstractSet, Sequence

from .scene_state import ObjectCopies

#: How long a slow arrival keeps the copies after it waiting as long as it took.
ARRIVALS_REMEMBERED_NS = 1_000_000_000

#: The longest copies here with their frame wait for the ones after them to keep an even pace.
MOST_HELD_BACK_NS = 100_000_000

#: How long copies wait for the frame they were found in to land on its card, once the copies
#: before them were shown with theirs.
MOST_WAITED_FOR_A_FRAME_NS = 50_000_000


@dataclass
class _Waiting:
    """Copies not shown yet: the stamp of the frame they were found in, when they arrived, and
    when their frame was first seen landed."""

    copies: ObjectCopies
    found_at_ns: int
    arrived_ns: int
    paired_ns: "int | None" = None


@dataclass
class _CopiesOfAnObject:
    """One object's copies: those shown, those waiting, oldest first, and how long after its
    frame's stamp each of the last ones could be shown."""

    shown: ObjectCopies
    with_its_frame: bool = False
    waiting: "deque[_Waiting]" = field(default_factory=deque)
    took_ns: "deque[tuple[int, int]]" = field(default_factory=deque)

    def take_up(self, now_ns: int, newest: ObjectCopies, landed: "AbstractSet[int]") -> None:
        found_at_ns = newest.found_at_ns
        if found_at_ns is None:
            self.shown = newest
            self.waiting.clear()
            self._show_the_newest(landed)
            return
        if self.waiting and self.waiting[-1].found_at_ns == found_at_ns:
            self.waiting[-1].copies = newest
        elif self.shown.found_at_ns == found_at_ns:
            self.shown = newest
        else:
            self.waiting.append(_Waiting(newest, found_at_ns, now_ns))
        if not self.with_its_frame:
            self._show_the_newest(landed)
            return
        while self.took_ns and not 0 <= now_ns - self.took_ns[0][0] <= ARRIVALS_REMEMBERED_NS:
            self.took_ns.popleft()
        for each in self.waiting:
            if each.paired_ns is None and each.found_at_ns in landed:
                each.paired_ns = now_ns
                self.took_ns.append((now_ns, now_ns - each.found_at_ns))
        longest_ns = max((took_ns for _, took_ns in self.took_ns), default=0)
        while self.waiting:
            first = self.waiting[0]
            if first.paired_ns is not None:
                due_ns = min(first.found_at_ns + longest_ns, first.paired_ns + MOST_HELD_BACK_NS)
                # Those shown are kept until then only while the card still holds their frame.
                if now_ns < due_ns and self.shown.found_at_ns in landed:
                    return
            elif 0 <= now_ns - first.arrived_ns < MOST_WAITED_FOR_A_FRAME_NS:
                return
            self.shown = self.waiting.popleft().copies
            self.with_its_frame = first.paired_ns is not None
            if not self.with_its_frame:
                self._show_the_newest(landed)

    def _show_the_newest(self, landed: "AbstractSet[int]") -> None:
        """Show the newest copies at once, as those of no card's video are."""
        if self.waiting:
            self.shown = self.waiting[-1].copies
        self.waiting.clear()
        self.took_ns.clear()
        self.with_its_frame = self.shown.found_at_ns in landed


class CopiesWithTheirFrames:
    """Each object's copies as they are drawn, and the frames they were found in."""

    def __init__(self) -> None:
        self._of_each_object: "dict[str, _CopiesOfAnObject]" = {}

    def take_up(
        self, now_ns: int, newest: "Sequence[ObjectCopies]", landed: "AbstractSet[int]"
    ) -> "tuple[ObjectCopies, ...]":
        """The copies to draw at `now_ns` of those that arrived, `newest`: for copies found in one
        of the video frames the cards hold, whose stamps are `landed`, the newest whose turn it
        is; for any other, the newest."""
        before = self._of_each_object
        self._of_each_object = {
            copies.name: before.get(copies.name) or _CopiesOfAnObject(copies) for copies in newest
        }
        for copies in newest:
            self._of_each_object[copies.name].take_up(now_ns, copies, landed)
        return tuple(self._of_each_object[copies.name].shown for copies in newest)

    def frames_found_in(self) -> "set[int]":
        """The stamps of the frames the copies drawn were found in."""
        return {
            each.shown.found_at_ns for each in self._of_each_object.values() if each.shown.found_at_ns is not None
        }
