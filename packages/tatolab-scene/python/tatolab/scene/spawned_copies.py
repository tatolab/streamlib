# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The copies an Instances node's `spawn` added that are still alive: each keeps the place, size
and color it was added with, and the oldest leaves first."""

from __future__ import annotations

from collections import deque

from .scene_state import NUMBERS_PER_COPY, ObjectCopies

NANOSECONDS_PER_SECOND = 1_000_000_000
_BYTES_PER_COPY = 4 * NUMBERS_PER_COPY


class SpawnedCopies:
    """The copies alive, added a batch at a time in the order of their project time."""

    def __init__(self) -> None:
        self._batches: "deque[tuple[int, bytes]]" = deque()
        self._joined: "bytes | None" = b""
        #: How many copies are alive.
        self.count = 0
        #: How many copies left, in all.
        self.left = 0
        #: The project time `spawn` last fired at, `None` until it does.
        self.last_spawned_at_ns: "int | None" = None

    def add(self, now_ns: int, numbers: bytes) -> None:
        """Add the copies whose `NUMBERS_PER_COPY` floats apiece are `numbers`, at `now_ns`."""
        self.last_spawned_at_ns = now_ns
        if numbers:
            self._batches.append((now_ns, numbers))
            self._joined = None
            self.count += len(numbers) // _BYTES_PER_COPY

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
        added_at_ns, numbers = self._batches.popleft()
        held = len(numbers) // _BYTES_PER_COPY
        gone = min(copies, held)
        if gone < held:
            self._batches.appendleft((added_at_ns, numbers[gone * _BYTES_PER_COPY :]))
        self._joined = None
        self.count -= gone
        self.left += gone

    def as_the_copies_of(self, name: str) -> ObjectCopies:
        """The copies alive as the instanced object `name`'s, oldest first."""
        if self._joined is None:
            self._joined = b"".join(numbers for _, numbers in self._batches)
        return ObjectCopies(name, self._joined, self.left)
