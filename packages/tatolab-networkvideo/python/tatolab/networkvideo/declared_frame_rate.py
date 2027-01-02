# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The frame rate a sent picture states, measured from the frames' stamps."""

from __future__ import annotations

from statistics import median_low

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
SECONDS_RUNNING_ONE_WAY_OFF_THAT_CHANGE_THE_RATE = 10
TIME_THAT_TELLS_A_RATE_FROM_ITS_1000_OVER_1001_TWIN_NS = 10 * NANOSECONDS_PER_SECOND
LONGEST_INTERVAL_WITHOUT_A_DROPPED_FRAME = 1.5
"""In median intervals: a longer one holds a frame that never came."""

INTERVALS_THAT_TELL_A_STALL_FROM_A_RATE = 3


def intervals_without_a_dropped_frame(intervals_ns: "list[int]") -> "list[int]":
    """The intervals from one frame to the very next."""
    longest = LONGEST_INTERVAL_WITHOUT_A_DROPPED_FRAME * median_low(intervals_ns)
    return [interval for interval in intervals_ns if interval <= longest]


class DeclaredFrameRate:
    """The rate the frames run at, held steady for receivers that treat another as a new format.

    The first second of at least three intervals states it, and ten even seconds settle it. After
    that only ten seconds running that are all faster than it, or all slower, change it. Dropped
    frames and stalls count for nothing.
    """

    def __init__(self) -> None:
        self._stated = FRAME_RATE_BEFORE_ONE_IS_MEASURED
        self._is_measured = False
        self._is_settled = False
        self._last_frame_ns: "int | None" = None
        self._second_began_ns = 0
        self._intervals_this_second_ns: "list[int]" = []
        self._seconds_running_off = 0
        """How many seconds running were off the stated rate: above 0 faster, below 0 slower."""
        self._even_frames = 0
        self._even_ns = 0

    def after_a_frame_stamped(self, timestamp_ns: int) -> "tuple[int, int]":
        """Count the frame, and answer the rate to state for it."""
        last_frame_ns = self._last_frame_ns
        self._last_frame_ns = timestamp_ns
        if last_frame_ns is None or timestamp_ns < last_frame_ns:
            self._begin_a_second(timestamp_ns)
            return self._stated
        if timestamp_ns > last_frame_ns:
            self._intervals_this_second_ns.append(timestamp_ns - last_frame_ns)
        tells_a_rate = (
            self._is_measured
            or len(self._intervals_this_second_ns) >= INTERVALS_THAT_TELL_A_STALL_FROM_A_RATE
        )
        if tells_a_rate and timestamp_ns - self._second_began_ns >= NANOSECONDS_PER_SECOND:
            counted = intervals_without_a_dropped_frame(self._intervals_this_second_ns)
            self._weigh_a_second(len(counted), sum(counted))
            self._begin_a_second(timestamp_ns)
        return self._stated

    def _begin_a_second(self, timestamp_ns: int) -> None:
        self._second_began_ns = timestamp_ns
        self._intervals_this_second_ns = []

    def _weigh_a_second(self, frames: int, lasting_ns: int) -> None:
        frames_per_second = frames * NANOSECONDS_PER_SECOND / lasting_ns
        if not self._is_measured:
            self._state_anew(frames_per_second)
            return
        share_of_the_stated = frames_per_second * self._stated[1] / self._stated[0]
        if abs(share_of_the_stated - 1) > FARTHEST_A_SECOND_MAY_RUN_FROM_THE_STATED_RATE:
            way = 1 if share_of_the_stated > 1 else -1
            self._seconds_running_off = way * (max(0, way * self._seconds_running_off) + 1)
            if abs(self._seconds_running_off) == SECONDS_RUNNING_ONE_WAY_OFF_THAT_CHANGE_THE_RATE:
                self._state_anew(frames_per_second)
            return
        self._seconds_running_off = 0
        if self._is_settled:
            return
        self._even_frames += frames
        self._even_ns += lasting_ns
        if self._even_ns >= TIME_THAT_TELLS_A_RATE_FROM_ITS_1000_OVER_1001_TWIN_NS:
            self._stated = frame_rate_stated_for(
                self._even_frames * NANOSECONDS_PER_SECOND / self._even_ns
            )
            self._is_settled = True

    def _state_anew(self, frames_per_second: float) -> None:
        self._stated = frame_rate_stated_for(frames_per_second)
        self._is_measured, self._is_settled = True, False
        self._seconds_running_off = 0
        self._even_frames = self._even_ns = 0
