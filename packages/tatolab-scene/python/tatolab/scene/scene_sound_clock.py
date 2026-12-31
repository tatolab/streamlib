# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Where in its time line a scene is as each block of its sound is heard, from the states that say so now and then."""

from __future__ import annotations

from collections import deque

#: A scene that shows the same time for this long stands still.
STANDS_STILL_AFTER_SECONDS = 0.2

#: How far the sound may be from the scene before it goes there at once, faded over, instead of catching up.
FOLLOWED_WITHIN_SECONDS = 0.1

#: How much faster or slower than the scene the sound goes to catch up: a thirtieth of a semitone, which nobody hears.
CATCHES_UP_BY = 0.002

#: How long back the scene's own speed is measured, and how long at least.
_MEASURED_OVER_SECONDS = 0.5
_MEASURED_AT_LEAST_SECONDS = 0.1

#: How much a measured speed must differ from the one gone at to be another, not the unevenness of when states come.
_ANOTHER_SPEED = 0.08

#: The fastest a scene is heard at. One faster, or played backward, is heard as one that stands still.
FASTEST_HEARD = 2.5


class SceneSoundClock:
    """The scene's time as its sound follows it: on at the scene's speed between states, and towards where they say it
    is too slowly to hear."""

    def __init__(self) -> None:
        #: When each state that came lately with another time came, and that time.
        self._came: "deque[tuple[float, float]]" = deque()
        self._speed = 1.0
        self._seconds = 0.0
        self._was_still = True

    def arrived(self, animated_at: "float | None", now: float) -> None:
        """A state came `now`, in seconds, that has the scene at `animated_at` on its time line, or as its file rests."""
        at = 0.0 if animated_at is None else animated_at
        if self._came and self._came[-1][1] == at:
            return
        if self._came and abs(self._scene_at(now) - at) > FOLLOWED_WITHIN_SECONDS:
            # It is elsewhere, so how it got there says nothing of its speed, unless it does so again and again.
            last = self._came[-1]
            self._came.clear()
            if abs(at - last[1]) <= FOLLOWED_WITHIN_SECONDS:
                self._came.append(last)
        self._came.append((now, at))
        while len(self._came) > 2 and now - self._came[0][0] > _MEASURED_OVER_SECONDS:
            self._came.popleft()
        first = self._came[0]
        if now - first[0] >= _MEASURED_AT_LEAST_SECONDS:
            measured = (at - first[1]) / (now - first[0])
            if abs(measured - 1.0) <= _ANOTHER_SPEED:
                self._speed = 1.0
            elif abs(measured - self._speed) > _ANOTHER_SPEED * abs(self._speed):
                self._speed = measured

    def _scene_at(self, now: float) -> float:
        if not self._came:
            return 0.0
        came, at = self._came[-1]
        return at + max(now - came, 0.0) * self._speed

    def _stands_still(self, now: float) -> bool:
        return (
            len(self._came) < 2
            or now - self._came[-1][0] > STANDS_STILL_AFTER_SECONDS
            or not 0.0 < self._speed <= FASTEST_HEARD
        )

    def next(self, now: float, long: float) -> "tuple[float, bool]":
        """Where the scene is for the block `long` seconds long heard from `now`, and whether it stands still there."""
        still = self._stands_still(now)
        if still:
            self._seconds = self._came[-1][1] if self._came else 0.0
        else:
            off = self._scene_at(now) - self._seconds
            if self._was_still or abs(off) > FOLLOWED_WITHIN_SECONDS:
                self._seconds += off
            else:
                most = CATCHES_UP_BY * long
                self._seconds += min(max(off, -most), most)
        begins = self._seconds
        self._was_still = still
        if not still:
            self._seconds += long * self._speed
        return begins, still
