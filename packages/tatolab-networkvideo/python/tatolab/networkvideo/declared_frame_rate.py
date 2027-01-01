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


LONGEST_TIME_BETWEEN_FRAMES_MEASURED_NS = NANOSECONDS_PER_SECOND // 2


class DeclaredFrameRate:
    """The rate the last whole second of frames ran at, a pause between frames left out."""

    def __init__(self) -> None:
        self._stated = FRAME_RATE_BEFORE_ONE_IS_MEASURED
        self._second_began_ns = 0
        self._previous_ns: "int | None" = None
        self._frames_since = 0

    def after_a_frame_stamped(self, timestamp_ns: int) -> "tuple[int, int]":
        """Count the frame, and answer the rate to state for it."""
        previous_ns, self._previous_ns = self._previous_ns, timestamp_ns
        if (
            previous_ns is None
            or not 0 <= timestamp_ns - previous_ns <= LONGEST_TIME_BETWEEN_FRAMES_MEASURED_NS
        ):
            self._second_began_ns = timestamp_ns
            self._frames_since = 0
            return self._stated
        self._frames_since += 1
        elapsed_ns = timestamp_ns - self._second_began_ns
        if elapsed_ns >= NANOSECONDS_PER_SECOND:
            self._stated = frame_rate_stated_for(
                self._frames_since * NANOSECONDS_PER_SECOND / elapsed_ns
            )
            self._second_began_ns = timestamp_ns
            self._frames_since = 0
        return self._stated
