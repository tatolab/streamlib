# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A picture held until what other nodes found in it arrives: its motion, its depth, its mask.

Each arrives on its own, some a few frames late, as from a node that runs a model, and says which
picture it is of by the time it is stamped with. One that is stamped with the time of a picture is
waited for from then on, until it stops arriving. One that never is, as a still mask, goes with
every picture where the node says it may.
"""

from __future__ import annotations

from collections import deque
from typing import Any

__all__ = ["PicturesOfOneFrame"]

#: The most pictures held for what is to arrive, and of what arrived, for a picture to come: each
#: keeps a slot of the node that made it.
MOST_PICTURES_HELD = 4
#: How many pictures in a row what was waited for is of none of, before it is waited for no more.
PICTURES_BEFORE_IT_STOPPED = 30


class _Companion:
    """What one input brings for the pictures: the newest of it, and those of the pictures held."""

    def __init__(self) -> None:
        self.newest: Any = None
        #: Whether the newest was made for one picture, so it goes with no other.
        self.newest_is_of_a_picture = False
        #: By time, the one that arrived last at the end.
        self.by_time: "dict[int, Any]" = {}
        #: When the one before each was made, by its own time.
        self.made_after: "dict[int, int]" = {}
        #: Whether each is of one picture, by its time, and waited for.
        self.is_of_one_picture = False
        #: Counted from the last that was of a picture.
        self.pictures_since_one_arrived = 0

    def arrived(self, texture: Any, picture_times: "deque[int]") -> None:
        time = texture.timestamp_ns
        if self.newest is not None and self.newest.timestamp_ns != time:
            self.made_after[time] = self.newest.timestamp_ns
        self.newest, self.newest_is_of_a_picture = texture, False
        self.by_time.pop(time, None)
        self.by_time[time] = texture
        while len(self.by_time) > MOST_PICTURES_HELD:
            self.made_after.pop(first := next(iter(self.by_time)), None)
            del self.by_time[first]
        if time in picture_times:
            self._is_of_a_picture(time)

    def _is_of_a_picture(self, time: int) -> None:
        self.newest_is_of_a_picture |= self.newest is not None and self.newest.timestamp_ns == time
        self.is_of_one_picture = True
        self.pictures_since_one_arrived = 0

    def a_picture_arrived(self, time: int) -> None:
        self.pictures_since_one_arrived += 1
        if time in self.by_time:
            self._is_of_a_picture(time)
        elif self.pictures_since_one_arrived > PICTURES_BEFORE_IT_STOPPED:
            self.is_of_one_picture = False

    def let_go_of_those_before(self, time: int) -> None:
        self.by_time = {each: held for each, held in self.by_time.items() if each >= time}
        self.made_after = {each: before for each, before in self.made_after.items() if each >= time}


class PicturesOfOneFrame:
    """The pictures waiting to be drawn, oldest first, and what arrived for them, by the name of
    the input it arrived on."""

    def __init__(self, of_one_picture: "tuple[str, ...]", of_one_or_every_picture: "tuple[str, ...]") -> None:
        self._companions = {name: _Companion() for name in of_one_picture + of_one_or_every_picture}
        # The inputs whose newest goes with every picture while it is of no one picture.
        self._may_go_with_every_picture = frozenset(of_one_or_every_picture)
        self._waiting: "deque[Any]" = deque()
        # When the pictures read lately were made, those handed on among them.
        self._times: "deque[int]" = deque(maxlen=PICTURES_BEFORE_IT_STOPPED)

    def arrived(self, picture: Any, companions: "dict[str, Any]") -> None:
        """Take up what each input read this run, `None` for nothing."""
        for name, texture in companions.items():
            if texture is not None:
                self._companions[name].arrived(texture, self._times)
        if picture is not None:
            self._waiting.append(picture)
            self._times.append(picture.timestamp_ns)
            for companion in self._companions.values():
                companion.a_picture_arrived(picture.timestamp_ns)
            while len(self._waiting) > MOST_PICTURES_HELD:
                self._waiting.popleft()
        if self._waiting:
            for companion in self._companions.values():
                companion.let_go_of_those_before(self._waiting[0].timestamp_ns)

    def each_brings_its_own(self, name: str) -> bool:
        """Whether what arrives at `name` is made for one picture each, and still arrives."""
        return self._companions[name].is_of_one_picture

    def next_to_draw(self, waited_for: "tuple[str, ...]") -> "tuple[Any, dict[str, Any]] | None":
        """The oldest picture everything of `waited_for` that is of one picture has arrived for,
        and what arrived for it, `None` for an input that brought nothing for it. `None` while
        there is none. It is waiting still, until `drawn` or `cannot_be_drawn`."""
        awaited = [self._companions[name] for name in waited_for if self._companions[name].is_of_one_picture]
        for picture in self._waiting:
            time = picture.timestamp_ns
            if all(time in companion.by_time for companion in awaited):
                return picture, {name: self._of(name, companion, time) for name, companion in self._companions.items()}
        return None

    def _of(self, name: str, companion: _Companion, time: int) -> Any:
        if companion.is_of_one_picture or companion.newest_is_of_a_picture or name not in self._may_go_with_every_picture:
            return companion.by_time.get(time)
        return companion.newest

    def pictures_spanned(self, name: str, time: int) -> int:
        """How many pictures what `name` brought for the picture made at `time` was found over: those
        made since the one that arrived there before it, at least 1."""
        earlier = self._companions[name].made_after.get(time)
        return 1 if earlier is None else max(sum(earlier < each <= time for each in self._times), 1)

    def drawn(self, picture: Any) -> None:
        """`picture` was drawn: it waits no more, nor does any before it."""
        while self._waiting and self._waiting[0].timestamp_ns <= picture.timestamp_ns:
            self._waiting.popleft()
        for companion in self._companions.values():
            companion.let_go_of_those_before(picture.timestamp_ns + 1)

    def cannot_be_drawn(self, picture: Any) -> None:
        """A frame that named `picture` was refused, perhaps for what went with it: neither is
        named again."""
        self.drawn(picture)
        for companion in self._companions.values():
            if not companion.is_of_one_picture:
                companion.newest = None
