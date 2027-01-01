# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The engine's media clock, read through the `time` module rather than `tatolab.sdk`.

A bracket built on this cannot pass by agreeing with the clock it checks.
"""

import sys
import time


def engine_media_clock_now_ns() -> int:
    """The engine's media clock, read straight from the kernel: `mach_absolute_time` in
    nanoseconds on macOS, the performance counter on Windows, `CLOCK_MONOTONIC` on Linux."""
    if sys.platform == "win32":
        return time.perf_counter_ns()
    if sys.platform == "darwin":
        return time.clock_gettime_ns(time.CLOCK_UPTIME_RAW)
    return time.clock_gettime_ns(time.CLOCK_MONOTONIC)
