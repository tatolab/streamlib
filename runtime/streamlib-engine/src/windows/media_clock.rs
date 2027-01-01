// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::OnceLock;
use std::time::Duration;

use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

/// The machine's monotonic clock, the epoch every media timestamp carries.
pub struct MediaClock;

impl MediaClock {
    /// Current machine monotonic time, in `QueryPerformanceCounter`'s domain: the clock WASAPI
    /// and Media Foundation stamp with.
    #[inline]
    pub fn now() -> Duration {
        static COUNTS_PER_SECOND: OnceLock<u64> = OnceLock::new();
        let counts_per_second = *COUNTS_PER_SECOND.get_or_init(|| {
            let mut counts_per_second = 0;
            // SAFETY: the slot outlives the call, which cannot fail since Windows XP.
            unsafe { QueryPerformanceFrequency(&mut counts_per_second) };
            counts_per_second.max(1) as u64
        });
        let mut counts = 0;
        // SAFETY: as above.
        unsafe { QueryPerformanceCounter(&mut counts) };
        let counts = counts as u64;
        let nanoseconds_past_the_second =
            (counts % counts_per_second) * 1_000_000_000 / counts_per_second;
        Duration::new(
            counts / counts_per_second,
            nanoseconds_past_the_second as u32,
        )
    }
}
