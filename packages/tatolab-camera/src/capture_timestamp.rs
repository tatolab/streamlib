// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! When a captured frame was taken, on the clock the runtime stamps every message with.

/// Nanoseconds on `CLOCK_MONOTONIC`, the clock `tatolab.sdk.clock.monotonic_now_ns` reads on Linux.
#[cfg(target_os = "linux")]
pub fn monotonic_now_ns() -> i64 {
    let mut timespec = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `timespec` is a valid stack slot and `CLOCK_MONOTONIC` always exists on Linux.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut timespec) };
    timespec
        .tv_sec
        .saturating_mul(1_000_000_000)
        .saturating_add(timespec.tv_nsec)
}

/// The instant `QueryPerformanceCounter` reads now, in nanoseconds: the clock Media Foundation
/// stamps with and the runtime's media clock.
#[cfg(target_os = "windows")]
pub fn monotonic_now_ns() -> i64 {
    use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

    let (mut counts, mut counts_per_second) = (0, 0);
    // SAFETY: both slots outlive their calls, neither of which can fail since Windows XP.
    unsafe {
        let _ = QueryPerformanceFrequency(&mut counts_per_second);
        let _ = QueryPerformanceCounter(&mut counts);
    }
    let counts_per_second = counts_per_second.max(1);
    counts / counts_per_second * 1_000_000_000
        + counts % counts_per_second * 1_000_000_000 / counts_per_second
}

/// Nanoseconds on `CLOCK_UPTIME_RAW` — `mach_absolute_time` in nanoseconds —
/// the clock `tatolab.sdk.clock.monotonic_now_ns` reads on macOS.
#[cfg(target_os = "macos")]
pub fn monotonic_now_ns() -> i64 {
    let mut timespec = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `timespec` is a valid stack slot and `CLOCK_UPTIME_RAW` always exists on macOS.
    unsafe { libc::clock_gettime(libc::CLOCK_UPTIME_RAW, &mut timespec) };
    timespec
        .tv_sec
        .saturating_mul(1_000_000_000)
        .saturating_add(timespec.tv_nsec)
}

/// What a dequeued buffer's stamp says, and the stamp the frame is published with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolvedCaptureTimestamp {
    /// The driver stamped the buffer on the monotonic clock, at or before dequeue.
    FromTheDevice(i64),
    /// The driver's monotonic stamp lay ahead of dequeue (vivid stamps about
    /// 0.9 of a period early), so the dequeue instant stands in for it.
    ClampedToDequeue(i64),
    /// The stamp is on a clock the runtime cannot join, so the dequeue instant stands in for it.
    DequeueInstant(i64),
}

impl ResolvedCaptureTimestamp {
    /// The nanoseconds the frame is published with.
    pub fn timestamp_ns(self) -> i64 {
        match self {
            Self::FromTheDevice(ns) | Self::ClampedToDequeue(ns) | Self::DequeueInstant(ns) => ns,
        }
    }
}

/// Resolve a device's stamp on the monotonic clock, `None` when it gave none
/// on that clock, against the dequeue instant.
pub fn resolve_a_monotonic_device_stamp(
    device_stamp_ns: Option<i64>,
    dequeue_instant_ns: i64,
) -> ResolvedCaptureTimestamp {
    match device_stamp_ns {
        None => ResolvedCaptureTimestamp::DequeueInstant(dequeue_instant_ns),
        Some(device_stamp_ns) if device_stamp_ns > dequeue_instant_ns => {
            ResolvedCaptureTimestamp::ClampedToDequeue(dequeue_instant_ns)
        }
        Some(device_stamp_ns) => ResolvedCaptureTimestamp::FromTheDevice(device_stamp_ns),
    }
}

/// Keeps the stamps one camera's frames are published with rising, since Media Foundation can stamp
/// a frame no later than the one before it.
#[derive(Debug, Default)]
pub struct RisingFrameTimestamps {
    previous_timestamp_ns: Option<i64>,
}

impl RisingFrameTimestamps {
    /// `timestamp_ns`, or the nanosecond after the previous frame's when it does not lie beyond it.
    pub fn next_after_the_previous_frame(&mut self, timestamp_ns: i64) -> i64 {
        let rising_timestamp_ns = match self.previous_timestamp_ns {
            Some(previous_ns) => timestamp_ns.max(previous_ns.saturating_add(1)),
            None => timestamp_ns,
        };
        self.previous_timestamp_ns = Some(rising_timestamp_ns);
        rising_timestamp_ns
    }
}

/// When a camera captured a Media Foundation sample, from the counts of 100 nanoseconds the sample
/// carries: `device_timestamp`, always on the monotonic clock, else `sample_time`, which some
/// cameras count from their own start. Only a sample time from the second before the sample arrived
/// is taken to be on the monotonic clock.
pub fn device_stamp_ns_of_a_media_foundation_sample(
    device_timestamp: Option<u64>,
    sample_time: Option<i64>,
    arrival_ns: i64,
) -> Option<i64> {
    const LONGEST_WAY_TO_THE_CAPTURE_NS: i64 = 1_000_000_000;
    let device_stamp_ns = device_timestamp
        .and_then(|counts| i64::try_from(counts).ok())
        .and_then(|counts| counts.checked_mul(100));
    device_stamp_ns.or_else(|| {
        sample_time
            .and_then(|counts| counts.checked_mul(100))
            .filter(|sample_ns| {
                (arrival_ns - LONGEST_WAY_TO_THE_CAPTURE_NS..=arrival_ns).contains(sample_ns)
            })
    })
}

/// Resolve a V4L2 buffer's `flags` and `timestamp` against the dequeue instant.
///
/// Only `V4L2_BUF_FLAG_TIMESTAMP_MONOTONIC` names the machine's monotonic clock.
pub fn resolve_capture_timestamp(
    buffer_flags: u32,
    timestamp_seconds: i64,
    timestamp_microseconds: i64,
    dequeue_instant_ns: i64,
) -> ResolvedCaptureTimestamp {
    const V4L2_BUF_FLAG_TIMESTAMP_MASK: u32 = 0x0000_e000;
    const V4L2_BUF_FLAG_TIMESTAMP_MONOTONIC: u32 = 0x0000_2000;
    let device_stamp_ns = (buffer_flags & V4L2_BUF_FLAG_TIMESTAMP_MASK
        == V4L2_BUF_FLAG_TIMESTAMP_MONOTONIC)
        .then(|| {
            timestamp_seconds
                .saturating_mul(1_000_000_000)
                .saturating_add(timestamp_microseconds.saturating_mul(1_000))
        });
    resolve_a_monotonic_device_stamp(device_stamp_ns, dequeue_instant_ns)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MONOTONIC: u32 = 0x2000;
    const UNKNOWN_CLOCK: u32 = 0x0000;

    #[test]
    fn a_monotonic_stamp_before_dequeue_is_the_capture_instant() {
        assert_eq!(
            resolve_capture_timestamp(MONOTONIC, 10, 500, 10_000_600_000),
            ResolvedCaptureTimestamp::FromTheDevice(10_000_500_000)
        );
    }

    #[test]
    fn a_monotonic_stamp_after_dequeue_is_clamped_to_it() {
        assert_eq!(
            resolve_capture_timestamp(MONOTONIC, 10, 900, 10_000_600_000),
            ResolvedCaptureTimestamp::ClampedToDequeue(10_000_600_000)
        );
    }

    #[test]
    fn a_stamp_on_an_unknown_clock_is_replaced_by_the_dequeue_instant() {
        assert_eq!(
            resolve_capture_timestamp(UNKNOWN_CLOCK, 10, 500, 42),
            ResolvedCaptureTimestamp::DequeueInstant(42)
        );
    }

    #[test]
    fn a_frame_stamped_before_the_one_ahead_of_it_is_published_just_after_it() {
        let mut timestamps = RisingFrameTimestamps::default();
        let published = [100, 200, 160, 200, 300]
            .map(|stamp_ns| timestamps.next_after_the_previous_frame(stamp_ns));
        assert_eq!(published, [100, 200, 201, 202, 300]);
    }

    #[test]
    fn a_media_foundation_sample_is_stamped_by_its_device_first() {
        assert_eq!(
            device_stamp_ns_of_a_media_foundation_sample(Some(50), Some(60), 10_000),
            Some(5_000)
        );
    }

    /// Mental revert: take any sample time, and a camera that counts from its own start publishes
    /// frames from days ago.
    #[test]
    fn a_sample_time_counts_only_from_the_second_before_the_sample_arrived() {
        let arrival_ns = 90_000_000_000;
        let stamped = |sample_time| {
            device_stamp_ns_of_a_media_foundation_sample(None, Some(sample_time), arrival_ns)
        };
        assert_eq!(stamped(899_700_000), Some(89_970_000_000));
        assert_eq!(stamped(330_000), None);
        assert_eq!(stamped(900_000_001), None);
        assert_eq!(
            device_stamp_ns_of_a_media_foundation_sample(None, None, arrival_ns),
            None
        );
    }

    #[test]
    fn the_clock_reads_forward() {
        let earlier = monotonic_now_ns();
        assert!(monotonic_now_ns() >= earlier);
    }
}
