# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The frame rate a sent picture states, measured from the frames' stamps."""

from __future__ import annotations

NANOSECONDS_PER_SECOND = 1_000_000_000

FRAME_RATE_BEFORE_ONE_IS_MEASURED = (60, 1)

STANDARD_FRAME_RATES = (
    (24000, 1001),
    (24, 1),
    (25, 1),
    (30000, 1001),
    (30, 1),
    (48, 1),
    (50, 1),
    (60000, 1001),
    (60, 1),
    (120, 1),
)

FARTHEST_A_STANDARD_RATE_IS_TAKEN_FROM = 0.01
"""The share of a standard rate a measured one may be off and still be stated as it."""


def frame_rate_stated_for(frames_per_second: float) -> "tuple[int, int]":
    """The nearest standard rate within a hundredth of `frames_per_second`, else it to the
    thousandth, as a numerator and denominator."""
    nearest = min(STANDARD_FRAME_RATES, key=lambda rate: abs(rate[0] / rate[1] - frames_per_second))
    nearest_frames_per_second = nearest[0] / nearest[1]
    if (
        abs(nearest_frames_per_second - frames_per_second)
        <= FARTHEST_A_STANDARD_RATE_IS_TAKEN_FROM * nearest_frames_per_second
    ):
        return nearest
    return max(1, round(frames_per_second * 1000)), 1000


FARTHEST_A_SECOND_MAY_RUN_FROM_THE_STATED_RATE = 0.02
TIME_THAT_TELLS_A_RATE_FROM_ITS_1000_OVER_1001_TWIN_NS = 10 * NANOSECONDS_PER_SECOND


class DeclaredFrameRate:
    """The rate the frames run at, held steady for receivers that treat another as a new format.

    The first second states it and the first ten even ones settle it. After that only two
    seconds running that both stray from it change it, so a stall or a dropped frame does not.
    """

    def __init__(self) -> None:
        self._stated = FRAME_RATE_BEFORE_ONE_IS_MEASURED
        self._is_measured = False
        self._is_settled = False
        self._last_second_strayed = False
        self._second_began_ns: "int | None" = None
        self._frames_this_second = 0
        self._even_seconds_began_ns = 0
        self._frames_in_even_seconds = 0

    def after_a_frame_stamped(self, timestamp_ns: int) -> "tuple[int, int]":
        """Count the frame, and answer the rate to state for it."""
        if self._second_began_ns is None or timestamp_ns < self._second_began_ns:
            self._begin_a_second(timestamp_ns)
            self._begin_the_even_seconds(timestamp_ns)
            return self._stated
        self._frames_this_second += 1
        elapsed_ns = timestamp_ns - self._second_began_ns
        if elapsed_ns >= NANOSECONDS_PER_SECOND:
            self._weigh_a_second(
                self._frames_this_second * NANOSECONDS_PER_SECOND / elapsed_ns, timestamp_ns
            )
            self._begin_a_second(timestamp_ns)
        return self._stated

    def _weigh_a_second(self, frames_per_second: float, ended_ns: int) -> None:
        stated = self._stated[0] / self._stated[1]
        strays = (
            abs(frames_per_second - stated)
            > FARTHEST_A_SECOND_MAY_RUN_FROM_THE_STATED_RATE * stated
        )
        if not self._is_measured or (strays and self._last_second_strayed):
            self._stated = frame_rate_stated_for(frames_per_second)
            self._is_measured, self._is_settled = True, False
            self._last_second_strayed = False
            self._begin_the_even_seconds(ended_ns)
            return
        self._last_second_strayed = strays
        if strays:
            self._begin_the_even_seconds(ended_ns)
            return
        self._frames_in_even_seconds += self._frames_this_second
        even_ns = ended_ns - self._even_seconds_began_ns
        if not self._is_settled and even_ns >= TIME_THAT_TELLS_A_RATE_FROM_ITS_1000_OVER_1001_TWIN_NS:
            self._stated = frame_rate_stated_for(
                self._frames_in_even_seconds * NANOSECONDS_PER_SECOND / even_ns
            )
            self._is_settled = True

    def _begin_a_second(self, timestamp_ns: int) -> None:
        self._second_began_ns = timestamp_ns
        self._frames_this_second = 0

    def _begin_the_even_seconds(self, timestamp_ns: int) -> None:
        self._even_seconds_began_ns = timestamp_ns
        self._frames_in_even_seconds = 0
