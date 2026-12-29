# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The copies an Instances node's `spawn` added that are still alive: each keeps the place, size,
color and label it was added with, and the oldest leaves first.

The nodes of a project run in no fixed order within a tick, so a trigger can arrive a tick before
the place that was made with it, or a tick after. A copy therefore takes the values stamped with
the tick its trigger was stamped with, not the newest there are when the trigger is read."""

from __future__ import annotations

from collections import deque
from dataclasses import dataclass
from typing import Sequence

import numpy

from .scene_state import DEFAULT_LABEL_SIZE, NUMBERS_PER_COPY, ObjectCopies

NANOSECONDS_PER_SECOND = 1_000_000_000
_BYTES_PER_COPY = 4 * NUMBERS_PER_COPY


@dataclass(frozen=True)
class Look:
    """When an Instances node looks: the time its run was due, one beat of the project, and how
    long ago its run before was due, all in nanoseconds of project time."""

    now_ns: int
    beat_ns: int = 0
    since_the_last_ns: int = 0

    def fired_at(self, stamped_ns: int) -> int:
        """When a trigger stamped `stamped_ns` and read now fired: its stamp where it fired since
        about the look before, and now for one stamped by another clock or long ago."""
        oldest = self.now_ns - self.since_the_last_ns - self.beat_ns
        return stamped_ns if oldest <= stamped_ns <= self.now_ns + self.beat_ns // 2 else self.now_ns


class ValuesOverTime:
    """The newest value of one per-copy input, and those just before it, by their stamps."""

    def __init__(self) -> None:
        self._held: "deque[tuple[int, numpy.ndarray]]" = deque()

    @property
    def newest(self) -> "numpy.ndarray | None":
        return self._held[-1][1] if self._held else None

    @property
    def newest_stamped_ns(self) -> "int | None":
        return self._held[-1][0] if self._held else None

    def add(self, stamped_ns: int, values: "numpy.ndarray") -> None:
        self._held.append((stamped_ns, values))

    def for_a_trigger_at(self, fired_at_ns: int, beat_ns: int) -> "numpy.ndarray | None":
        """The newest value stamped by the end of the tick a trigger fired on, or the oldest held."""
        for stamped_ns, values in reversed(self._held):
            if stamped_ns <= fired_at_ns + beat_ns // 2:
                return values
        return self._held[0][1] if self._held else None

    def is_one_tick_behind(self, fired_at_ns: int, beat_ns: int) -> bool:
        """Whether the newest value is of the ticks just before the one a trigger fired on, so the
        value of that tick is probably still on its way."""
        return bool(self._held) and fired_at_ns - 2 * beat_ns <= self._held[-1][0] < fired_at_ns - beat_ns // 2

    def let_go_of_those_before(self, time_ns: int) -> None:
        """Let go of the values no trigger from `time_ns` on takes."""
        while len(self._held) > 1 and self._held[1][0] <= time_ns:
            self._held.popleft()


class SpawnedCopies:
    """The copies alive, added a batch at a time in the order of their project time."""

    def __init__(self) -> None:
        self._batches: "deque[tuple[int, bytes, tuple[str, ...]]]" = deque()
        # What the batches hold together, `None` once they change.
        self._joined: "tuple[bytes, tuple[str, ...]] | None" = (b"", ())
        #: How many copies are alive.
        self.count = 0
        #: How many copies left, in all.
        self.left = 0
        #: The project time `spawn` last fired at, `None` until it does.
        self.last_spawned_at_ns: "int | None" = None

    def add(self, now_ns: int, numbers: bytes, labels: "Sequence[str]" = ()) -> None:
        """Add the copies whose `NUMBERS_PER_COPY` floats apiece are `numbers`, at `now_ns`, each
        labeled by its place in `labels`, or not at all past their end."""
        self.last_spawned_at_ns = now_ns
        if numbers:
            count = len(numbers) // _BYTES_PER_COPY
            labels = tuple(labels[:count])
            self._batches.append((now_ns, numbers, labels + ("",) * (count - len(labels))))
            self._joined = None
            self.count += count

    def remove(self, now_ns: int, lifetime_seconds: "float | None", most: int) -> None:
        """Remove each copy added `lifetime_seconds` or longer ago, `None` for none, then the
        oldest until no more than `most` are alive."""
        if lifetime_seconds is not None:
            lifetime_ns = round(lifetime_seconds * NANOSECONDS_PER_SECOND)
            while self._batches and now_ns - self._batches[0][0] >= lifetime_ns:
                self._leave(len(self._batches[0][1]) // _BYTES_PER_COPY)
        while self.count > most:
            self._leave(self.count - most)

    def _leave(self, copies: int) -> None:
        """Remove `copies` of the oldest batch, or all of it where it holds fewer."""
        added_at_ns, numbers, labels = self._batches.popleft()
        held = len(numbers) // _BYTES_PER_COPY
        gone = min(copies, held)
        if gone < held:
            self._batches.appendleft((added_at_ns, numbers[gone * _BYTES_PER_COPY :], labels[gone:]))
        self._joined = None
        self.count -= gone
        self.left += gone

    def as_the_copies_of(self, name: str, label_size: float = DEFAULT_LABEL_SIZE) -> ObjectCopies:
        """The copies alive as the instanced object `name`'s, oldest first, their labels' text
        `label_size`."""
        if self._joined is None:
            self._joined = (
                b"".join(numbers for _, numbers, _ in self._batches),
                tuple(label for _, _, labels in self._batches for label in labels),
            )
        numbers, labels = self._joined
        return ObjectCopies(name, numbers, self.left, labels, label_size)
