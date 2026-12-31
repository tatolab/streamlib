// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::time::Duration;

use super::ClockOfAQueue;
use crate::VulkanVideoCodecDevice;

/// Fail unless `time_a_picture_took` is there exactly when the queues of `queue_family_index` write
/// times.
pub(crate) fn assert_a_picture_is_timed_where_its_queue_writes_times(
    vulkan_device: &dyn VulkanVideoCodecDevice,
    queue_family_index: u32,
    time_a_picture_took: Option<Duration>,
) {
    let the_queue_writes_times = ClockOfAQueue::of(vulkan_device, queue_family_index).is_some();
    let was_timed = time_a_picture_took.is_some_and(|took| !took.is_zero());
    assert_eq!(was_timed, the_queue_writes_times, "{time_a_picture_took:?}");
}

#[test]
fn a_time_is_counted_in_the_periods_of_the_queue_and_over_a_count_that_starts_again() {
    let clock = |valid_bits, nanoseconds_a_count| ClockOfAQueue {
        valid_bits,
        nanoseconds_a_count,
    };
    let two_milliseconds = Duration::from_millis(2);
    assert_eq!(
        clock(64, 32.0).between([1_000, 1_000 + 62_500]),
        two_milliseconds
    );
    assert_eq!(
        clock(36, 1.0).between([(1 << 36) - 500_000, 1_500_000]),
        two_milliseconds
    );
}
