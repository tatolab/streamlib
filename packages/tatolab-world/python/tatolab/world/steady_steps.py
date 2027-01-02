# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""How many steps of one length a world owes at each look, however uneven the looks are."""

from __future__ import annotations

NANOSECONDS_PER_SECOND = 1_000_000_000

#: The most seconds of time one look of a live project catches up, so steps slower than the time
#: they stand for make the world run slow and never pile up.
MOST_SECONDS_CAUGHT_UP = 0.1


class SteadySteps:
    """A world's own time, which goes on at a `speed` of the project's, cut into whole steps.

    The world's time is read from when its speed last changed rather than added up, so the steps
    taken by a moment are the same whatever looks came before it."""

    def __init__(self, steps_per_second: int, now_ns: int, speed: float) -> None:
        self._steps_per_second = steps_per_second
        self._speed = speed
        self._looked_at_ns = now_ns
        # The project's time, and the world's, that the world's time is counted from.
        self._counted_from = (now_ns, 0)
        self.taken = 0

    @property
    def speed(self) -> float:
        """How fast the world's time goes: 1 as the project's, 0 paused."""
        return self._speed

    def _world_ns_at(self, now_ns: int) -> int:
        from_ns, world_ns = self._counted_from
        since = now_ns - from_ns
        return world_ns + (since if self._speed == 1.0 else round(since * self._speed))

    def due(self, now_ns: int, speed: float, *, at_most_caught_up: bool) -> int:
        """How many steps to take to be at `now_ns`. What a live project has no time to catch up
        is dropped, and time that stands still or goes back owes none."""
        speed = max(speed, 0.0)
        if now_ns < self._looked_at_ns or speed != self._speed:
            from_ns = min(now_ns, self._looked_at_ns)
            self._counted_from = (from_ns, self._world_ns_at(self._looked_at_ns))
            self._speed = speed
        self._looked_at_ns = now_ns
        world_ns = self._world_ns_at(now_ns)
        due = world_ns * self._steps_per_second // NANOSECONDS_PER_SECOND - self.taken
        if at_most_caught_up:
            most = max(1, int(MOST_SECONDS_CAUGHT_UP * max(speed, 1.0) * self._steps_per_second))
            if due > most:
                dropped_ns = (due - most) * NANOSECONDS_PER_SECOND // self._steps_per_second
                self._counted_from = (now_ns, world_ns - dropped_ns)
                # Rounded down, the steps dropped may leave one more than `most`.
                due = self._world_ns_at(now_ns) * self._steps_per_second // NANOSECONDS_PER_SECOND - self.taken
        return max(due, 0)

    def project_time_of(self, step: int) -> int:
        """When in the project's time the step counted `step` from 1 falls, never after the
        newest look."""
        if self._speed == 0.0:
            return self._looked_at_ns
        from_ns, world_ns = self._counted_from
        # Rounded up, as a step is due once its whole time has gone by.
        step_ns = -(-step * NANOSECONDS_PER_SECOND // self._steps_per_second)
        return min(from_ns + round((step_ns - world_ns) / self._speed), self._looked_at_ns)

    @property
    def fraction_of_the_next(self) -> float:
        """How far the world's time is into the step after those taken, from 0 to 1."""
        into = self._world_ns_at(self._looked_at_ns) * self._steps_per_second - self.taken * NANOSECONDS_PER_SECOND
        return min(max(into / NANOSECONDS_PER_SECOND, 0.0), 1.0)
